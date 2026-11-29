use super::{agent, models, ApiError, ApiResult, App, Shared};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Performance {
    Auto,
    Balanced,
    High,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub revision: i64,
    pub performance: Performance,
    pub battery_saver: bool,
    pub model_idle_sleep: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Power {
    Ac,
    Battery,
    Unknown,
}
#[derive(Clone, Debug)]
pub(super) struct HostSample {
    pub power: Power,
    pub idle_seconds: Option<f64>,
    pub source: &'static str,
    pub observed_at: String,
    pub sampled: Instant,
    pub power_generation: u64,
    pub error: Option<String>,
}
impl Default for HostSample {
    fn default() -> Self {
        Self {
            power: Power::Unknown,
            idle_seconds: None,
            source: "native",
            observed_at: timestamp(),
            sampled: Instant::now(),
            power_generation: 0,
            error: Some("尚未取得系统状态".into()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Permit {
    revision: i64,
    power_generation: u64,
}
#[derive(Serialize)]
pub(super) struct Decision {
    pub power: Power,
    pub idle_seconds: Option<f64>,
    pub source: &'static str,
    pub effective_mode: &'static str,
    pub enhancements_paused: bool,
    pub pause_reason: Option<&'static str>,
    pub extraction_delay_ms: u64,
    pub semantic_delay_ms: u64,
    pub observed_at: String,
    pub error: Option<String>,
    pub power_generation: u64,
    #[serde(skip)]
    pub permit: Option<Permit>,
}
pub(super) fn timestamp() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}
pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS strategy_settings(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL,performance TEXT NOT NULL,battery_saver INTEGER NOT NULL,model_idle_sleep INTEGER NOT NULL); INSERT OR IGNORE INTO strategy_settings VALUES(1,0,'auto',0,1);")
}
pub(super) fn load(db: &Connection) -> rusqlite::Result<Settings> {
    db.query_row("SELECT revision,performance,battery_saver,model_idle_sleep FROM strategy_settings WHERE id=1", [], |r| {
        let raw: String = r.get(1)?;
        let performance = match raw.as_str() { "auto" => Performance::Auto, "balanced" => Performance::Balanced, "high" => Performance::High, _ => return Err(rusqlite::Error::InvalidQuery) };
        Ok(Settings { revision:r.get(0)?, performance, battery_saver:r.get(2)?, model_idle_sleep:r.get(3)? })
    })
}
pub(super) fn evaluate(
    settings: &Settings,
    host: &HostSample,
    paused: bool,
    now: Instant,
) -> Decision {
    let stale = now.saturating_duration_since(host.sampled) > Duration::from_secs(15);
    let power = if stale { Power::Unknown } else { host.power };
    let idle = if stale { None } else { host.idle_seconds };
    let high = settings.performance == Performance::High
        || (settings.performance == Performance::Auto && idle.is_some_and(|v| v > 120.0));
    let reason = if paused {
        Some("manual")
    } else if settings.battery_saver {
        match power {
            Power::Battery => Some("battery"),
            Power::Unknown => Some("power_unknown"),
            Power::Ac => None,
        }
    } else {
        None
    };
    Decision {
        power,
        idle_seconds: idle,
        source: host.source,
        effective_mode: if high { "high" } else { "balanced" },
        enhancements_paused: reason.is_some(),
        pause_reason: reason,
        extraction_delay_ms: if high { 50 } else { 250 },
        semantic_delay_ms: if high { 50 } else { 500 },
        observed_at: host.observed_at.clone(),
        error: if stale {
            Some("系统状态采样已过期".into())
        } else {
            host.error.clone()
        },
        power_generation: host.power_generation,
        permit: reason.is_none().then_some(Permit {
            revision: settings.revision,
            power_generation: host.power_generation,
        }),
    }
}
pub(super) fn decision(app: &App) -> Decision {
    let settings = load(&app.db).expect("registered strategy settings");
    evaluate(&settings, &app.host, app.paused, Instant::now())
}
pub(super) fn current(app: &App, permit: Permit) -> bool {
    decision(app).permit == Some(permit)
}
fn view(app: &App) -> Result<Value, ApiError> {
    let settings = load(&app.db).map_err(ApiError::internal)?;
    Ok(
        json!({"runtime":decision(app),"retention":models::retention_view(app, &settings),"settings":settings}),
    )
}
pub(super) async fn get(State(state): State<Shared>) -> ApiResult<Value> {
    Ok(Json(view(&state.lock().unwrap())?))
}
fn replace(db: &Connection, input: Settings) -> Result<Settings, ApiError> {
    let old = load(db).map_err(ApiError::internal)?;
    if old.revision != input.revision {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "SETTINGS_VERSION_CONFLICT".into(),
            "设置已变更，请重新载入".into(),
        ));
    }
    if old == input {
        return Ok(old);
    }
    let mode = match input.performance {
        Performance::Auto => "auto",
        Performance::Balanced => "balanced",
        Performance::High => "high",
    };
    let changed = db.execute("UPDATE strategy_settings SET revision=revision+1,performance=?,battery_saver=?,model_idle_sleep=? WHERE id=1 AND revision=?",params![mode,input.battery_saver,input.model_idle_sleep,input.revision]).map_err(ApiError::internal)?;
    if changed != 1 {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "SETTINGS_VERSION_CONFLICT".into(),
            "设置已变更，请重新载入".into(),
        ));
    }
    load(db).map_err(ApiError::internal)
}
pub(super) async fn put(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Settings>,
) -> ApiResult<Value> {
    agent::require_owner_origin(&headers)?;
    let mut app = state.lock().unwrap();
    let previous = load(&app.db).map_err(ApiError::internal)?;
    let settings = replace(&app.db, input)?;
    if settings.model_idle_sleep != previous.model_idle_sleep {
        app.retention.status = "pending";
    }
    Ok(Json(view(&app)?))
}
fn parse_power(raw: &str) -> Power {
    if raw.contains("Now drawing from 'AC Power'") {
        Power::Ac
    } else if raw.contains("Now drawing from 'Battery Power'") {
        Power::Battery
    } else {
        Power::Unknown
    }
}
fn parse_idle(raw: &str) -> Option<f64> {
    raw.lines().find_map(|line| {
        let (_, value) = line.split_once("\"HIDIdleTime\" =")?;
        value
            .trim()
            .parse::<u64>()
            .ok()
            .map(|ns| ns as f64 / 1_000_000_000.0)
    })
}
fn probe_command(path: &str, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let output = child.stdout.take().unwrap();
    let reader = thread::spawn(move || {
        let mut bytes = vec![];
        output.take(65537).read_to_end(&mut bytes).map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| "读取系统状态失败")?
        .map_err(|e| e.to_string())?;
    if !status.is_some_and(|s| s.success()) || bytes.len() > 65536 {
        return Err("系统状态命令超时、失败或输出超限".into());
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    power: Power,
    idle_seconds: Option<f64>,
}
fn sample(fixture: Option<&std::path::Path>) -> HostSample {
    let mut host = HostSample::default();
    if let Some(path) = fixture {
        host.source = "fixture";
        let result = std::fs::File::open(path)
            .and_then(|f| {
                let mut bytes = vec![];
                f.take(65537).read_to_end(&mut bytes)?;
                Ok(bytes)
            })
            .map_err(|e| e.to_string())
            .and_then(|bytes| serde_json::from_slice::<Fixture>(&bytes).map_err(|e| e.to_string()));
        match result {
            Ok(value) if value.idle_seconds.is_none_or(|s| s.is_finite() && s >= 0.0) => {
                host.power = value.power;
                host.idle_seconds = value.idle_seconds;
                host.error = None;
            }
            _ => host.error = Some("测试系统状态文件无效".into()),
        }
    } else {
        let power = probe_command("/usr/bin/pmset", &["-g", "batt"]);
        let idle = probe_command("/usr/sbin/ioreg", &["-r", "-c", "IOHIDSystem", "-d1"]);
        host.power = power.as_deref().map(parse_power).unwrap_or(Power::Unknown);
        host.idle_seconds = idle.as_deref().ok().and_then(parse_idle);
        host.error = (host.power == Power::Unknown || host.idle_seconds.is_none())
            .then(|| "无法完整读取系统电源或空闲状态".into());
    }
    host.sampled = Instant::now();
    host.observed_at = timestamp();
    host
}
pub(super) fn start(state: Shared) {
    thread::spawn(move || {
        let fixture = std::env::var_os("LINKLY_SYSTEM_STATE_FIXTURE").map(std::path::PathBuf::from);
        loop {
            let mut host = sample(fixture.as_deref());
            {
                let mut app = state.lock().unwrap();
                host.power_generation =
                    app.host.power_generation + u64::from(host.power != app.host.power);
                app.host = host;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_boundary_and_unknown_are_conservative() {
        let settings = Settings {
            revision: 1,
            performance: Performance::Auto,
            battery_saver: true,
            model_idle_sleep: true,
        };
        let mut host = HostSample::default();
        host.power = Power::Ac;
        host.idle_seconds = Some(120.0);
        assert_eq!(
            evaluate(&settings, &host, false, Instant::now()).effective_mode,
            "balanced"
        );
        host.idle_seconds = Some(120.001);
        assert_eq!(
            evaluate(&settings, &host, false, Instant::now()).semantic_delay_ms,
            50
        );
        host.power = Power::Battery;
        assert_eq!(
            evaluate(&settings, &host, false, Instant::now()).pause_reason,
            Some("battery")
        );
        host.power = Power::Unknown;
        assert_eq!(
            evaluate(&settings, &host, false, Instant::now()).pause_reason,
            Some("power_unknown")
        );
        host.power = Power::Ac;
        host.sampled = Instant::now() - Duration::from_secs(16);
        let stale = evaluate(&settings, &host, false, Instant::now());
        assert_eq!(stale.power, Power::Unknown);
        assert_eq!(stale.effective_mode, "balanced");
        assert!(stale.permit.is_none());
    }
    #[test]
    fn native_parsers_do_not_infer_power_from_charge_level() {
        assert_eq!(
            parse_power("Now drawing from 'AC Power'\n 18%; discharging"),
            Power::Ac
        );
        assert_eq!(
            parse_power("Now drawing from 'Battery Power'\n100%"),
            Power::Battery
        );
        assert_eq!(parse_power("100% charged"), Power::Unknown);
        assert_eq!(
            parse_idle("  | \"HIDIdleTime\" = 120001000000"),
            Some(120.001)
        );
    }
    #[test]
    fn cas_does_not_overwrite_newer_settings() {
        let db = Connection::open_in_memory().unwrap();
        register(&db).unwrap();
        let mut old = load(&db).unwrap();
        let mut next = old.clone();
        next.battery_saver = true;
        assert_eq!(replace(&db, next).unwrap().revision, 1);
        old.performance = Performance::High;
        assert!(replace(&db, old).is_err());
        assert!(load(&db).unwrap().battery_saver);
        assert!(serde_json::from_value::<Settings>(json!({"revision":1,"performance":"auto","battery_saver":true,"model_idle_sleep":true,"runtime":{}})).is_err());
    }
}
