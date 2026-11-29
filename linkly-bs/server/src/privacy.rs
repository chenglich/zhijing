use crate::{agent, ApiError, ApiResult, Shared};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    Json,
};
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::OnceLock,
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const TYPES: [&str; 7] = [
    "token",
    "password",
    "recovery",
    "bank_card",
    "id_number",
    "phone",
    "email",
];
const MAX_EVENTS: i64 = 500;
const ID_NUMBER: &str = r"(?-u:\b)([1-9][0-9]{5}(?:19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9Xx])(?-u:\b)";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    enabled: bool,
    types: BTreeSet<String>,
    exempt_root_ids: BTreeSet<i64>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            types: TYPES[..5].iter().map(|s| (*s).to_owned()).collect(),
            exempt_root_ids: BTreeSet::new(),
        }
    }
}

#[derive(Serialize)]
pub(super) struct Event {
    id: i64,
    at: String,
    operation: String,
    hidden_count: usize,
    types: Vec<String>,
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    let had_checks: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='privacy_checks')",
        [],
        |r| r.get(0),
    )?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS privacy_policy (id INTEGER PRIMARY KEY CHECK(id=1), policy TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS privacy_events (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, operation TEXT NOT NULL, hidden_count INTEGER NOT NULL, types TEXT NOT NULL);")?;
    tx.execute(
        "INSERT OR IGNORE INTO privacy_policy VALUES (1, ?)",
        [serde_json::to_string(&Policy::default()).expect("serialize default policy")],
    )?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS privacy_checks(id INTEGER PRIMARY KEY,at TEXT NOT NULL,operation TEXT NOT NULL,checked_files INTEGER NOT NULL,hidden_count INTEGER NOT NULL,type_counts TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS privacy_files(id INTEGER PRIMARY KEY,at TEXT NOT NULL,document_id INTEGER NOT NULL,title TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS privacy_checks_at ON privacy_checks(at);")?;
    if !had_checks {
        let mut statement =
            tx.prepare("SELECT at,operation,hidden_count,types FROM privacy_events")?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, usize>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (at, operation, count, types) = row?;
            let types: Vec<String> = serde_json::from_str(&types).unwrap_or_default();
            let mut counts = BTreeMap::new();
            if types.len() == 1 {
                counts.insert(types[0].clone(), count);
            }
            tx.execute("INSERT INTO privacy_checks(at,operation,checked_files,hidden_count,type_counts)VALUES(?,?,0,?,?)",params![at,operation,count,serde_json::to_string(&counts).unwrap()])?;
        }
    }
    tx.commit()
}

pub(super) fn remove_exempt_root(db: &Connection, id: i64) -> Result<(), ApiError> {
    let mut policy = load(db)?;
    if policy.exempt_root_ids.remove(&id) {
        db.execute(
            "UPDATE privacy_policy SET policy=? WHERE id=1",
            [serde_json::to_string(&policy).map_err(ApiError::internal)?],
        )
        .map_err(ApiError::internal)?;
    }
    Ok(())
}

fn load(db: &Connection) -> Result<Policy, ApiError> {
    let data: String = db
        .query_row("SELECT policy FROM privacy_policy WHERE id=1", [], |row| {
            row.get(0)
        })
        .map_err(ApiError::internal)?;
    serde_json::from_str(&data).map_err(ApiError::internal)
}

pub(super) async fn settings(State(state): State<Shared>) -> ApiResult<Policy> {
    Ok(Json(load(&state.lock().unwrap().db)?))
}

pub(super) async fn configure(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(policy): Json<Policy>,
) -> ApiResult<Policy> {
    agent::require_owner_origin(&headers)?;
    if policy
        .types
        .iter()
        .any(|value| !TYPES.contains(&value.as_str()))
        || policy.exempt_root_ids.len() > 128
    {
        return Err(ApiError::bad("隐私设置无效"));
    }
    let app = state.lock().unwrap();
    for id in &policy.exempt_root_ids {
        let exists: bool = app
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM roots WHERE id=? AND id>0)",
                [id],
                |row| row.get(0),
            )
            .map_err(ApiError::internal)?;
        if !exists {
            return Err(ApiError::bad("例外资料夹不存在"));
        }
    }
    app.db
        .execute(
            "UPDATE privacy_policy SET policy=? WHERE id=1",
            [serde_json::to_string(&policy).map_err(ApiError::internal)?],
        )
        .map_err(ApiError::internal)?;
    Ok(Json(policy))
}

