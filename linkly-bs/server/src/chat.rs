use crate::{agent, privacy::Protection, ApiError, ApiResult, Shared};
use axum::{extract::{Path, Query, State}, http::{HeaderMap, StatusCode}, routing::{get, post}, Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;
mod engine;
mod tools;

fn err(code: &str, message: &str) -> ApiError { ApiError(StatusCode::CONFLICT, code.into(), message.into()) }
fn now() -> String { time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).expect("time") }
fn id() -> String { Uuid::new_v4().to_string() }
fn uuid(value: &str) -> Result<(), ApiError> { Uuid::parse_str(value).map(|_| ()).map_err(|_| ApiError::bad("request_id 必须是 UUID")) }
fn parse(raw: String) -> rusqlite::Result<Value> { serde_json::from_str(&raw).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))) }
fn rows(db: &Connection, sql: &str, arg: &str) -> Result<Vec<Value>, ApiError> {
    let mut statement = db.prepare(sql).map_err(ApiError::internal)?;
    let result = statement.query_map([arg], |r| parse(r.get(0)?)).map_err(ApiError::internal)?.collect::<Result<Vec<_>,_>>().map_err(ApiError::internal)?;
    Ok(result)
}
fn redact(value: &mut Value, protection: &mut Protection) {
    match value { Value::String(s) => protection.mask_text(s), Value::Array(a) => for v in a { redact(v, protection); }, Value::Object(o) => for (_,v) in o { redact(v, protection); }, _=>() }
}
fn projection(db: &Connection, mut value: Value) -> Result<Json<Value>, ApiError> { redact(&mut value, &mut Protection::load(db)?); Ok(Json(value)) }
fn fingerprint(db: &Connection) -> Result<String, ApiError> {
    crate::semantic::privacy_hash(db)
}
fn session(db: &Connection, sid: &str) -> Result<Value, ApiError> {
    db.query_row("SELECT json_object('id',id,'title',title,'revision',revision,'created_at',created_at,'updated_at',updated_at) FROM chat_sessions WHERE id=?",[sid],|r|parse(r.get(0)?)).optional().map_err(ApiError::internal)?.ok_or_else(||ApiError::missing("会话不存在"))
}
fn event(db: &Connection, rid: &str, kind: &str, data: Value) -> Result<i64, ApiError> {
    db.execute("UPDATE chat_runs SET cursor=cursor+1 WHERE id=?",[rid]).map_err(ApiError::internal)?;
    let cursor: i64=db.query_row("SELECT cursor FROM chat_runs WHERE id=?",[rid],|r|r.get(0)).map_err(ApiError::internal)?;
    db.execute("INSERT INTO chat_events(run_id,seq,kind,data) VALUES(?,?,?,?)",params![rid,cursor,kind,data.to_string()]).map_err(ApiError::internal)?;
    Ok(cursor)
}
fn active(db: &Connection, rid: &str, privacy: &str) -> Result<(), ApiError> {
    let status: String=db.query_row("SELECT state FROM chat_runs WHERE id=?",[rid],|r|r.get(0)).optional().map_err(ApiError::internal)?.ok_or_else(||ApiError::missing("运行不存在"))?;
    if !matches!(status.as_str(), "queued"|"running") { return Err(err("RUN_STOPPED","运行已停止")); }
    if fingerprint(db)? != privacy { return Err(err("PRIVACY_CHANGED","隐私设置已变化，请重试")); }
    Ok(())
}
fn finish(db:&Connection,rid:&str,state:&str,code:Option<&str>,message:Option<&str>)->Result<(),ApiError>{
    let tx=db.unchecked_transaction().map_err(ApiError::internal)?;
    let changed=tx.execute("UPDATE chat_runs SET state=?,error_code=?,error_message=? WHERE id=? AND state IN('queued','running','cancelling')",params![state,code,message,rid]).map_err(ApiError::internal)?;
    if changed>0 {
        tx.execute("UPDATE chat_tools SET status='failed' WHERE run_id=? AND status='running'",[rid]).map_err(ApiError::internal)?;
        event(&tx,rid,"terminal",json!({"state":state,"error_code":code,"error_message":message}))?;
        tx.execute("UPDATE chat_sessions SET updated_at=? WHERE id=(SELECT session_id FROM chat_runs WHERE id=?)",params![now(),rid]).map_err(ApiError::internal)?;
    }
    tx.commit().map_err(ApiError::internal)
}

