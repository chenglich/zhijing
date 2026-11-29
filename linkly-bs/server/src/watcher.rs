use crate::{agent, privacy, ApiError, ApiResult, Shared};
use axum::{extract::State, http::HeaderMap, Json};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
const APPS: [(&str, &str); 3] = [
    ("codex", "Codex / ChatGPT"),
    ("claude_code", "Claude Code"),
    ("claude_desktop", "Claude Desktop"),
];
const READ_BUDGET: usize = 1024 * 1024;
const LINE_LIMIT: usize = 256 * 1024;
const ANCHOR_BYTES: u64 = 128;
#[derive(Serialize)]
pub(super) struct WatchApp {
    id: String,
    name: String,
    available: bool,
    enabled: bool,
    locations: Vec<String>,
}
#[derive(Serialize)]
pub(super) struct WatchSettings {
    apps: Vec<WatchApp>,
    sound: bool,
    system_notifications: bool,
    paused_until: Option<String>,
    paused: bool,
    limits: String,
}
#[derive(Serialize)]
pub(super) struct WatchEvent {
    id: i64,
    at: String,
    app: String,
    hidden_count: i64,
    types: BTreeMap<String, usize>,
    notification_state: String,
    sound_state: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AppChoice {
    id: String,
    enabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Configure {
    apps: Vec<AppChoice>,
    sound: bool,
    system_notifications: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    action: String,
}
#[derive(Clone)]
struct Config {
    enabled: BTreeMap<String, i64>,
    sound: bool,
    notifications: bool,
    paused_until: i64,
    revision: i64,
}
#[derive(Clone)]
struct Cursor {
    identity: String,
    offset: u64,
    skipping: bool,
    anchor: Option<String>,
}
struct Batch {
    key: String,
    cursor: Cursor,
    events: Vec<BTreeMap<String, usize>>,
}
pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS watch_settings(id INTEGER PRIMARY KEY CHECK(id=1),sound INTEGER NOT NULL,notifications INTEGER NOT NULL,paused_until INTEGER NOT NULL,revision INTEGER NOT NULL);INSERT OR IGNORE INTO watch_settings VALUES(1,0,0,0,0);
 CREATE TABLE IF NOT EXISTS watch_apps(app TEXT PRIMARY KEY,enabled INTEGER NOT NULL DEFAULT 0,enabled_at INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE IF NOT EXISTS watch_cursors(key TEXT PRIMARY KEY,identity TEXT NOT NULL,offset INTEGER NOT NULL,skipping INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS watch_events(id INTEGER PRIMARY KEY,at TEXT NOT NULL,app TEXT NOT NULL,hidden_count INTEGER NOT NULL,types TEXT NOT NULL,notification_state TEXT NOT NULL,sound_state TEXT NOT NULL);")?;
    let has_anchor = db
        .prepare("PRAGMA table_info(watch_cursors)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .iter()
        .any(|name| name == "anchor");
    if !has_anchor {
        db.execute("ALTER TABLE watch_cursors ADD COLUMN anchor TEXT", [])?;
    }
    for (id, _) in APPS {
        db.execute("INSERT OR IGNORE INTO watch_apps(app)VALUES(?)", [id])?;
    }
    Ok(())
}
fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}
#[cfg(test)]
pub(super) fn is_paused(db: &Connection) -> bool {
    db.query_row(
        "SELECT paused_until>? FROM watch_settings WHERE id=1",
        [now()],
        |r| r.get(0),
    )
    .unwrap_or(false)
}
fn load(db: &Connection) -> Result<Config, ApiError> {
    let mut c = db
        .query_row(
            "SELECT sound,notifications,paused_until,revision FROM watch_settings WHERE id=1",
            [],
            |r| {
                Ok(Config {
                    enabled: BTreeMap::new(),
                    sound: r.get(0)?,
                    notifications: r.get(1)?,
                    paused_until: r.get(2)?,
                    revision: r.get(3)?,
                })
            },
        )
        .map_err(ApiError::internal)?;
    let mut stmt = db
        .prepare("SELECT app,enabled_at FROM watch_apps WHERE enabled=1")
        .map_err(ApiError::internal)?;
    c.enabled = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(ApiError::internal)?
        .collect::<Result<_, _>>()
        .map_err(ApiError::internal)?;
    Ok(c)
}
fn locations(id: &str) -> Vec<PathBuf> {
    if let Some(root) = std::env::var_os("LINKLY_WATCH_FIXTURE_DIR") {
        return vec![PathBuf::from(root).join(id)];
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return vec![];
    };
    match id {
        "codex" => vec![home.join(".codex/sessions")],
        "claude_code" => vec![home.join(".claude/projects")],
        "claude_desktop" => vec![
            home.join("Library/Application Support/Claude/local-agent-mode-sessions"),
            home.join("Library/Application Support/Claude/claude-code-sessions"),
        ],
        _ => vec![],
    }
}
fn discover(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut todo: Vec<(PathBuf, u8)> = roots.iter().cloned().map(|p| (p, 0)).collect();
    let mut entries = 0;
    while let Some((path, depth)) = todo.pop() {
        if entries >= 4096 {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        entries += 1;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                files.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path));
            }
            continue;
        }
        if depth >= 10 {
            continue;
        }
        if let Ok(iter) = fs::read_dir(path) {
            let mut children = iter
                .take(4096 - entries)
                .flatten()
                .map(|child| child.path())
                .collect::<Vec<_>>();
            children.sort();
            for child in children {
                todo.push((child, depth + 1));
            }
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    files.into_iter().take(256).map(|(_, path)| path).collect()
}
fn settings_value(config: Config) -> WatchSettings {
    let apps = APPS
        .iter()
        .map(|(id, name)| {
            let roots = locations(id);
            let available = !discover(&roots).is_empty();
            WatchApp {
                id: (*id).into(),
                name: (*name).into(),
                available,
                enabled: config.enabled.contains_key(*id),
                locations: roots
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect(),
            }
        })
        .collect();
    WatchSettings {
        apps,
        sound: config.sound,
        system_notifications: config.notifications,
        paused_until: if config.paused_until > now() {
            OffsetDateTime::from_unix_timestamp(config.paused_until)
                .ok()
                .and_then(|d| d.format(&Rfc3339).ok())
        } else {
            None
        },
        paused: config.paused_until > now(),
        limits: "仅检查 JSONL 工具输出；每应用最多发现 256 个近期文件，每轮轮询 64 个，每文件最多读取 1 MiB，超过 256 KiB 的单行跳过。暂停仅影响主动提醒。".into(),
    }
}
pub(super) async fn settings(State(state): State<Shared>) -> ApiResult<WatchSettings> {
    let config = load(&state.lock().unwrap().db)?;
    Ok(Json(settings_value(config)))
}
pub(super) async fn configure(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(value): Json<Configure>,
) -> ApiResult<WatchSettings> {
    agent::require_owner_origin(&headers)?;
    let ids: std::collections::BTreeSet<_> = value.apps.iter().map(|a| a.id.as_str()).collect();
    if ids.len() != value.apps.len()
        || value.apps.len() != 3
        || ids.iter().any(|id| !APPS.iter().any(|(i, _)| i == id))
    {
        return Err(ApiError::bad("须提供三个受支持应用的设置"));
    }
    let old = load(&state.lock().unwrap().db)?;
    let mut prime = vec![];
    for app in &value.apps {
        if app.enabled && !old.enabled.contains_key(&app.id) {
            let files = discover(&locations(&app.id));
            if files.is_empty() {
                return Err(ApiError::bad("未找到该应用的 JSONL 会话记录"));
            }
            for path in files {
                if let Ok(mut file) = fs::File::open(&path) {
                    let Ok(meta) = file.metadata() else { continue };
                    let Ok(anchor) = content_anchor(&mut file, meta.len()) else {
                        continue;
                    };
                    prime.push((
                        identity_key(&app.id, &identity(&meta)),
                        Cursor {
                            identity: identity(&meta),
                            offset: meta.len(),
                            skipping: false,
                            anchor: Some(anchor),
                        },
                    ));
                }
            }
        }
    }
    let config = {
        let app = state.lock().unwrap();
        let tx = app.db.unchecked_transaction().map_err(ApiError::internal)?;
        for (choice, cursor) in prime {
            save_cursor(&tx, &choice, &cursor)?;
        }
        for choice in &value.apps {
            tx.execute("UPDATE watch_apps SET enabled=?,enabled_at=CASE WHEN enabled=0 AND ?=1 THEN ? ELSE enabled_at END WHERE app=?",params![choice.enabled,choice.enabled,now(),choice.id]).map_err(ApiError::internal)?;
        }
        tx.execute(
            "UPDATE watch_settings SET sound=?,notifications=?,revision=revision+1 WHERE id=1",
            params![value.sound, value.system_notifications],
        )
        .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)?;
        load(&app.db)?
    };
    Ok(Json(settings_value(config)))
}
pub(super) async fn action(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Action>,
) -> ApiResult<WatchSettings> {
    agent::require_owner_origin(&headers)?;
    let until = match input.action.as_str() {
        "pause" => now() + 600,
        "resume" => 0,
        _ => return Err(ApiError::bad("未知监控操作")),
    };
    let config = {
        let app = state.lock().unwrap();
        app.db
            .execute(
                "UPDATE watch_settings SET paused_until=?,revision=revision+1 WHERE id=1",
                [until],
            )
            .map_err(ApiError::internal)?;
        load(&app.db)?
    };
    Ok(Json(settings_value(config)))
}
pub(super) fn event_rows(db: &Connection, limit: i64) -> Result<Vec<WatchEvent>, ApiError> {
    event_rows_since(db, limit, 40)
}
pub(super) fn event_rows_since(
    db: &Connection,
    limit: i64,
    days: u32,
) -> Result<Vec<WatchEvent>, ApiError> {
    let mut stmt=db.prepare("SELECT id,at,app,hidden_count,types,notification_state,sound_state FROM watch_events WHERE julianday(at)>=julianday('now',?) ORDER BY id DESC LIMIT ?").map_err(ApiError::internal)?;
    let rows = stmt
        .query_map(params![format!("-{days} days"), limit], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, String>(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .map_err(ApiError::internal)?;
    rows.map(|row| {
        let (id, at, app, hidden_count, types, notification_state, sound_state) =
            row.map_err(ApiError::internal)?;
        Ok(WatchEvent {
            id,
            at,
            app,
            hidden_count,
            types: serde_json::from_str(&types).map_err(ApiError::internal)?,
            notification_state,
            sound_state,
        })
    })
    .collect()
}
pub(super) async fn events(State(state): State<Shared>) -> ApiResult<Vec<WatchEvent>> {
    Ok(Json(event_rows(&state.lock().unwrap().db, 500)?))
}
fn key(app: &str, path: &Path) -> String {
    crate::digest(format!("{app}:{}", path.display()).as_bytes())
}
fn identity_key(app: &str, id: &str) -> String {
    crate::digest(format!("{app}:identity:{id}").as_bytes())
}
fn identity(meta: &fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{:?}", meta.dev(), meta.ino(), meta.created().ok())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", meta.created().ok())
    }
}
fn save_cursor(db: &Connection, key: &str, c: &Cursor) -> Result<(), ApiError> {
    db.execute("INSERT INTO watch_cursors(key,identity,offset,skipping,anchor)VALUES(?,?,?,?,?) ON CONFLICT(key)DO UPDATE SET identity=excluded.identity,offset=excluded.offset,skipping=excluded.skipping,anchor=excluded.anchor",params![key,c.identity,c.offset,c.skipping,c.anchor]).map_err(ApiError::internal)?;
    Ok(())
}
fn content_anchor(file: &mut fs::File, offset: u64) -> std::io::Result<String> {
    let start = offset.saturating_sub(ANCHOR_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; (offset - start) as usize];
    file.read_exact(&mut bytes)?;
    Ok(crate::digest(&bytes))
}
fn output_text(value: &Value) -> String {
    let payload = value.get("payload").unwrap_or(value);
    if payload.get("type").and_then(Value::as_str) == Some("function_call_output") {
        return payload
            .get("output")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(LINE_LIMIT)
            .collect();
    }
    let content = value
        .pointer("/message/content")
        .or_else(|| value.get("content"));
    let mut text = String::new();
    if let Some(items) = content.and_then(Value::as_array) {
        for item in items {
            if item.get("type").and_then(Value::as_str) == Some("tool_result") {
                if let Some(s) = item.get("content").and_then(Value::as_str) {
                    text.push_str(s);
                } else if let Some(parts) = item.get("content").and_then(Value::as_array) {
                    for p in parts {
                        if let Some(s) = p.get("text").and_then(Value::as_str) {
                            text.push_str(s);
                            text.push('\n');
                        }
                    }
                }
            }
        }
    }
    text
}
fn read_batch(
    app: &str,
    path: &Path,
    old: Option<Cursor>,
    enabled_at: i64,
) -> std::io::Result<Batch> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut file = fs::File::open(path)?;
    let actual = file.metadata()?;
    if identity(&metadata) != identity(&actual) {
        return Err(std::io::Error::other("file changed"));
    }
    let id = identity(&actual);
    let modified = actual
        .modified()
        .unwrap_or(SystemTime::UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let mut cursor = old
        .filter(|c| {
            (c.identity == id || id.starts_with(&format!("{}:", c.identity)))
                && c.offset <= actual.len()
        })
        .map(|mut c| {
            c.identity = id.clone();
            c
        })
        .unwrap_or(Cursor {
            identity: id,
            offset: if modified < enabled_at {
                actual.len()
            } else {
                0
            },
            skipping: false,
            anchor: None,
        });
    if let Some(anchor) = &cursor.anchor {
        if *anchor != content_anchor(&mut file, cursor.offset)? {
            cursor.offset = 0;
            cursor.skipping = false;
        }
    }
    file.seek(SeekFrom::Start(cursor.offset))?;
    let mut bytes = Vec::with_capacity(READ_BUDGET);
    (&mut file)
        .take(READ_BUDGET as u64)
        .read_to_end(&mut bytes)?;
    let mut events = vec![];
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let line = &bytes[start..index];
        if !cursor.skipping && line.len() <= LINE_LIMIT {
            if let Ok(value) = serde_json::from_slice::<Value>(line) {
                let text = output_text(&value);
                let (_, count, types) = privacy::inspect(&text);
                if count > 0 {
                    events.push(types);
                }
            }
        }
        cursor.skipping = false;
        start = index + 1;
    }
    if bytes.len() - start > LINE_LIMIT || cursor.skipping {
        cursor.offset += bytes.len() as u64;
        cursor.skipping = true;
    } else {
        cursor.offset += start as u64;
    }
    cursor.anchor = Some(content_anchor(&mut file, cursor.offset)?);
    Ok(Batch {
        key: identity_key(app, &cursor.identity),
        cursor,
        events,
    })
}
fn cycle(state: &Shared, round: usize) -> Result<(), ApiError> {
    let config = load(&state.lock().unwrap().db)?;
    if config.paused_until > now() || config.enabled.is_empty() {
        return Ok(());
    }
    let mut notification_sent = false;
    let mut sound_sent = false;
    for (app, enabled_at) in &config.enabled {
        let mut files = discover(&locations(app));
        if !files.is_empty() {
            let shift = (round * 64) % files.len();
            files.rotate_left(shift);
        }
        for path in files.into_iter().take(64) {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let k = identity_key(app, &identity(&meta));
            let legacy = key(app, &path);
            let old = {
                state
                    .lock()
                    .unwrap()
                    .db
                    .query_row(
                        "SELECT identity,offset,skipping,anchor FROM watch_cursors WHERE key=?1 OR key=?2 ORDER BY CASE WHEN key=?1 THEN 0 ELSE 1 END LIMIT 1",
                        params![k, legacy],
                        |r| {
                            Ok(Cursor {
                                identity: r.get(0)?,
                                offset: r.get(1)?,
                                skipping: r.get(2)?,
                                anchor: r.get(3)?,
                            })
                        },
                    )
                    .optional()
                    .map_err(ApiError::internal)?
            };
            let Ok(batch) = read_batch(app, &path, old, *enabled_at) else {
                continue;
            };
            let mut notifications = vec![];
            {
                let app_state = state.lock().unwrap();
                let current = load(&app_state.db)?;
                if current.revision != config.revision || current.paused_until > now() {
                    return Ok(());
                }
                let tx = app_state
                    .db
                    .unchecked_transaction()
                    .map_err(ApiError::internal)?;
                for types in batch.events {
                    let high = types.keys().any(|t| {
                        matches!(
                            t.as_str(),
                            "token" | "password" | "recovery" | "bank_card" | "id_number"
                        )
                    });
                    let notification = if config.notifications && high {
                        "pending"
                    } else {
                        "disabled"
                    };
                    let sound = if config.sound { "pending" } else { "disabled" };
                    tx.execute("INSERT INTO watch_events(at,app,hidden_count,types,notification_state,sound_state)VALUES(?,?,?,?,?,?)",params![OffsetDateTime::now_utc().format(&Rfc3339).unwrap(),app,types.values().sum::<usize>(),serde_json::to_string(&types).unwrap(),notification,sound]).map_err(ApiError::internal)?;
                    notifications.push((
                        tx.last_insert_rowid(),
                        notification == "pending",
                        sound == "pending",
                    ));
                }
                save_cursor(&tx, &batch.key, &batch.cursor)?;
                tx.execute(
                    "DELETE FROM watch_events WHERE julianday(at)<julianday('now','-40 days')",
                    [],
                )
                .map_err(ApiError::internal)?;
                tx.commit().map_err(ApiError::internal)?;
            }
            for (id, notify, sound) in notifications {
                let ns = if !notify {
                    "disabled"
                } else if notification_sent {
                    "coalesced"
                } else {
                    notification_sent = true;
                    deliver(false)
                };
                let ss = if !sound {
                    "disabled"
                } else if sound_sent {
                    "coalesced"
                } else {
                    sound_sent = true;
                    deliver(true)
                };
                state
                    .lock()
                    .unwrap()
                    .db
                    .execute(
                        "UPDATE watch_events SET notification_state=?,sound_state=? WHERE id=?",
                        params![ns, ss, id],
                    )
                    .map_err(ApiError::internal)?;
            }
        }
    }
    Ok(())
}
fn deliver(sound: bool) -> &'static str {
    if cfg!(test) || std::env::var_os("LINKLY_WATCH_FIXTURE_DIR").is_some() {
        return "suppressed_test";
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = if sound {
            let mut c = std::process::Command::new("/usr/bin/afplay");
            c.arg("/System/Library/Sounds/Glass.aiff");
            c
        } else {
            let mut c = std::process::Command::new("/usr/bin/osascript");
            c.args(["-e","display notification \"受监控应用的工具输出包含敏感信息，请查看 Linkly 隐私事件。\" with title \"Linkly 隐私提醒\""]);
            c
        };
        command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let Ok(mut child) = command.spawn() else {
            return "failed";
        };
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        "delivered"
                    } else {
                        "failed"
                    }
                }
                Err(_) => return "failed",
                _ => {}
            }
            if start.elapsed() > Duration::from_secs(3) {
                let _ = child.kill();
                let _ = child.wait();
                return "timed_out";
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = sound;
        "unsupported"
    }
}
pub(super) fn start(state: Shared) {
    std::thread::spawn(move || {
        if let Ok(app) = state.lock() {
            let _=app.db.execute("UPDATE watch_events SET notification_state='interrupted' WHERE notification_state='pending'",[]);
            let _ = app.db.execute(
                "UPDATE watch_events SET sound_state='interrupted' WHERE sound_state='pending'",
                [],
            );
        }
        let mut round = 0usize;
        loop {
            if round % 20 == 0 && crate::telemetry::maintain(&state).is_err() {
                eprintln!("本机留存维护未完成");
            }
            if cycle(&state, round).is_err() {
                eprintln!("会话监控周期未完成");
            }
            round = round.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn rewritten_longer_log_is_read_from_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let old =
            serde_json::json!({"payload":{"type":"function_call_output","output":"ordinary"}})
                .to_string();
        fs::write(&path, format!("{old}\n")).unwrap();
        let first = read_batch("codex", &path, None, 0).unwrap();
        assert!(first.events.is_empty());
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE watch_cursors(key TEXT PRIMARY KEY,identity TEXT NOT NULL,offset INTEGER NOT NULL,skipping INTEGER NOT NULL);").unwrap();
        register(&db).unwrap();
        register(&db).unwrap();
        save_cursor(&db, &first.key, &first.cursor).unwrap();
        let rewritten = serde_json::json!({"payload":{"type":"function_call_output","output":format!("password=synthetic-secret {}", "x".repeat(200))}}).to_string();
        fs::write(&path, format!("{rewritten}\n")).unwrap();
        let saved = db
            .query_row(
                "SELECT identity,offset,skipping,anchor FROM watch_cursors WHERE key=?",
                [&first.key],
                |r| {
                    Ok(Cursor {
                        identity: r.get(0)?,
                        offset: r.get(1)?,
                        skipping: r.get(2)?,
                        anchor: r.get(3)?,
                    })
                },
            )
            .unwrap();
        let next = read_batch("codex", &path, Some(saved), 0).unwrap();
        assert_eq!(next.events.len(), 1);
        let again = read_batch("codex", &path, Some(next.cursor), 0).unwrap();
        assert!(again.events.is_empty());
    }
    #[test]
    fn parses_only_tool_outputs_incrementally() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut file = fs::File::create(&path).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({"type":"user","message":{"content":"password=private-user-message"}})
        )
        .unwrap();
        writeln!(file,"{}",serde_json::json!({"type":"response_item","payload":{"type":"function_call_output","output":"password=synthetic-secret"}})).unwrap();
        let first = read_batch("codex", &path, None, 0).unwrap();
        assert_eq!(first.events.len(), 1);
        assert_eq!(first.events[0]["password"], 1);
        let second = read_batch("codex", &path, Some(first.cursor), 0).unwrap();
        assert!(second.events.is_empty());
        writeln!(file,"{}",serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","content":[{"type":"text","text":"token=synthetic-token"}]}]}})).unwrap();
        let third = read_batch("claude_code", &path, Some(second.cursor), 0).unwrap();
        assert_eq!(third.events.len(), 1);
    }
    #[test]
    fn renamed_log_resumes_from_persisted_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let renamed = dir.path().join("old.jsonl");
        let line = serde_json::json!({"payload":{"type":"function_call_output","output":"password=fixture"}}).to_string();
        fs::write(&path, format!("{line}\n")).unwrap();
        let db = Connection::open_in_memory().unwrap();
        register(&db).unwrap();
        let first = read_batch("codex", &path, None, 0).unwrap();
        assert_eq!(first.events.len(), 1);
        save_cursor(&db, &first.key, &first.cursor).unwrap();
        fs::rename(&path, &renamed).unwrap();
        writeln!(
            fs::OpenOptions::new().append(true).open(&renamed).unwrap(),
            "{line}"
        )
        .unwrap();
        let key = identity_key("codex", &identity(&fs::metadata(&renamed).unwrap()));
        let old = db
            .query_row(
                "SELECT identity,offset,skipping,anchor FROM watch_cursors WHERE key=?",
                [&key],
                |r| {
                    Ok(Cursor {
                        identity: r.get(0)?,
                        offset: r.get(1)?,
                        skipping: r.get(2)?,
                        anchor: r.get(3)?,
                    })
                },
            )
            .unwrap();
        let next = read_batch("codex", &renamed, Some(old), 0).unwrap();
        assert_eq!(next.events.len(), 1);
    }
    #[test]
    fn pause_persists_and_expires() {
        let db = Connection::open_in_memory().unwrap();
        register(&db).unwrap();
        assert!(load(&db).unwrap().enabled.is_empty());
        db.execute("UPDATE watch_settings SET paused_until=?", [now() + 600])
            .unwrap();
        assert!(is_paused(&db));
        register(&db).unwrap();
        assert!(is_paused(&db));
        db.execute("UPDATE watch_settings SET paused_until=?", [now() - 1])
            .unwrap();
        assert!(!is_paused(&db));
    }
    #[test]
    fn partial_and_oversized_lines_do_not_duplicate_or_stall() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.jsonl");
        fs::write(&path, vec![b'x'; READ_BUDGET + 10]).unwrap();
        let a = read_batch("codex", &path, None, 0).unwrap();
        assert!(a.cursor.skipping);
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f).unwrap();
        writeln!(f,"{}",serde_json::json!({"payload":{"type":"function_call_output","output":"password=fixture"}})).unwrap();
        let b = read_batch("codex", &path, Some(a.cursor), 0).unwrap();
        assert_eq!(b.events.len(), 1);
    }
}