pub(super) async fn events(State(state): State<Shared>) -> ApiResult<Vec<Event>> {
    let app = state.lock().unwrap();
    let mut stmt = app.db.prepare("SELECT id,at,operation,hidden_count,types FROM privacy_events ORDER BY id DESC LIMIT ?").map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([MAX_EVENTS], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(ApiError::internal)?;
    let mut result = Vec::new();
    for row in rows {
        let (id, at, operation, hidden_count, types) = row.map_err(ApiError::internal)?;
        result.push(Event {
            id,
            at,
            operation,
            hidden_count,
            types: serde_json::from_str(&types).map_err(ApiError::internal)?,
        });
    }
    Ok(Json(result))
}

pub(super) struct Protection {
    policy: Policy,
    exempt_paths: Vec<PathBuf>,
    count: usize,
    types: BTreeSet<String>,
    type_counts: BTreeMap<String, usize>,
    checked: BTreeSet<String>,
    protected: BTreeMap<String, String>,
}

impl Protection {
    pub(super) fn load(db: &Connection) -> Result<Self, ApiError> {
        let policy = load(db)?;
        let mut paths = Vec::new();
        for id in &policy.exempt_root_ids {
            let mut stmt = db
                .prepare("SELECT path FROM roots WHERE id=? AND id>0")
                .map_err(ApiError::internal)?;
            let mut rows = stmt.query([id]).map_err(ApiError::internal)?;
            if let Some(row) = rows.next().map_err(ApiError::internal)? {
                paths.push(PathBuf::from(
                    row.get::<_, String>(0).map_err(ApiError::internal)?,
                ));
            }
        }
        Ok(Self {
            policy,
            exempt_paths: paths,
            count: 0,
            types: BTreeSet::new(),
            type_counts: BTreeMap::new(),
            checked: BTreeSet::new(),
            protected: BTreeMap::new(),
        })
    }

    pub(super) fn mask_document(
        &mut self,
        path: &str,
        title: &mut String,
        body: &mut String,
    ) -> bool {
        if !self.policy.enabled
            || self
                .exempt_paths
                .iter()
                .any(|root| Path::new(path).starts_with(root))
        {
            return false;
        }
        self.checked.insert(path.to_owned());
        let count = self.count;
        self.mask(title);
        self.mask(body);
        if self.count != count {
            self.protected.insert(path.to_owned(), safe_label(title));
        }
        self.count != count
    }

    pub(super) fn mask_text(&mut self, text: &mut String) {
        if self.policy.enabled { self.mask(text); }
    }

    fn mask(&mut self, text: &mut String) {
        static ID_PATTERN: OnceLock<Regex> = OnceLock::new();
        let id_pattern =
            ID_PATTERN.get_or_init(|| Regex::new(ID_NUMBER).expect("valid ID pattern"));
        for (kind, regex) in patterns() {
            if !self.policy.types.contains(*kind) {
                continue;
            }
            let mut spans = regex
                .captures_iter(text)
                .filter_map(|capture| capture.get(1))
                .filter(|span| *kind != "bank_card" || !id_pattern.is_match(span.as_str()));
            if let Some(first) = spans.next() {
                let mut masked = String::with_capacity(text.len());
                let mut cursor = 0;
                for span in std::iter::once(first).chain(spans) {
                    masked.push_str(&text[cursor..span.start()]);
                    masked.push_str("[已隐藏]");
                    for ch in span.as_str().chars() {
                        if ch == '\n' || ch == '\r' {
                            masked.push(ch);
                        }
                    }
                    cursor = span.end();
                    self.count += 1;
                    *self.type_counts.entry((*kind).into()).or_default() += 1;
                }
                masked.push_str(&text[cursor..]);
                self.types.insert((*kind).to_string());
                *text = masked;
            }
        }
    }

    pub(super) fn record(&self, db: &Connection, operation: &str) -> Result<(), ApiError> {
        let at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(ApiError::internal)?;
        let tx = db.unchecked_transaction().map_err(ApiError::internal)?;
        if !self.checked.is_empty() {
            tx.execute("INSERT INTO privacy_checks(at,operation,checked_files,hidden_count,type_counts) VALUES(?,?,?,?,?)",params![at,operation,self.checked.len(),self.count,serde_json::to_string(&self.type_counts).map_err(ApiError::internal)?]).map_err(ApiError::internal)?;
        }
        if self.count > 0 {
            tx.execute(
                "INSERT INTO privacy_events(at,operation,hidden_count,types)VALUES(?,?,?,?)",
                params![
                    at,
                    operation,
                    self.count,
                    serde_json::to_string(&self.types).map_err(ApiError::internal)?
                ],
            )
            .map_err(ApiError::internal)?;
            let has_documents: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='documents')",
                    [],
                    |r| r.get(0),
                )
                .map_err(ApiError::internal)?;
            if has_documents {
                for (path, title) in &self.protected {
                    tx.execute("INSERT INTO privacy_files(at,document_id,title) SELECT ?,id,? FROM documents WHERE path=?",params![at,title,path]).map_err(ApiError::internal)?;
                }
            }
        }
        for table in ["privacy_events", "privacy_checks", "privacy_files"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE julianday(at)<julianday('now','-40 days')"),
                [],
            )
            .map_err(ApiError::internal)?;
        }

        tx.commit().map_err(ApiError::internal)
    }
}