pub(super) fn register(db:&Connection)->rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS chat_config(id INTEGER PRIMARY KEY CHECK(id=1),data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS chat_sessions(id TEXT PRIMARY KEY,request_id TEXT UNIQUE NOT NULL,title TEXT NOT NULL,revision INTEGER NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS chat_messages(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,role TEXT NOT NULL,body TEXT NOT NULL,run_id TEXT,mentions TEXT NOT NULL,created_at TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS chat_runs(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,request_id TEXT UNIQUE NOT NULL,payload TEXT NOT NULL,accepted TEXT NOT NULL,state TEXT NOT NULL,purpose TEXT NOT NULL,error_code TEXT,error_message TEXT,user_message_id TEXT,assistant_message_id TEXT,retry_of TEXT,cursor INTEGER NOT NULL DEFAULT 0,privacy TEXT NOT NULL,usage TEXT,created_at TEXT NOT NULL);
      CREATE UNIQUE INDEX IF NOT EXISTS chat_one_active ON chat_runs(session_id) WHERE state IN('queued','running','cancelling');
      CREATE TABLE IF NOT EXISTS chat_events(run_id TEXT NOT NULL REFERENCES chat_runs(id) ON DELETE CASCADE,seq INTEGER NOT NULL,kind TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(run_id,seq));
      CREATE TABLE IF NOT EXISTS chat_tools(id TEXT PRIMARY KEY,run_id TEXT NOT NULL REFERENCES chat_runs(id) ON DELETE CASCADE,name TEXT NOT NULL,input TEXT NOT NULL,result TEXT,status TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS chat_reads(id TEXT PRIMARY KEY,run_id TEXT NOT NULL REFERENCES chat_runs(id) ON DELETE CASCADE,document_id INTEGER NOT NULL,title TEXT NOT NULL,revision INTEGER NOT NULL,source_hash TEXT NOT NULL,body_hash TEXT NOT NULL,start_line INTEGER NOT NULL,end_line INTEGER NOT NULL,body TEXT NOT NULL,citation_key TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS chat_citations(id TEXT PRIMARY KEY,run_id TEXT NOT NULL REFERENCES chat_runs(id) ON DELETE CASCADE,message_id TEXT NOT NULL,read_id TEXT NOT NULL REFERENCES chat_reads(id) ON DELETE CASCADE);
      CREATE TABLE IF NOT EXISTS chat_compactions(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,through INTEGER NOT NULL,summary TEXT NOT NULL,created_at TEXT NOT NULL);")?;
    db.execute("INSERT OR IGNORE INTO chat_config VALUES(1,?)",[json!({"revision":1,"enabled":false,"endpoint":"http://127.0.0.1:11440","model":"linkly-qwen3-chat:q8","status":"unchecked","context_length":null,"capabilities":[],"error":null}).to_string()])?;
    let mut stmt=db.prepare("SELECT id FROM chat_runs WHERE state IN('queued','running','cancelling')")?;
    let interrupted=stmt.query_map([],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
    drop(stmt);
    for rid in interrupted { finish(db,&rid,"interrupted",Some("SERVER_RESTARTED"),Some("服务重启中断了生成，可重试并保留原回复")).map_err(|e|rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(e.2))))?; }
    Ok(())
}
pub(super) fn routes()->Router<Shared>{
    Router::new()
      .route("/api/v1/chat/models",get(model_get).put(model_put))
      .route("/api/v1/chat/models/check",post(model_check))
      .route("/api/v1/chat/sessions",get(list).post(create))
      .route("/api/v1/chat/sessions/:id",get(snapshot).patch(rename).delete(remove))
      .route("/api/v1/chat/sessions/:id/runs",post(submit))
      .route("/api/v1/chat/sessions/:id/compact",post(compact))
      .route("/api/v1/chat/runs/:id/events",get(events))
      .route("/api/v1/chat/runs/:id/cancel",post(cancel))
      .route("/api/v1/chat/mentions",get(tools::mentions))
      .route("/api/v1/chat/citations/:id",get(tools::citation))
      .route("/api/v1/chat/reads/:id",get(tools::read_preview))
      .route("/api/v1/chat/messages/:id/export",get(export))
}
fn config(db:&Connection)->Result<Value,ApiError>{ db.query_row("SELECT data FROM chat_config WHERE id=1",[],|r|parse(r.get(0)?)).map_err(ApiError::internal) }
pub(super) fn config_view(db:&Connection)->Result<Value,ApiError>{config(db)}
async fn model_get(State(state):State<Shared>)->ApiResult<Value>{Ok(Json(config(&state.lock().unwrap().db)?))}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct ModelInput { revision:i64, enabled:bool, endpoint:String, model:String }
async fn model_put(State(state):State<Shared>,headers:HeaderMap,Json(input):Json<ModelInput>)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;
    let endpoint=crate::models::validate_endpoint(&input.endpoint)?;
    if input.model.trim().is_empty() || input.model.len()>200 || input.model.chars().any(char::is_control){return Err(ApiError::bad("模型名称无效"));}
    let app=state.lock().unwrap(); let old=config(&app.db)?;
    if old["revision"].as_i64()!=Some(input.revision){return Err(err("CONFIG_CONFLICT","模型配置已变化"));}
    let cfg=json!({"revision":input.revision+1,"enabled":input.enabled,"endpoint":endpoint,"model":input.model.trim(),"status":"unchecked","context_length":null,"capabilities":[],"error":null});
    app.db.execute("UPDATE chat_config SET data=? WHERE id=1",[cfg.to_string()]).map_err(ApiError::internal)?;
    Ok(Json(cfg))
}
async fn model_check(State(state):State<Shared>,headers:HeaderMap)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;
    let mut cfg={config(&state.lock().unwrap().db)?};
    let result=engine::show(&cfg).await;
    let app=state.lock().unwrap(); if config(&app.db)?["revision"]!=cfg["revision"]{return Err(err("CONFIG_CONFLICT","检查期间配置已变化"));}
    match result {
        Ok(value)=>{
            cfg["capabilities"]=value["capabilities"].clone();
            let supported=value["capabilities"].as_array().is_some_and(|a|a.iter().any(|v|v=="tools")&&a.iter().any(|v|v=="completion"));
            cfg["status"]=json!(if supported {"ready"}else{"unsupported"});
            cfg["error"]=if supported {Value::Null}else{json!("该模型不支持文本生成与 tools，请选择生成模型")};
            cfg["context_length"]=value["model_info"].as_object().and_then(|o|o.iter().find(|(k,_)|k.ends_with(".context_length")).map(|(_,v)|v.clone())).unwrap_or(Value::Null);
        },
        Err(e)=>{cfg["status"]=json!("unavailable");cfg["error"]=json!(e.2);cfg["capabilities"]=json!([]);cfg["context_length"]=Value::Null;}
    }
    app.db.execute("UPDATE chat_config SET data=? WHERE id=1",[cfg.to_string()]).map_err(ApiError::internal)?;
    Ok(Json(cfg))
}
async fn list(State(state):State<Shared>)->ApiResult<Value>{
    let app=state.lock().unwrap(); let items=rows(&app.db,"SELECT json_object('id',id,'title',title,'revision',revision,'created_at',created_at,'updated_at',updated_at) FROM chat_sessions WHERE ?='' ORDER BY updated_at DESC,id DESC","")?;
    projection(&app.db,json!(items))
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct RequestId{request_id:String}
async fn create(State(state):State<Shared>,headers:HeaderMap,Json(input):Json<RequestId>)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?; uuid(&input.request_id)?;
    let app=state.lock().unwrap();let sid=id();let at=now();
    app.db.execute("INSERT OR IGNORE INTO chat_sessions VALUES(?,?,'新对话',1,?,?)",params![sid,input.request_id,at,at]).map_err(ApiError::internal)?;
    let sid:String=app.db.query_row("SELECT id FROM chat_sessions WHERE request_id=?",[input.request_id],|r|r.get(0)).map_err(ApiError::internal)?;
    projection(&app.db,session(&app.db,&sid)?)
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct Rename{title:String,revision:i64}
async fn rename(State(state):State<Shared>,Path(sid):Path<String>,headers:HeaderMap,Json(input):Json<Rename>)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;if input.title.trim().is_empty()||input.title.chars().count()>100{return Err(ApiError::bad("标题需为1至100字"));}
    let app=state.lock().unwrap();session(&app.db,&sid)?;
    if app.db.execute("UPDATE chat_sessions SET title=?,revision=revision+1,updated_at=? WHERE id=? AND revision=?",params![input.title.trim(),now(),sid,input.revision]).map_err(ApiError::internal)?==0{return Err(err("SESSION_CONFLICT","会话已变化，请刷新"));}
    projection(&app.db,session(&app.db,&sid)?)
}
async fn remove(State(state):State<Shared>,Path(sid):Path<String>,headers:HeaderMap)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;let app=state.lock().unwrap();
    let busy:bool=app.db.query_row("SELECT EXISTS(SELECT 1 FROM chat_runs WHERE session_id=? AND state IN('queued','running','cancelling'))",[&sid],|r|r.get(0)).map_err(ApiError::internal)?;
    if busy{return Err(err("RUN_ACTIVE","请先停止生成再删除会话"));}
    app.db.execute("DELETE FROM chat_sessions WHERE id=?",[sid]).map_err(ApiError::internal)?;Ok(Json(json!({"deleted":true})))
}
const RUNS:&str="SELECT json_object('id',id,'state',state,'purpose',purpose,'error_code',error_code,'error_message',error_message,'user_message_id',user_message_id,'assistant_message_id',assistant_message_id,'retry_of',retry_of,'cursor',cursor,'usage',json(usage)) FROM chat_runs WHERE session_id=? ORDER BY created_at,id";
const MESSAGES:&str="SELECT json_object('id',id,'role',role,'body',body,'run_id',run_id,'mentions',json(mentions),'created_at',created_at) FROM chat_messages WHERE session_id=? ORDER BY rowid";
async fn snapshot(State(state):State<Shared>,Path(sid):Path<String>)->ApiResult<Value>{
    let app=state.lock().unwrap();let db=&app.db;
    projection(db,json!({"session":session(db,&sid)?,"messages":rows(db,MESSAGES,&sid)?,"runs":rows(db,RUNS,&sid)?,
      "tools":rows(db,"SELECT json_object('id',t.id,'run_id',run_id,'name',name,'input',json(input),'result',json(result),'status',status) FROM chat_tools t JOIN chat_runs r ON r.id=t.run_id WHERE r.session_id=? ORDER BY t.rowid",&sid)?,
      "reads":rows(db,"SELECT json_object('id',d.id,'run_id',run_id,'document_id',document_id,'title',title,'revision',revision,'start_line',start_line,'end_line',end_line,'citation_key',citation_key) FROM chat_reads d JOIN chat_runs r ON r.id=d.run_id WHERE r.session_id=? ORDER BY d.rowid",&sid)?,
      "citations":rows(db,"SELECT json_object('id',c.id,'run_id',c.run_id,'message_id',message_id,'read_id',read_id,'key',citation_key,'title',title,'document_id',document_id,'start_line',start_line,'end_line',end_line) FROM chat_citations c JOIN chat_reads d ON d.id=c.read_id JOIN chat_runs r ON r.id=c.run_id WHERE r.session_id=? ORDER BY c.rowid",&sid)?,
      "compactions":rows(db,"SELECT json_object('id',id,'through',through,'summary',summary,'created_at',created_at) FROM chat_compactions WHERE session_id=? ORDER BY rowid",&sid)?}))
}
#[derive(Clone,Serialize,Deserialize)] #[serde(tag="kind",rename_all="lowercase",deny_unknown_fields)] enum Mention{Library{id:i64},Document{id:i64},Folder{root_id:i64,relative_path:String}}
#[derive(Serialize,Deserialize)] #[serde(deny_unknown_fields)] struct Submit{request_id:String,expected_session_revision:i64,message:String,#[serde(default)] mentions:Vec<Mention>,retry_of:Option<String>}
async fn submit(State(state):State<Shared>,Path(sid):Path<String>,headers:HeaderMap,Json(input):Json<Submit>)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;let result=accept(&state,&sid,input,"answer")?;if result.1{tokio::spawn(engine::run(state,result.0["run_id"].as_str().unwrap().into()));}Ok(Json(result.0))
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct Compact{request_id:String,expected_session_revision:i64}
async fn compact(State(state):State<Shared>,Path(sid):Path<String>,headers:HeaderMap,Json(input):Json<Compact>)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;
    let result=accept(&state,&sid,Submit{request_id:input.request_id,expected_session_revision:input.expected_session_revision,message:String::new(),mentions:vec![],retry_of:None},"compact")?;
    if result.1{tokio::spawn(engine::run(state,result.0["run_id"].as_str().unwrap().into()));}Ok(Json(result.0))
}
fn accept(state:&Shared,sid:&str,mut input:Submit,purpose:&str)->Result<(Value,bool),ApiError>{
    uuid(&input.request_id)?;
    if input.message.len()>24000||input.mentions.len()>16||(purpose=="answer"&&input.message.trim().is_empty()){return Err(ApiError::bad("消息为空或超过长度上限"));}
    let payload=json!({"session_id":sid,"purpose":purpose,"input":input}).to_string();
    let app=state.lock().unwrap();let db=&app.db;
    let prior:Option<(String,String)>=db.query_row("SELECT payload,accepted FROM chat_runs WHERE request_id=?",[&input.request_id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(ApiError::internal)?;
    if let Some((old,result))=prior{if old!=payload{return Err(err("IDEMPOTENCY_CONFLICT","相同 request_id 的内容不一致"));}return Ok((serde_json::from_str(&result).map_err(ApiError::internal)?,false));}
    let s=session(db,sid)?;if s["revision"].as_i64()!=Some(input.expected_session_revision){return Err(err("SESSION_CONFLICT","会话已变化，请刷新"));}
    let cfg=config(db)?;if cfg["enabled"]!=true||cfg["status"]!="ready"{return Err(err("MODEL_NOT_READY","请启用并检查支持工具的本机模型"));}
    if db.query_row("SELECT EXISTS(SELECT 1 FROM chat_runs WHERE session_id=? AND state IN('queued','running','cancelling'))",[sid],|r|r.get::<_,bool>(0)).map_err(ApiError::internal)?{return Err(err("RUN_ACTIVE","此会话正在生成"));}
    let mut uid=Some(id());
    if let Some(retry)=&input.retry_of{
        let (message_id,body,mentions):(String,String,String)=db.query_row("SELECT m.id,m.body,m.mentions FROM chat_runs r JOIN chat_messages m ON m.id=r.user_message_id WHERE r.id=? AND r.session_id=? AND r.purpose='answer' AND r.state NOT IN('queued','running','cancelling')",params![retry,sid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(ApiError::internal)?.ok_or_else(||ApiError::bad("重试来源无效"))?;
        uid=Some(message_id); input.message=body;input.mentions=serde_json::from_str(&mentions).map_err(ApiError::internal)?;
    }
    tools::validate_mentions(&app,&input.mentions)?;
    if purpose=="compact"{uid=None;}
    let aid=if purpose=="answer"{Some(id())}else{None};let rid=id();let at=now();let privacy=fingerprint(db)?;
    let accepted=json!({"session_id":sid,"run_id":rid,"user_message_id":uid,"assistant_message_id":aid,"cursor":0,"session_revision":input.expected_session_revision+1});
    let tx=db.unchecked_transaction().map_err(ApiError::internal)?;
    tx.execute("INSERT INTO chat_runs(id,session_id,request_id,payload,accepted,state,purpose,user_message_id,assistant_message_id,retry_of,privacy,created_at) VALUES(?,?,?,?,?,'queued',?,?,?,?,?,?)",params![rid,sid,input.request_id,payload,accepted.to_string(),purpose,uid,aid,input.retry_of,privacy,at]).map_err(ApiError::internal)?;
    if purpose=="answer"{
      if input.retry_of.is_none(){tx.execute("INSERT INTO chat_messages VALUES(?,?,'user',?,?,?,?)",params![uid,sid,input.message,rid,serde_json::to_string(&input.mentions).map_err(ApiError::internal)?,at]).map_err(ApiError::internal)?;}
      tx.execute("INSERT INTO chat_messages VALUES(?,?,'assistant','',?,'[]',?)",params![aid,sid,rid,at]).map_err(ApiError::internal)?;
    }
    tx.execute("UPDATE chat_sessions SET revision=revision+1,updated_at=? WHERE id=?",params![at,sid]).map_err(ApiError::internal)?;
    event(&tx,&rid,"queued",json!({"run_id":rid}))?;tx.commit().map_err(ApiError::internal)?;
    Ok((accepted,true))
}
#[derive(Deserialize)]struct EventQuery{after:Option<i64>,limit:Option<usize>,wait_ms:Option<u64>}
async fn events(State(state):State<Shared>,Path(rid):Path<String>,Query(query):Query<EventQuery>)->ApiResult<Value>{
    let after=query.after.unwrap_or(0);if after<0{return Err(ApiError::bad("游标无效"));}let limit=query.limit.unwrap_or(100).clamp(1,200);let deadline=tokio::time::Instant::now()+Duration::from_millis(query.wait_ms.unwrap_or(0).min(15000));
    loop{
        let value={
            let app=state.lock().unwrap();let db=&app.db;
            let (status,cursor):(String,i64)=db.query_row("SELECT state,cursor FROM chat_runs WHERE id=?",[&rid],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(ApiError::internal)?.ok_or_else(||ApiError::missing("运行不存在"))?;
            let terminal=!matches!(status.as_str(),"queued"|"running"|"cancelling");
            let mut stmt=db.prepare("SELECT seq,kind,data FROM chat_events WHERE run_id=? AND seq>? ORDER BY seq LIMIT ?").map_err(ApiError::internal)?;
            let events=stmt.query_map(params![rid,after,limit],|r|Ok(json!({"seq":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"data":parse(r.get(2)?)?}))).map_err(ApiError::internal)?.collect::<Result<Vec<_>,_>>().map_err(ApiError::internal)?;
            let next=events.last().and_then(|v|v["seq"].as_i64()).unwrap_or(after);
            if terminal||!events.is_empty()||tokio::time::Instant::now()>=deadline {Some(projection(db,json!({"events":events,"next_cursor":next,"has_more":next<cursor,"terminal":terminal}))?)}else{None}
        };
        if let Some(value)=value{return Ok(value);}tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
async fn cancel(State(state):State<Shared>,Path(rid):Path<String>,headers:HeaderMap)->ApiResult<Value>{
    agent::require_owner_origin(&headers)?;let app=state.lock().unwrap();
    let exists:bool=app.db.query_row("SELECT EXISTS(SELECT 1 FROM chat_runs WHERE id=?)",[&rid],|r|r.get(0)).map_err(ApiError::internal)?;if !exists{return Err(ApiError::missing("运行不存在"));}
    finish(&app.db,&rid,"cancelled",None,None)?;
    let status:String=app.db.query_row("SELECT state FROM chat_runs WHERE id=?",[&rid],|r|r.get(0)).map_err(ApiError::internal)?;
    Ok(Json(json!({"id":rid,"state":status})))
}
#[derive(Deserialize)]struct Export{format:Option<String>}
async fn export(State(state):State<Shared>,Path(mid):Path<String>,Query(query):Query<Export>)->ApiResult<Value>{
    let app=state.lock().unwrap();let mut body:String=app.db.query_row("SELECT body FROM chat_messages WHERE id=?",[&mid],|r|r.get(0)).optional().map_err(ApiError::internal)?.ok_or_else(||ApiError::missing("消息不存在"))?;
    Protection::load(&app.db)?.mask_text(&mut body);
    let format=query.format.as_deref().unwrap_or("markdown");
    let (ext,mime,content)=match format{"markdown"=>("md","text/markdown;charset=utf-8",body),"html"=>("html","text/html;charset=utf-8",format!("<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>Linkly 回复</title><body><pre style=\"white-space:pre-wrap\">{}</pre></body></html>",body.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;").replace('\'',"&#39;"))),_=>return Err(ApiError::bad("仅支持 markdown 或 html"))};
    Ok(Json(json!({"filename":format!("linkly-{}.{}",mid,ext),"mime":mime,"content":content})))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture()->(tempfile::TempDir,Shared,String){
        let dir=tempfile::tempdir().unwrap();let app=crate::open_app(dir.path()).unwrap();let sid=id();let at=now();
        app.db.execute("INSERT INTO chat_sessions VALUES(?,?,'测试',1,?,?)",params![sid,id(),at,at]).unwrap();
        let mut cfg=config(&app.db).unwrap();cfg["enabled"]=json!(true);cfg["status"]=json!("ready");app.db.execute("UPDATE chat_config SET data=?",[cfg.to_string()]).unwrap();
        (dir,std::sync::Arc::new(std::sync::Mutex::new(app)),sid)
    }
    fn input(request:&str,revision:i64,message:&str)->Submit{Submit{request_id:request.into(),expected_session_revision:revision,message:message.into(),mentions:vec![],retry_of:None}}
    #[test]
    fn retry_idempotency_active_constraint_and_restart_preserve_messages(){
        let (_dir,state,sid)=fixture();let request=id();let (first,new)=accept(&state,&sid,input(&request,1,"查找约定"),"answer").unwrap();assert!(new);
        let (again,new)=accept(&state,&sid,input(&request,1,"查找约定"),"answer").unwrap();assert_eq!(first,again);assert!(!new);
        assert_eq!(accept(&state,&sid,input(&request,1,"不同内容"),"answer").unwrap_err().1,"IDEMPOTENCY_CONFLICT");
        assert_eq!(accept(&state,&sid,input(&id(),2,"第二次"),"answer").unwrap_err().1,"RUN_ACTIVE");
        let rid=first["run_id"].as_str().unwrap();
        {
          let app=state.lock().unwrap();register(&app.db).unwrap();register(&app.db).unwrap();
          let count:i64=app.db.query_row("SELECT count(*) FROM chat_events WHERE run_id=? AND kind='terminal'",[rid],|r|r.get(0)).unwrap();assert_eq!(count,1);
          assert_eq!(app.db.query_row("SELECT state FROM chat_runs WHERE id=?",[rid],|r|r.get::<_,String>(0)).unwrap(),"interrupted");
        }
        let mut retry=input(&id(),2,"caller cannot replace original");retry.retry_of=Some(rid.into());let (second,_)=accept(&state,&sid,retry,"answer").unwrap();
        assert_eq!(second["user_message_id"],first["user_message_id"]);assert_ne!(second["assistant_message_id"],first["assistant_message_id"]);
        let app=state.lock().unwrap();assert_eq!(app.db.query_row("SELECT count(*) FROM chat_messages WHERE session_id=?",[sid],|r|r.get::<_,i64>(0)).unwrap(),3);
    }
    #[tokio::test]
    async fn real_read_evidence_privacy_versions_and_cancel_cas(){
        let (dir,state,sid)=fixture();let root=dir.path().canonicalize().unwrap().join("fixture");std::fs::create_dir(&root).unwrap();let path=root.join("proof.txt");let body="事实一\npassword=fixture-secret\n事实三";std::fs::write(&path,body).unwrap();
        {
          let app=state.lock().unwrap();app.db.execute("INSERT INTO roots(id,path) VALUES(99,?)",[root.to_str().unwrap()]).unwrap();
          app.db.execute("INSERT INTO documents VALUES(501,?,'proof.txt',?,?,1,'ready')",params![path.to_str().unwrap(),crate::digest(body.as_bytes()),body]).unwrap();app.db.execute("INSERT INTO root_documents VALUES(99,501)",[]).unwrap();
        }
        let (accepted,_)=accept(&state,&sid,input(&id(),1,"读取事实"),"answer").unwrap();let rid=accepted["run_id"].as_str().unwrap();let privacy=fingerprint(&state.lock().unwrap().db).unwrap();
        assert!(tools::execute(&state,rid,&privacy,"read",&json!({"document_id":501,"start_line":0})).await.is_err());
        let read=tools::execute(&state,rid,&privacy,"read",&json!({"document_id":501,"start_line":1,"end_line":3})).await.unwrap();assert!(!read["body"].as_str().unwrap().contains("fixture-secret"));
        let read_id=read["citation_key"].as_str().unwrap().strip_prefix("[[cite:").unwrap().strip_suffix("]]").unwrap();
        let Json(preview)=tools::read_preview(State(state.clone()),Path(read_id.into())).await.unwrap();assert_eq!(preview["status"],"current");
        std::fs::write(&path,"changed source").unwrap();let Json(preview)=tools::read_preview(State(state.clone()),Path(read_id.into())).await.unwrap();assert_eq!(preview["status"],"changed");assert!(!preview["body"].as_str().unwrap().contains("fixture-secret"));
        {
          let app=state.lock().unwrap();finish(&app.db,rid,"cancelled",None,None).unwrap();finish(&app.db,rid,"failed",Some("LATE"),None).unwrap();assert_eq!(app.db.query_row("SELECT state FROM chat_runs WHERE id=?",[rid],|r|r.get::<_,String>(0)).unwrap(),"cancelled");
          assert_eq!(app.db.query_row("SELECT count(*) FROM chat_events WHERE run_id=? AND kind='terminal'",[rid],|r|r.get::<_,i64>(0)).unwrap(),1);
        }
        assert_eq!(tools::execute(&state,rid,&privacy,"read",&json!({"document_id":501})).await.unwrap_err().1,"RUN_STOPPED");
        state.lock().unwrap().db.execute("DELETE FROM roots WHERE id=99",[]).unwrap();let Json(preview)=tools::read_preview(State(state.clone()),Path(read_id.into())).await.unwrap();assert_eq!(preview["status"],"unavailable");assert_eq!(preview["body"],"");
    }
    #[test]
    fn privacy_change_invalidates_running_context_and_reprojects_saved_history(){
        let (_dir,state,sid)=fixture();let (accepted,_)=accept(&state,&sid,input(&id(),1,"phone=13800138000"),"answer").unwrap();let app=state.lock().unwrap();let hash=fingerprint(&app.db).unwrap();let rid=accepted["run_id"].as_str().unwrap();assert!(active(&app.db,rid,&hash).is_ok());
        let mut policy:Value=app.db.query_row("SELECT policy FROM privacy_policy",[],|r|parse(r.get(0)?)).unwrap();policy["types"].as_array_mut().unwrap().push(json!("phone"));app.db.execute("UPDATE privacy_policy SET policy=?",[policy.to_string()]).unwrap();
        assert_eq!(active(&app.db,rid,&hash).unwrap_err().1,"PRIVACY_CHANGED");let Json(value)=projection(&app.db,json!(rows(&app.db,MESSAGES,&sid).unwrap())).unwrap();assert!(!value.to_string().contains("13800138000"));
    }
}
