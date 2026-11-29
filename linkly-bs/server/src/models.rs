use crate::{agent, digest, semantic, strategy, ApiError, ApiResult, App, Shared};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone)]
pub(super) struct RetentionState {
    revision: i64,
    config_revision: i64,
    pub status: &'static str,
    error: Option<String>,
    applied_at: Option<String>,
}
impl Default for RetentionState {
    fn default() -> Self {
        Self {
            revision: -1,
            config_revision: -1,
            status: "pending",
            error: None,
            applied_at: None,
        }
    }
}
fn retention_value(settings: &strategy::Settings) -> Value {
    if settings.model_idle_sleep {
        json!("5m")
    } else {
        json!(-1)
    }
}
pub(super) fn retention_view(app: &App, settings: &strategy::Settings) -> Value {
    let stale = app.retention.revision != settings.revision
        || load(&app.db).is_ok_and(|c| c.revision != app.retention.config_revision);
    json!({"desired":if settings.model_idle_sleep {"5m"} else {"-1"},"status":if stale {"pending"} else {app.retention.status},"error":app.retention.error,"applied_at":app.retention.applied_at,"asr":"per_task"})
}
async fn sync_retention_locked(state: &Shared) {
    loop {
        let snapshot = {
            let app = state.lock().unwrap();
            strategy::load(&app.db).ok().zip(load(&app.db).ok())
        };
        let Some((settings, cfg)) = snapshot else {
            return;
        };
        let result: Result<&'static str, ModelError> = async {
            let data=request(&cfg,"/api/ps",None).await?;
            let loaded=data["models"].as_array().ok_or(ModelError("invalid_output"))?.iter().any(|m|m["name"].as_str()==Some(&cfg.model) || m["model"].as_str()==Some(&cfg.model));
            if loaded {
                request(&cfg,"/api/embed",Some(json!({"model":cfg.model,"input":[],"keep_alive":retention_value(&settings)}))).await?;
                Ok("applied")
            } else { Ok("not_loaded") }
        }.await;
        let mut app = state.lock().unwrap();
        if !strategy::load(&app.db).is_ok_and(|s| s.revision == settings.revision)
            || !load(&app.db).is_ok_and(|c| c.revision == cfg.revision)
        {
            continue;
        }
        let (status, error) = match result {
            Ok(status) => (status, None),
            Err(error) => ("failed", Some(error.message().into())),
        };
        app.retention = RetentionState {
            revision: settings.revision,
            config_revision: cfg.revision,
            status,
            error,
            applied_at: (status == "applied").then(strategy::timestamp),
        };
        break;
    }
}
pub(super) fn start_retention(state: Shared) {
    tokio::spawn(async move {
        loop {
            let pending = {
                let app = state.lock().unwrap();
                strategy::load(&app.db).is_ok_and(|s| app.retention.revision != s.revision)
                    || load(&app.db).is_ok_and(|c| c.revision != app.retention.config_revision)
                    || matches!(app.retention.status, "pending" | "failed")
            };
            if pending {
                let io = state.lock().unwrap().model_io.clone();
                let _guard = io.lock().await;
                sync_retention_locked(&state).await;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

pub(super) const CHUNK_VERSION: &str = "chars1200-overlap120-max64-qwen-query-v1";
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Config {
    pub revision: i64,
    pub enabled: bool,
    pub endpoint: String,
    pub model: String,
    pub status: String,
    pub space_id: Option<String>,
    pub dimension: Option<usize>,
    pub model_digest: Option<String>,
    pub error: Option<String>,
    pub available_models: Vec<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            revision: 1,
            enabled: true,
            endpoint: "http://127.0.0.1:11439".into(),
            model: "linkly-qwen3-embedding:q8".into(),
            status: "unchecked".into(),
            space_id: None,
            dimension: None,
            model_digest: None,
            error: None,
            available_models: vec![],
        }
    }
}
pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS model_settings(id INTEGER PRIMARY KEY CHECK(id=1),config TEXT NOT NULL);")?;
    db.execute(
        "INSERT OR IGNORE INTO model_settings VALUES(1,?)",
        [serde_json::to_string(&Config::default()).unwrap()],
    )?;
    semantic::register(db)?;
    let mut cfg = load(db).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if cfg.enabled {
        cfg.status = "unchecked".into();
        cfg.error = None;
    }
    save(db, &cfg).map_err(|_| rusqlite::Error::InvalidQuery)
}
pub(super) fn load(db: &Connection) -> Result<Config, ApiError> {
    let raw: String = db
        .query_row("SELECT config FROM model_settings WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(ApiError::internal)?;
    serde_json::from_str(&raw).map_err(ApiError::internal)
}
pub(super) fn save(db: &Connection, cfg: &Config) -> Result<(), ApiError> {
    db.execute(
        "UPDATE model_settings SET config=? WHERE id=1",
        [serde_json::to_string(cfg).map_err(ApiError::internal)?],
    )
    .map_err(ApiError::internal)?;
    Ok(())
}
pub(super) fn snapshot(db: &Connection) -> Result<Value, ApiError> {
    let cfg = load(db)?;
    let (indexed, eligible) = semantic::coverage(db, &cfg, None)?;
    let enhancements = crate::enhancements::load(db).map_err(ApiError::internal)?;
    Ok(
        json!({"revision":cfg.revision,"embedding":{"enabled":cfg.enabled,"endpoint":cfg.endpoint,"provider":"ollama","model":cfg.model,"status":if cfg.enabled{cfg.status.as_str()}else{"disabled"},"space_id":cfg.space_id,"dimension":cfg.dimension,"model_digest":cfg.model_digest,"indexed":indexed,"eligible":eligible,"error":cfg.error,"available_models":cfg.available_models,"chunk_version":CHUNK_VERSION},"asr":{"enabled":enhancements.audio_transcription||enhancements.video_transcription,"provider":"sensevoice","model":"sensevoice-int8","status":crate::media::status(),"error":null},"llm":crate::chat::config_view(db)?}),
    )
}
pub(super) async fn settings(State(state): State<Shared>) -> ApiResult<Value> {
    Ok(Json(snapshot(&state.lock().unwrap().db)?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    enabled: bool,
    endpoint: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    revision: Option<i64>,
}
pub(super) async fn update_embedding(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Update>,
) -> ApiResult<Value> {
    agent::require_owner_origin(&headers)?;
    let app = state.lock().unwrap();
    let mut cfg = load(&app.db)?;
    if input.revision.is_some_and(|v| v != cfg.revision) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "MODEL_VERSION_CONFLICT".into(),
            "模型设置已变更，请重新载入".into(),
        ));
    }
    if input.provider.as_deref().is_some_and(|v| v != "ollama") {
        return Err(ApiError::bad("仅支持本机 Ollama"));
    }
    if let Some(endpoint) = input.endpoint {
        cfg.endpoint = validate_endpoint(&endpoint)?;
    }
    if let Some(model) = input.model {
        if model.is_empty()
            || model.len() > 200
            || !model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_:./".contains(c))
        {
            return Err(ApiError::bad("模型标识无效"));
        }
        cfg.model = model;
    }
    cfg.revision += 1;
    cfg.enabled = input.enabled;
    cfg.status = if cfg.enabled { "unchecked" } else { "disabled" }.into();
    cfg.space_id = None;
    cfg.dimension = None;
    cfg.model_digest = None;
    cfg.error = None;
    save(&app.db, &cfg)?;
    Ok(Json(snapshot(&app.db)?))
}
pub(super) fn validate_endpoint(raw: &str) -> Result<String, ApiError> {
    let endpoint = raw.trim_end_matches('/');
    let authority = endpoint
        .strip_prefix("http://")
        .ok_or_else(|| ApiError::bad("模型地址仅允许本机 HTTP"))?;
    let port = authority
        .strip_prefix("127.0.0.1:")
        .or_else(|| authority.strip_prefix("[::1]:"));
    if !matches!(authority, "127.0.0.1" | "[::1]")
        && !port.is_some_and(|p| {
            !p.is_empty()
                && p.chars().all(|c| c.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|v| v > 0)
        })
    {
        return Err(ApiError::bad(
            "模型地址仅允许 http://127.0.0.1:端口 或 http://[::1]:端口",
        ));
    }
    Ok(endpoint.to_owned())
}
#[derive(Clone, Debug)]
pub(super) struct ModelError(pub &'static str);
impl ModelError {
    pub fn message(&self) -> &'static str {
        match self.0 {
            "model_missing" => "本机服务未注册指定模型",
            "model_changed" => "模型版本已变化，等待重新检查和建索引",
            "invalid_output" => "模型输出无效",
            "model_load_failed" => "本机模型加载或推理失败",
            _ => "无法连接本机模型服务",
        }
    }
}
async fn request(cfg: &Config, path: &str, body: Option<Value>) -> Result<Value, ModelError> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    validate_endpoint(&cfg.endpoint).map_err(|_| ModelError("engine_unavailable"))?;
    let mut command = tokio::process::Command::new("/usr/bin/curl");
    command
        .args([
            "--silent",
            "--fail",
            "--noproxy",
            "*",
            "--max-redirs",
            "0",
            "--connect-timeout",
            "2",
            "--max-time",
            "45",
            "--max-filesize",
            "8388608",
            "--header",
            "Content-Type: application/json",
            "--url",
            &format!("{}{path}", cfg.endpoint),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if body.is_some() {
        command.args(["--data-binary", "@-"]);
    }
    let mut child = command
        .spawn()
        .map_err(|_| ModelError("engine_unavailable"))?;
    let mut input = child.stdin.take().ok_or(ModelError("engine_unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or(ModelError("engine_unavailable"))?;
    let task = async {
        if let Some(body) = body {
            input
                .write_all(body.to_string().as_bytes())
                .await
                .map_err(|_| ModelError("engine_unavailable"))?;
        }
        drop(input);
        let mut bytes = Vec::new();
        stdout
            .take(8 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| ModelError("engine_unavailable"))?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err(ModelError("invalid_output"));
        }
        let status = child
            .wait()
            .await
            .map_err(|_| ModelError("engine_unavailable"))?;
        if !status.success() {
            return Err(ModelError(if status.code() == Some(22) {
                "model_load_failed"
            } else {
                "engine_unavailable"
            }));
        }
        serde_json::from_slice(&bytes).map_err(|_| ModelError("invalid_output"))
    };
    tokio::time::timeout(Duration::from_secs(47), task)
        .await
        .map_err(|_| ModelError("engine_unavailable"))?
}
async fn tags(cfg: &Config) -> Result<Vec<(String, String)>, ModelError> {
    validate_endpoint(&cfg.endpoint).map_err(|_| ModelError("engine_unavailable"))?;
    let data = request(cfg, "/api/tags", None).await?;
    let entries = data["models"]
        .as_array()
        .ok_or(ModelError("invalid_output"))?;
    entries
        .iter()
        .map(|m| {
            Ok((
                m["name"]
                    .as_str()
                    .ok_or(ModelError("invalid_output"))?
                    .to_owned(),
                m["digest"]
                    .as_str()
                    .ok_or(ModelError("invalid_output"))?
                    .to_owned(),
            ))
        })
        .collect()
}
pub(super) async fn check_identity(cfg: &Config) -> Result<(), ModelError> {
    let registered = tags(cfg).await?;
    let digest = registered
        .iter()
        .find(|(name, _)| name == &cfg.model)
        .map(|(_, digest)| digest)
        .ok_or(ModelError("model_missing"))?;
    if cfg
        .model_digest
        .as_ref()
        .is_some_and(|known| known != digest)
    {
        return Err(ModelError("model_changed"));
    }
    Ok(())
}
pub(super) async fn embed(
    state: &Shared,
    cfg: &Config,
    texts: &[String],
    query: bool,
    permit: Option<strategy::Permit>,
) -> Result<Vec<Vec<f32>>, ModelError> {
    let io = state.lock().unwrap().model_io.clone();
    let _guard = io.lock().await;
    if permit.is_some_and(|p| !strategy::current(&state.lock().unwrap(), p)) {
        return Err(ModelError("policy_paused"));
    }
    let settings =
        strategy::load(&state.lock().unwrap().db).map_err(|_| ModelError("engine_unavailable"))?;
    check_identity(cfg).await?;
    let inputs:Vec<_>=texts.iter().map(|t|if query{format!("Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery: {t}")}else{t.clone()}).collect();
    let call = request(
        cfg,
        "/api/embed",
        Some(
            json!({"model":cfg.model,"input":inputs,"truncate":false,"keep_alive":retention_value(&settings)}),
        ),
    );
    let result = tokio::select! {
        result = call => result,
        _ = async {
            loop {
                if permit.is_some_and(|p| !strategy::current(&state.lock().unwrap(),p)) { break; }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }, if permit.is_some() => Err(ModelError("policy_paused")),
    };
    let changed = strategy::load(&state.lock().unwrap().db)
        .map(|s| s.revision != settings.revision)
        .unwrap_or(true);
    if changed || result.is_err() {
        sync_retention_locked(state).await;
    } else {
        let mut app = state.lock().unwrap();
        if strategy::load(&app.db).is_ok_and(|s| s.revision == settings.revision) {
            app.retention = RetentionState {
                revision: settings.revision,
                config_revision: cfg.revision,
                status: "applied",
                error: None,
                applied_at: Some(strategy::timestamp()),
            };
        }
    }
    let data = result?;
    let rows = data["embeddings"]
        .as_array()
        .ok_or(ModelError("invalid_output"))?;
    if rows.len() != texts.len() {
        return Err(ModelError("invalid_output"));
    }
    let mut result = Vec::new();
    let mut dimension = cfg.dimension;
    for row in rows {
        let mut values: Vec<f32> =
            serde_json::from_value(row.clone()).map_err(|_| ModelError("invalid_output"))?;
        if values.is_empty()
            || values.len() > 16384
            || dimension.is_some_and(|n| n != values.len())
            || values.iter().any(|x| !x.is_finite())
        {
            return Err(ModelError("invalid_output"));
        }
        dimension = Some(values.len());
        let norm = values
            .iter()
            .map(|x| (*x as f64).powi(2))
            .sum::<f64>()
            .sqrt();
        if !norm.is_finite() || norm < 1e-12 {
            return Err(ModelError("invalid_output"));
        }
        for x in &mut values {
            *x = (*x as f64 / norm) as f32;
        }
        result.push(values);
    }
    Ok(result)
}
pub(super) async fn verify(
    state: &Shared,
    mut cfg: Config,
    permit: Option<strategy::Permit>,
) -> Result<Config, ModelError> {
    let models = tags(&cfg).await?;
    cfg.available_models = models.iter().map(|(name, _)| name.clone()).collect();
    cfg.model_digest = Some(
        models
            .into_iter()
            .find(|(name, _)| name == &cfg.model)
            .ok_or(ModelError("model_missing"))?
            .1,
    );
    cfg.dimension = None;
    let vectors = embed(state, &cfg, &["本地模型连接检查。".into()], false, permit).await?;
    let dimension = vectors[0].len();
    cfg.dimension = Some(dimension);
    cfg.space_id = Some(digest(
        format!(
            "ollama|{}|{}|{}|{}|{}",
            cfg.endpoint,
            cfg.model,
            cfg.model_digest.as_ref().unwrap(),
            dimension,
            CHUNK_VERSION
        )
        .as_bytes(),
    ));
    cfg.status = "ready".into();
    cfg.error = None;
    Ok(cfg)
}
pub(super) fn record_error(
    db: &Connection,
    revision: i64,
    error: &ModelError,
) -> Result<(), ApiError> {
    let mut cfg = load(db)?;
    if cfg.revision == revision && cfg.enabled {
        cfg.status = error.0.into();
        cfg.error = Some(error.message().into());
        save(db, &cfg)?;
    }
    Ok(())
}
pub(super) async fn check_embedding(
    State(state): State<Shared>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    agent::require_owner_origin(&headers)?;
    let cfg = { load(&state.lock().unwrap().db)? };
    if !cfg.enabled {
        return Ok(Json(snapshot(&state.lock().unwrap().db)?));
    }
    let revision = cfg.revision;
    if let Ok(registered) = tags(&cfg).await {
        let app = state.lock().unwrap();
        let mut latest = load(&app.db)?;
        if latest.revision == revision {
            latest.available_models = registered.into_iter().map(|(name, _)| name).collect();
            save(&app.db, &latest)?;
        }
    }
    let result = verify(&state, cfg, None).await;
    let app = state.lock().unwrap();
    let current = load(&app.db)?;
    if current.revision == revision && current.enabled {
        match result {
            Ok(checked) => save(&app.db, &checked)?,
            Err(error) => record_error(&app.db, revision, &error)?,
        }
    }
    Ok(Json(snapshot(&app.db)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Clone)]
    struct Engine {
        requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
        started: std::sync::Arc<tokio::sync::Notify>,
        release: std::sync::Arc<tokio::sync::Notify>,
        loaded: bool,
    }
    async fn engine_tags() -> Json<Value> {
        Json(json!({"models":[{"name":"test-model","digest":"test-digest"}]}))
    }
    async fn engine_ps(State(engine): State<Engine>) -> Json<Value> {
        Json(json!({"models":if engine.loaded {vec![json!({"name":"test-model"})]} else {vec![]}}))
    }
    async fn engine_embed(State(engine): State<Engine>, Json(body): Json<Value>) -> Json<Value> {
        engine.requests.lock().unwrap().push(body.clone());
        if body["input"].as_array().unwrap().is_empty() {
            return Json(json!({"embeddings":[]}));
        }
        engine.started.notify_one();
        engine.release.notified().await;
        Json(json!({"embeddings":[[1.0,0.0]]}))
    }
    async fn test_engine(loaded: bool) -> (Engine, String, tokio::task::JoinHandle<()>) {
        let engine = Engine {
            requests: Default::default(),
            started: Default::default(),
            release: Default::default(),
            loaded,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new()
            .route("/api/tags", axum::routing::get(engine_tags))
            .route("/api/ps", axum::routing::get(engine_ps))
            .route("/api/embed", axum::routing::post(engine_embed))
            .with_state(engine.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (engine, endpoint, task)
    }
    #[tokio::test]
    async fn finishing_old_request_reapplies_current_retention() {
        let (engine, endpoint, server) = test_engine(true).await;
        let dir = tempfile::tempdir().unwrap();
        let app = crate::open_app(dir.path()).unwrap();
        let mut cfg = Config::default();
        cfg.endpoint = endpoint;
        cfg.model = "test-model".into();
        save(&app.db, &cfg).unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        let worker_state = state.clone();
        let inference =
            tokio::spawn(
                async move { embed(&worker_state, &cfg, &["test".into()], true, None).await },
            );
        tokio::time::timeout(Duration::from_secs(3), engine.started.notified())
            .await
            .unwrap();
        {
            let app = state.lock().unwrap();
            app.db
                .execute(
                    "UPDATE strategy_settings SET revision=revision+1,model_idle_sleep=0",
                    [],
                )
                .unwrap();
        }
        engine.release.notify_one();
        assert!(inference.await.unwrap().is_ok());
        let requests = engine.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["keep_alive"], json!("5m"));
        assert_eq!(requests[1]["keep_alive"], json!(-1));
        assert_eq!(requests[1]["input"], json!([]));
        let app = state.lock().unwrap();
        assert_eq!(
            retention_view(&app, &strategy::load(&app.db).unwrap())["status"],
            "applied"
        );
        server.abort();
    }
    #[tokio::test]
    async fn retention_switch_does_not_load_idle_model() {
        let (engine, endpoint, server) = test_engine(false).await;
        let dir = tempfile::tempdir().unwrap();
        let app = crate::open_app(dir.path()).unwrap();
        let mut cfg = Config::default();
        cfg.endpoint = endpoint;
        cfg.model = "test-model".into();
        save(&app.db, &cfg).unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        sync_retention_locked(&state).await;
        assert!(engine.requests.lock().unwrap().is_empty());
        assert_eq!(state.lock().unwrap().retention.status, "not_loaded");
        server.abort();
    }
    #[tokio::test]
    async fn background_request_cancels_on_power_generation_change() {
        let (engine, endpoint, server) = test_engine(true).await;
        let dir = tempfile::tempdir().unwrap();
        let mut app = crate::open_app(dir.path()).unwrap();
        let mut cfg = Config::default();
        cfg.endpoint = endpoint;
        cfg.model = "test-model".into();
        save(&app.db, &cfg).unwrap();
        app.host.power = strategy::Power::Ac;
        app.db
            .execute("UPDATE strategy_settings SET battery_saver=1", [])
            .unwrap();
        let permit = strategy::decision(&app).permit.unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        let worker_state = state.clone();
        let inference = tokio::spawn(async move {
            embed(&worker_state, &cfg, &["test".into()], false, Some(permit)).await
        });
        tokio::time::timeout(Duration::from_secs(3), engine.started.notified())
            .await
            .unwrap();
        {
            let mut app = state.lock().unwrap();
            app.host.power = strategy::Power::Battery;
            app.host.power_generation += 1;
        }
        let error = tokio::time::timeout(Duration::from_secs(3), inference)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.0, "policy_paused");
        engine.release.notify_one();
        server.abort();
    }

    #[test]
    fn rejects_external_proxy_and_credentials() {
        for bad in [
            "http://localhost:11434",
            "https://127.0.0.1",
            "http://example.com",
            "http://127.0.0.1@evil.invalid",
            "http://127.0.0.1/api",
            "http://127.0.0.1?token=secret",
        ] {
            assert!(validate_endpoint(bad).is_err(), "{bad}");
        }
        assert_eq!(
            validate_endpoint("http://127.0.0.1:11439/").unwrap(),
            "http://127.0.0.1:11439"
        );
    }
}

pub(super) async fn check_asr(State(state): State<Shared>, headers: HeaderMap) -> ApiResult<Value> {
    agent::require_owner_origin(&headers)?;
    let checked = tokio::task::spawn_blocking(|| crate::media::check(&|| false))
        .await
        .map_err(|_| ApiError::internal("本地语音模型检查任务失败"))?;
    let mut value = snapshot(&state.lock().unwrap().db)?;
    if let Err(code) = checked {
        value["asr"]["error"] = json!(code);
    }
    Ok(Json(value))
}