pub(super) fn safe_label(input: &str) -> String {
    let (masked, _, _) = inspect(input);
    masked
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}
pub(super) fn inspect(input: &str) -> (String, usize, BTreeMap<String, usize>) {
    let mut p = Protection {
        policy: Policy {
            enabled: true,
            types: TYPES.iter().map(|s| s.to_string()).collect(),
            exempt_root_ids: BTreeSet::new(),
        },
        exempt_paths: vec![],
        count: 0,
        types: BTreeSet::new(),
        type_counts: BTreeMap::new(),
        checked: BTreeSet::new(),
        protected: BTreeMap::new(),
    };
    let mut value = input.to_owned();
    p.mask(&mut value);
    (value, p.count, p.type_counts)
}
#[derive(Deserialize)]
pub(super) struct SummaryFilter {
    days: Option<u32>,
}
pub(super) async fn summary(
    State(state): State<Shared>,
    Query(filter): Query<SummaryFilter>,
) -> ApiResult<serde_json::Value> {
    use serde_json::json;
    let days = filter.days.unwrap_or(7);
    if ![7, 30].contains(&days) {
        return Err(ApiError::bad("统计范围须为7或30天"));
    }
    let app = state.lock().unwrap();
    let db = &app.db;
    let span = format!("-{days} days");
    let (protected,hidden):(i64,i64)=db.query_row("SELECT coalesce(sum(hidden_count>0),0),coalesce(sum(hidden_count),0) FROM privacy_checks WHERE julianday(at)>=julianday('now',?)",[&span],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ApiError::internal)?;
    let (checked_today,hidden_today):(i64,i64)=db.query_row("SELECT coalesce(sum(checked_files),0),coalesce(sum(hidden_count),0) FROM privacy_checks WHERE substr(at,1,10)=date('now')",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ApiError::internal)?;
    let alerts: i64 = db
        .query_row(
            "SELECT count(*) FROM watch_events WHERE julianday(at)>=julianday('now',?)",
            [&span],
            |r| r.get(0),
        )
        .map_err(ApiError::internal)?;
    let alerts_today: i64 = db
        .query_row(
            "SELECT count(*) FROM watch_events WHERE substr(at,1,10)=date('now')",
            [],
            |r| r.get(0),
        )
        .map_err(ApiError::internal)?;
    let mut stmt=db.prepare("SELECT substr(at,1,10),sum(checked_files),sum(hidden_count),sum(hidden_count>0) FROM privacy_checks WHERE julianday(at)>=julianday('now',?) GROUP BY substr(at,1,10)").map_err(ApiError::internal)?;
    let mut trend: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for row in stmt
        .query_map([&span], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(ApiError::internal)?
    {
        let (date, checked, hidden, protected) = row.map_err(ApiError::internal)?;
        trend.insert(date.clone(),json!({"date":date,"checked_files":checked,"hidden_count":hidden,"protected_calls":protected,"alerts":0}));
    }
    let mut stmt=db.prepare("SELECT substr(at,1,10),count(*) FROM watch_events WHERE julianday(at)>=julianday('now',?) GROUP BY substr(at,1,10)").map_err(ApiError::internal)?;
    for row in stmt
        .query_map([&span], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(ApiError::internal)?
    {
        let (date, n) = row.map_err(ApiError::internal)?;
        let value = trend.entry(date.clone()).or_insert(
            json!({"date":date,"checked_files":0,"hidden_count":0,"protected_calls":0,"alerts":0}),
        );
        value["alerts"] = json!(n);
    }
    let mut counts: BTreeMap<String, usize> = TYPES.iter().map(|s| (s.to_string(), 0)).collect();
    let mut stmt = db
        .prepare("SELECT type_counts FROM privacy_checks WHERE julianday(at)>=julianday('now',?)")
        .map_err(ApiError::internal)?;
    for row in stmt
        .query_map([&span], |r| r.get::<_, String>(0))
        .map_err(ApiError::internal)?
    {
        let raw = row.map_err(ApiError::internal)?;
        let values: BTreeMap<String, usize> =
            serde_json::from_str(&raw).map_err(ApiError::internal)?;
        for (k, v) in values {
            *counts.entry(k).or_default() += v;
        }
    }
    let mut stmt=db.prepare("SELECT document_id,title,at FROM privacy_files WHERE julianday(at)>=julianday('now',?) AND id IN(SELECT max(id) FROM privacy_files GROUP BY document_id) ORDER BY id DESC LIMIT 50").map_err(ApiError::internal)?;
    let files=stmt.query_map([&span],|r|Ok(json!({"document_id":r.get::<_,i64>(0)?,"title":safe_label(&r.get::<_,String>(1)?),"at":r.get::<_,String>(2)?}))).map_err(ApiError::internal)?.collect::<Result<Vec<_>,_>>().map_err(ApiError::internal)?;
    Ok(Json(
        json!({"days":days,"timezone":"UTC","today":{"checked_files":checked_today,"hidden_count":hidden_today,"alerts":alerts_today},"protected_calls":protected+alerts,"hidden_count":hidden,"alerts":alerts,"trend":trend.into_values().collect::<Vec<_>>(),"types":counts.into_iter().map(|(kind,count)|json!({"kind":kind,"count":count})).collect::<Vec<_>>(),"recent_files":files,"recent_alerts":crate::watcher::event_rows_since(db,50,days)?}),
    ))
}

fn patterns() -> &'static Vec<(&'static str, Regex)> {
    static PATTERNS: OnceLock<Vec<(&str, Regex)>> = OnceLock::new();
    PATTERNS.get_or_init(|| [
        ("token", r#"(?i)(?:api[_-]?key|access[_-]?token|secret[_-]?key|token)["']?\s*[:=：]\s*("(?:[^"\\\r\n]|\\[^\r\n])*"|'(?:[^'\\\r\n]|\\[^\r\n])*'|[^\s"',;]+)"#),
        ("token", r"(?s)(-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----.*?-----END (?:RSA |EC |OPENSSH )?PRIVATE KEY-----)"),
        ("token", r"(?-u:\b)(sk-[A-Za-z0-9_-]{12,}|ghp_[A-Za-z0-9]{20,})(?-u:\b)"),
        ("password", r#"(?i)(?:password|passwd|pwd|密码)["']?\s*[:=：]\s*("(?:[^"\\\r\n]|\\[^\r\n])*"|'(?:[^'\\\r\n]|\\[^\r\n])*'|[^\s"',;]+)"#),
        ("recovery", r#"(?i)(?:recovery[_ -]?(?:code|phrase)|seed[_ -]?phrase|mnemonic|恢复码|助记词)["']?\s*[:=：]\s*("(?:[^"\\\r\n]|\\[^\r\n])*"|'(?:[^'\\\r\n]|\\[^\r\n])*'|[^\r\n"']+)"#),
        ("id_number", ID_NUMBER),
        ("bank_card", r"(?-u:\b)([0-9]{16,19})(?-u:\b)"),
        ("phone", r"(?-u:\b)(1[3-9][0-9]{9})(?-u:\b)"),
        ("email", r"(?i)(?-u:\b)([a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,})(?-u:\b)"),
    ].into_iter().map(|(kind, pattern)| (kind, Regex::new(pattern).expect("valid privacy pattern"))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_full_text_before_truncation_and_records_only_masks() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL);")
            .unwrap();
        register(&db).unwrap();
        let mut protection = Protection::load(&db).unwrap();
        let mut title = "普通标题".to_string();
        let mut body = format!("{}password = \"canaryprivacyvalue\"", "a".repeat(190));
        protection.mask_document("/fixture/test.txt", &mut title, &mut body);
        let snippet: String = body.chars().take(200).collect();
        assert!(!snippet.contains("canary"));
        assert!(!body.contains("canaryprivacyvalue"));
        assert_eq!(protection.count, 1);
        protection.record(&db, "search").unwrap();
        let (count, types): (i64, String) = db
            .query_row("SELECT hidden_count,types FROM privacy_events", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(types, "[\"password\"]");
        assert!(!types.contains("canaryprivacyvalue"));
    }

    #[test]
    fn legacy_privacy_counts_upgrade_once_without_inventing_file_counts() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE privacy_events(id INTEGER PRIMARY KEY,at TEXT NOT NULL,operation TEXT NOT NULL,hidden_count INTEGER NOT NULL,types TEXT NOT NULL); INSERT INTO privacy_events VALUES(1,'2026-11-01T00:00:00Z','read',3,'[\"password\"]');").unwrap();
        register(&db).unwrap();
        register(&db).unwrap();
        let actual: (i64, i64, i64) = db
            .query_row(
                "SELECT count(*),sum(checked_files),sum(hidden_count) FROM privacy_checks",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(actual, (1, 0, 3));
    }
    #[test]
    fn title_only_mask_counts_checked_files_without_truncating_totals() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL); CREATE TABLE documents(id INTEGER PRIMARY KEY,path TEXT,title TEXT); INSERT INTO documents VALUES(1,'/fixture/title.txt','password=title-secret');").unwrap();
        register(&db).unwrap();
        for _ in 0..510 {
            let mut protection = Protection::load(&db).unwrap();
            let mut title = "password=title-secret".to_string();
            let mut body = "ordinary body".to_string();
            assert!(protection.mask_document("/fixture/title.txt", &mut title, &mut body));
            assert!(!title.contains("title-secret"));
            protection.record(&db, "read").unwrap();
        }
        let (checked, hidden): (i64, i64) = db
            .query_row(
                "SELECT sum(checked_files),sum(hidden_count) FROM privacy_checks",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((checked, hidden), (510, 510));
        let title: String = db
            .query_row("SELECT title FROM privacy_files LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert!(!title.contains("title-secret"));
        let mut protection = Protection::load(&db).unwrap();
        let mut title = "safe title".into();
        let mut body = "safe body".into();
        assert!(!protection.mask_document("/fixture/title.txt", &mut title, &mut body));
        protection.record(&db, "read").unwrap();
        assert_eq!(
            db.query_row("SELECT sum(checked_files) FROM privacy_checks", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            511
        );
    }

    #[test]
    fn masks_quoted_values_token_prefixes_and_private_keys() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL);")
            .unwrap();
        register(&db).unwrap();
        let mut protection = Protection::load(&db).unwrap();
        let mut title = String::new();
        let mut body = "password = \"hello private world\"\ntoken = abcdefgh\nsk-abcdefghijklmnop\n-----BEGIN PRIVATE KEY-----\nprivate-key-body\n-----END PRIVATE KEY-----".to_string();
        body.push_str("\n{\"password\": \"json\\\"fixture\"}");
        protection.mask_document("/fixture", &mut title, &mut body);
        for secret in [
            "hello",
            "private world",
            "abcdefgh",
            "sk-abcdefghijklmnop",
            "private-key-body",
            "fixture",
        ] {
            assert!(!body.contains(secret), "{body}");
        }
        assert_eq!(protection.count, 5);
    }

    #[test]
    fn masks_numbers_adjacent_to_chinese_text() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL);")
            .unwrap();
        register(&db).unwrap();
        let mut protection = Protection::load(&db).unwrap();
        protection.policy.types.insert("phone".into());
        protection.policy.types.remove("id_number");
        let mut title = String::new();
        let mut body = "银行卡6222021234567890手机号13800138000证件110101199001010010".to_string();
        protection.mask_document("/fixture", &mut title, &mut body);
        assert_eq!(body, "银行卡[已隐藏]手机号[已隐藏]证件110101199001010010");
    }

    #[test]
    fn configured_types_and_path_exemptions_apply() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL); INSERT INTO roots VALUES(1, '/fixture/exempt');").unwrap();
        register(&db).unwrap();
        let mut policy = Policy::default();
        policy.types.insert("email".into());
        policy.exempt_root_ids.insert(1);
        db.execute(
            "UPDATE privacy_policy SET policy=?",
            [serde_json::to_string(&policy).unwrap()],
        )
        .unwrap();
        let mut protection = Protection::load(&db).unwrap();
        let mut title = String::new();
        let mut body = "agent-fixture@example.invalid".to_string();
        protection.mask_document("/fixture/exempt/example.txt", &mut title, &mut body);
        assert_eq!(body, "agent-fixture@example.invalid");
        protection.mask_document("/fixture/exempt-other/example.txt", &mut title, &mut body);
        assert_eq!(body, "[已隐藏]");
        assert_eq!(protection.count, 1);
    }
}
