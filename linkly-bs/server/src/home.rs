use crate::{agent, digest, notes, telemetry, ApiError, ApiResult, Shared};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    Json,
};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

fn now() -> String {
    OffsetDateTime::now_utc().format(&Rfc3339).unwrap()
}
pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS home_discoveries(path_hash TEXT PRIMARY KEY, first_seen TEXT); CREATE TABLE IF NOT EXISTS home_searches(action_id TEXT PRIMARY KEY, at TEXT NOT NULL); CREATE TABLE IF NOT EXISTS home_state(id INTEGER PRIMARY KEY CHECK(id=1), history_since TEXT NOT NULL, hidden INTEGER NOT NULL DEFAULT 0, sources INTEGER NOT NULL DEFAULT 0, agent INTEGER NOT NULL DEFAULT 0, search INTEGER NOT NULL DEFAULT 0, gaps INTEGER NOT NULL DEFAULT 0);")?;
    let has_chat = {
        let mut columns = tx.prepare("PRAGMA table_info(home_state)")?;
        let names = columns.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>,_>>()?;
        names.iter().any(|name| name == "chat")
    };
    if !has_chat { tx.execute_batch("ALTER TABLE home_state ADD COLUMN chat INTEGER NOT NULL DEFAULT 0;")?; }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS home_chat_completions(run_id TEXT PRIMARY KEY,at TEXT NOT NULL);")?;
    let inserted = tx.execute("INSERT OR IGNORE INTO home_state(id,history_since,sources,agent,gaps) VALUES(1,?,EXISTS(SELECT 1 FROM roots WHERE id>0),EXISTS(SELECT 1 FROM activity_calls WHERE status BETWEEN 200 AND 299 AND operation IN ('search','read','list','explore','find_paths','outline','grep')),NOT (SELECT record_logs FROM activity_settings WHERE id=1))", [now()])?;
    if inserted != 0 {
        let paths = {
            let mut s = tx.prepare("SELECT path FROM documents")?;
            let rows = s.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for path in paths {
            tx.execute(
                "INSERT OR IGNORE INTO home_discoveries VALUES(?,NULL)",
                [digest(path.as_bytes())],
            )?;
        }
    }
    tx.commit()
}
pub(super) fn chat_completed(db: &Connection, run_id: &str) -> Result<(), ApiError> {
    db.execute("UPDATE home_state SET chat=1 WHERE id=1", []).map_err(ApiError::internal)?;
    if telemetry::recording_enabled(db)? {
        db.execute("INSERT OR IGNORE INTO home_chat_completions(run_id,at) VALUES(?,?)",params![run_id,now()]).map_err(ApiError::internal)?;
        db.execute("DELETE FROM home_chat_completions WHERE julianday(at)<julianday('now','-40 days')",[]).map_err(ApiError::internal)?;
    }
    Ok(())
}
pub(super) fn discovery(db: &Connection, path: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO home_discoveries VALUES(?,?)",
        params![digest(path.as_bytes()), now()],
    )?;
    Ok(())
}
pub(super) fn search_record(db: &Connection, id: &str) -> Result<(), ApiError> {
    let id = match uuid::Uuid::parse_str(id) {
        Ok(id) => id.to_string(),
        Err(_) => return Ok(()),
    };
    let tx = db.unchecked_transaction().map_err(ApiError::internal)?;
    tx.execute("UPDATE home_state SET search=1 WHERE id=1", [])
        .map_err(ApiError::internal)?;
    if telemetry::recording_enabled(&tx)? {
        tx.execute(
            "INSERT OR IGNORE INTO home_searches VALUES(?,?)",
            params![id, now()],
        )
        .map_err(ApiError::internal)?;
        tx.execute(
            "DELETE FROM home_searches WHERE julianday(at)<julianday('now','-40 days')",
            [],
        )
        .map_err(ApiError::internal)?;
    }
    tx.commit().map_err(ApiError::internal)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GuideInput {
    hidden: bool,
}
pub(super) async fn guide(State(state): State<Shared>) -> ApiResult<Value> {
    let app = state.lock().unwrap();
    let (hidden, sources, agent, search, chat): (bool, bool, bool, bool, bool) = app
        .db
        .query_row(
            "SELECT hidden,sources,agent,search,chat FROM home_state WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(ApiError::internal)?;
    Ok(Json(
        json!({"hidden":hidden,"steps":[{"id":"sources","status":if sources {"complete"} else {"pending"}},{"id":"agent","status":if agent {"complete"} else {"pending"}},{"id":"clips","status":"unsupported"},{"id":"search","status":if search {"complete"} else {"pending"}},{"id":"chat","status":if chat {"complete"} else {"pending"}}]}),
    ))
}
pub(super) async fn set_guide(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<GuideInput>,
) -> ApiResult<Value> {
    agent::require_owner_origin(&headers)?;
    state
        .lock()
        .unwrap()
        .db
        .execute("UPDATE home_state SET hidden=? WHERE id=1", [input.hidden])
        .map_err(ApiError::internal)?;
    guide(State(state)).await
}
pub(super) async fn assets(State(state): State<Shared>) -> ApiResult<Value> {
    let data = state.lock().unwrap().data_dir.clone();
    let note_count = notes::unique_notes(&data.join(notes::DIRECTORY))
        .map_err(ApiError::internal)?
        .len();
    let app = state.lock().unwrap();
    let db = &app.db;
    let roots: i64 = db
        .query_row("SELECT count(*) FROM roots WHERE id>0", [], |r| r.get(0))
        .map_err(ApiError::internal)?;
    let libraries: i64 = db
        .query_row("SELECT count(*) FROM local_libraries", [], |r| r.get(0))
        .map_err(ApiError::internal)?;
    let status = app.status().map_err(ApiError::internal)?;
    let updated: Option<String> = db
        .query_row(
            "SELECT updated_at FROM index_update_clock WHERE id=1",
            [],
            |r| r.get(0),
        )
        .map_err(ApiError::internal)?;
    let (history,unknown):(String,i64) = db.query_row("SELECT history_since,(SELECT count(*) FROM home_discoveries WHERE first_seen IS NULL) FROM home_state WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ApiError::internal)?;
    let added:i64 = db.query_row("SELECT count(*) FROM home_discoveries WHERE julianday(first_seen)>=julianday(date('now','-' || ((cast(strftime('%w','now') as integer)+6)%7) || ' days')) AND julianday(first_seen)<=julianday('now')",[],|r|r.get(0)).map_err(ApiError::internal)?;
    let mut formats = BTreeMap::<String, i64>::new();
    let mut stmt = db
        .prepare("SELECT path FROM documents")
        .map_err(ApiError::internal)?;
    let paths = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(ApiError::internal)?;
    for path in paths {
        let path = path.map_err(ApiError::internal)?;
        let ext = Path::new(&path)
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("其他")
            .to_ascii_uppercase();
        *formats.entry(ext).or_default() += 1;
    }
    let formats: Vec<_> = formats
        .into_iter()
        .map(|(name, count)| json!({"name":name,"count":count}))
        .collect();
    let mut stmt=db.prepare("SELECT substr(first_seen,1,10),count(*) FROM home_discoveries WHERE julianday(first_seen)>=julianday('now','-90 days') AND julianday(first_seen)<=julianday('now') GROUP BY 1 ORDER BY 1").map_err(ApiError::internal)?;
    let daily = stmt
        .query_map([], |r| {
            Ok(json!({"date":r.get::<_,String>(0)?,"count":r.get::<_,i64>(1)?}))
        })
        .map_err(ApiError::internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::internal)?;
    Ok(Json(
        json!({"sampledAt":now(),"roots":roots,"libraries":libraries,"notes":note_count,"clips":{"state":"unavailable","reason":"未启用"},"index":{"paused":status.paused,"pending":status.pending,"failed":status.failed,"updatedAt":updated},"documents":{"total":status.discovered,"thisWeek":added,"unknownDiscoveryDates":unknown,"historySince":history,"daily":daily,"formats":formats}}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Range {
    days: Option<u32>,
}
pub(super) async fn usage(
    State(state): State<Shared>,
    Query(range): Query<Range>,
) -> ApiResult<Value> {
    let days = range.days.unwrap_or(7);
    if days != 7 && days != 30 {
        return Err(ApiError::bad("仅支持 7 或 30 天"));
    }
    let app = state.lock().unwrap();
    let db = &app.db;
    let span = format!("-{days} days");
    let (calls,reads):(i64,i64)=db.query_row("SELECT count(*),count(DISTINCT CASE WHEN operation='read' AND status BETWEEN 200 AND 299 THEN document_id END) FROM activity_calls WHERE julianday(at)>=julianday('now',?) AND julianday(at)<=julianday('now')",[&span],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ApiError::internal)?;
    let chat_completed: i64 = db.query_row("SELECT count(*) FROM home_chat_completions WHERE julianday(at)>=julianday('now',?) AND julianday(at)<=julianday('now')",[&span],|r|r.get(0)).map_err(ApiError::internal)?;
    let (identified,unidentified):(i64,i64)=db.query_row("SELECT count(DISTINCT CASE WHEN client!='未标识应用' THEN client END),coalesce(sum(client='未标识应用'),0) FROM activity_calls WHERE julianday(at)>=julianday('now','-7 days') AND julianday(at)<=julianday('now') AND status BETWEEN 200 AND 299 AND operation IN ('search','read','list','explore','find_paths','outline','grep')",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ApiError::internal)?;
    let (history, gaps): (String, bool) = db
        .query_row(
            "SELECT history_since,gaps FROM home_state WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(ApiError::internal)?;
    let recording = telemetry::recording_enabled(db)?;
    let mut searches = Vec::new();
    let today = OffsetDateTime::now_utc().date();
    for n in (0..=days).rev() {
        let date = (today - Duration::days(n as i64)).to_string();
        let workspace:i64=db.query_row("SELECT count(*) FROM home_searches WHERE substr(at,1,10)=? AND julianday(at)>=julianday('now',?) AND julianday(at)<=julianday('now')",params![date,span],|r|r.get(0)).map_err(ApiError::internal)?;
        let agent_count:i64=db.query_row("SELECT count(*) FROM activity_calls WHERE substr(at,1,10)=? AND julianday(at)>=julianday('now',?) AND julianday(at)<=julianday('now') AND operation='search' AND status BETWEEN 200 AND 299",params![date,span],|r|r.get(0)).map_err(ApiError::internal)?;
        searches.push(json!({"date":date,"workspace":workspace,"agent":agent_count}));
    }
    let last:Option<String>=db.query_row("SELECT max(at) FROM activity_calls WHERE status BETWEEN 200 AND 299 AND julianday(at)<=julianday('now') AND operation IN ('search','read','list','explore','find_paths','outline','grep')",[],|r|r.get(0)).map_err(ApiError::internal)?;
    let enabled: bool = db
        .query_row("SELECT enabled FROM agent_policy WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(ApiError::internal)?;
    let ready = telemetry::integration_value(&app.data_dir)["mcp"]["ready"]
        .as_bool()
        .unwrap_or(false);
    Ok(Json(
        json!({"sampledAt":now(),"days":days,"timezone":"UTC","coverage":{"recordedSince":history,"recordingEnabled":recording,"hasKnownGaps":gaps},"calls":calls,"readDocuments":reads,"chat":{"completed":chat_completed},"searches":searches,"agents7d":{"identified":identified,"unidentifiedCalls":unidentified},"mcp":{"localApi":"running","agentEnabled":enabled,"prerequisitesReady":ready,"lastSuccessfulCall":last,"lan":"disabled","remote":"disabled"}}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_success_is_deduplicated_and_guide_survives_logs_disabled() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY);CREATE TABLE documents(path TEXT);").unwrap();
        telemetry::register(&db).unwrap();
        register(&db).unwrap();
        chat_completed(&db,"run-a").unwrap();
        chat_completed(&db,"run-a").unwrap();
        db.execute("UPDATE activity_settings SET record_logs=0 WHERE id=1",[]).unwrap();
        chat_completed(&db,"run-b").unwrap();
        register(&db).unwrap();
        let (completed,count):(bool,i64)=db.query_row("SELECT chat,(SELECT count(*) FROM home_chat_completions) FROM home_state",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!((completed,count),(true,1));
    }
    #[test]
    fn migration_and_search_preserve_history_without_double_counting() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY); CREATE TABLE documents(path TEXT); INSERT INTO documents VALUES('/old');").unwrap();
        telemetry::register(&db).unwrap();
        register(&db).unwrap();
        register(&db).unwrap();
        discovery(&db, "/old").unwrap();
        discovery(&db, "/new").unwrap();
        discovery(&db, "/new").unwrap();
        let (total, unknown): (i64, i64) = db
            .query_row(
                "SELECT count(*),sum(first_seen IS NULL) FROM home_discoveries",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((total, unknown), (2, 1));
        let id = uuid::Uuid::new_v4().to_string();
        search_record(&db, &id).unwrap();
        search_record(&db, &id).unwrap();
        db.execute("UPDATE activity_settings SET record_logs=0 WHERE id=1", [])
            .unwrap();
        search_record(&db, &uuid::Uuid::new_v4().to_string()).unwrap();
        let (count, completed): (i64, bool) = db
            .query_row(
                "SELECT (SELECT count(*) FROM home_searches),search FROM home_state",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((count, completed), (1, true));
    }
}
