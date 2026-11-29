mod annotations;
use crate::{libraries, read_document, search_documents, ApiError, ApiResult, App, Search, Shared};
use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    Json,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashSet},
    time::SystemTime,
};
use time::{
    format_description::well_known::Rfc3339, macros::format_description, Date, OffsetDateTime,
};
use uuid::Uuid;

const MAX_LIBRARIES: usize = 128;
const MAX_READ_CHARS: usize = 16_000;

#[derive(Deserialize)]
pub(super) struct Configuration {
    enabled: bool,
    library_ids: BTreeSet<i64>,
    notes_write_enabled: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct Settings {
    enabled: bool,
    library_ids: Vec<i64>,
    token_configured: bool,
    notes_write_enabled: bool,
}

struct Policy {
    enabled: bool,
    library_ids: Vec<i64>,
    token_hash: Option<String>,
    notes_write_enabled: bool,
}

#[derive(Serialize)]
pub(super) struct Token {
    token: String,
}

#[derive(Serialize)]
pub(super) struct Log {
    id: i64,
    at: String,
    operation: String,
    status: u16,
}

#[derive(Clone, Copy)]
enum Operation {
    Search,
    Read,
    NoteSave,
    Outline,
    Grep,
    Libraries,
    List,
    Explore,
    FindPaths,
}

#[derive(Serialize)]
struct AgentHit {
    id: i64,
    title: String,
    kind: String,
    snippet: String,
    doc_id: i64,
    path: String,
    relevance: Option<f64>,
    word_count: usize,
    char_count: usize,
    total_lines: usize,
    has_outline: bool,
    modified_at: Option<u128>,
    keywords: Vec<String>,
    matched_in: Vec<&'static str>,
}

#[derive(Serialize)]
struct ResponseMeta {
    now: String,
}

fn response_meta() -> ResponseMeta {
    ResponseMeta {
        now: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
    }
}

#[derive(Serialize)]
pub(super) struct AgentHits {
    hits: Vec<AgentHit>,
    count: usize,
    annotations_incomplete: bool,
    #[serde(flatten)]
    search: SearchMetadata,
    _meta: ResponseMeta,
}

#[derive(Serialize)]
pub(super) struct AgentDocument {
    title: String,
    body: String,
    revision: i64,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    note_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<ReadPage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<ReadImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<crate::agent_image::EncodedImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_info: Option<ImageInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    annotations: Option<annotations::Page>,
    #[serde(skip_serializing_if = "Option::is_none")]
    processing: Option<crate::jobs::Processing>,
    _meta: ResponseMeta,
}

#[derive(Serialize)]
struct ImageInfo {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'static str>,
    message: &'static str,
}

#[derive(Deserialize)]
pub(super) struct ReadQuery {
    offset: Option<usize>,
    limit: Option<usize>,
    column: Option<usize>,
    annotations_offset: Option<usize>,
    #[serde(default)]
    image_text: ImageText,
    #[serde(default)]
    include_image: bool,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ImageText {
    None,
    #[default]
    Abstract,
    Full,
}

#[derive(Serialize)]
struct ReadImage {
    line: usize,
    doc_id: i64,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    char_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<bool>,
}

#[derive(Serialize)]
struct ReadPage {
    offset: usize,
    limit: usize,
    column: usize,
    total_lines: usize,
    next_offset: Option<usize>,
    next_column: Option<usize>,
}

fn page_body(body: &str, offset: usize, limit: usize, column: usize) -> (String, ReadPage, bool) {
    let lines = body.split_inclusive('\n');
    let total_lines = lines.clone().count();
    let mut result = String::new();
    let mut next = None;
    let mut count = 0;
    for (index, line) in lines.enumerate().skip(offset - 1).take(limit) {
        let start = if index == offset - 1 { column - 1 } else { 0 };
        for (position, ch) in line.chars().enumerate().skip(start) {
            if count == MAX_READ_CHARS {
                next = Some((index + 1, position + 1));
                break;
            }
            result.push(ch);
            count += 1;
        }
        if next.is_some() {
            break;
        }
    }
    if next.is_none() && offset.saturating_add(limit - 1) < total_lines {
        next = Some((offset + limit, 1));
    }
    let whole = offset == 1 && column == 1 && next.is_none();
    let (next_offset, next_column) = next.map_or((None, None), |(a, b)| (Some(a), Some(b)));
    (
        result,
        ReadPage {
            offset,
            limit,
            column,
            total_lines,
            next_offset,
            next_column,
        },
        !whole,
    )
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS agent_policy (
            id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL,
            library_ids TEXT NOT NULL, token_hash TEXT
         );
         INSERT OR IGNORE INTO agent_policy (id,enabled,library_ids) VALUES (1,0,'[]');
         CREATE TABLE IF NOT EXISTS agent_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL,
            operation TEXT NOT NULL, status INTEGER NOT NULL
         );",
    )?;
    let has_column: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_policy') WHERE name='notes_write_enabled')", [], |row| row.get(0))?;
    if !has_column {
        db.execute(
            "ALTER TABLE agent_policy ADD COLUMN notes_write_enabled INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

impl Policy {
    fn load(db: &Connection) -> Result<Self, ApiError> {
        let (enabled, ids, token_hash, notes_write_enabled): (bool, String, Option<String>, bool) = db
            .query_row(
                "SELECT enabled,library_ids,token_hash,notes_write_enabled FROM agent_policy WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(ApiError::internal)?;
        let ids = serde_json::from_str::<Vec<i64>>(&ids).map_err(ApiError::internal)?;
        Ok(Self {
            enabled,
            library_ids: active_libraries(db, ids)?,
            token_hash,
            notes_write_enabled,
        })
    }

    fn settings(self) -> Settings {
        Settings {
            enabled: self.enabled,
            library_ids: self.library_ids,
            token_configured: self.token_hash.is_some(),
            notes_write_enabled: self.notes_write_enabled,
        }
    }

    fn authenticate(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        if !self.enabled {
            return Err(forbidden("Agent 访问已关闭"));
        }
        let supplied = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| value.len() == 64);
        if !self
            .token_hash
            .as_deref()
            .zip(supplied)
            .is_some_and(|(expected, supplied)| {
                digest_matches(expected, &crate::digest(supplied.as_bytes()))
            })
        {
            return Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "AGENT_UNAUTHORIZED".into(),
                "需要有效的访问令牌".into(),
            ));
        }
        if self.library_ids.is_empty() {
            return Err(forbidden("没有可访问的知识库"));
        }
        Ok(())
    }

    fn document_ids(&self, app: &App, requested: Option<i64>) -> Result<HashSet<i64>, ApiError> {
        if requested.is_some_and(|id| !self.library_ids.contains(&id)) {
            return Err(forbidden("知识库不在授权范围内"));
        }
        let mut ids = HashSet::new();
        for library in self
            .library_ids
            .iter()
            .copied()
            .filter(|id| requested.is_none_or(|selected| selected == *id))
        {
            ids.extend(libraries::document_ids(app, library)?);
        }
        Ok(ids)
    }
}

fn active_libraries(
    db: &Connection,
    candidates: impl IntoIterator<Item = i64>,
) -> Result<Vec<i64>, ApiError> {
    let mut exists = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM local_libraries WHERE id=?)")
        .map_err(ApiError::internal)?;
    let mut active = Vec::new();
    for id in candidates {
        if exists
            .query_row([id], |row| row.get::<_, bool>(0))
            .map_err(ApiError::internal)?
        {
            active.push(id);
        }
    }
    Ok(active)
}

fn forbidden(message: &'static str) -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "AGENT_FORBIDDEN".into(),
        message.into(),
    )
}

fn digest_matches(expected: &str, candidate: &str) -> bool {
    expected.len() == candidate.len()
        && expected
            .bytes()
            .zip(candidate.bytes())
            .fold(0, |difference, (left, right)| difference | (left ^ right))
            == 0
}

pub(super) fn require_owner_origin(headers: &HeaderMap) -> Result<(), ApiError> {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("http://"));
    if host.is_none() || origin != host {
        return Err(forbidden("请通过本机管理界面操作"));
    }
    Ok(())
}

pub(super) async fn settings(State(state): State<Shared>) -> ApiResult<Settings> {
    Ok(Json(Policy::load(&state.lock().unwrap().db)?.settings()))
}

pub(super) async fn configure(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(configuration): Json<Configuration>,
) -> ApiResult<Settings> {
    require_owner_origin(&headers)?;
    if configuration.library_ids.len() > MAX_LIBRARIES
        || configuration.library_ids.iter().any(|id| *id <= 0)
        || (configuration.enabled && configuration.library_ids.is_empty())
    {
        return Err(ApiError::bad("请为 Agent 选择有效的知识库"));
    }
    let app = state.lock().unwrap();
    let active = active_libraries(&app.db, configuration.library_ids.iter().copied())?;
    if active.len() != configuration.library_ids.len() {
        return Err(ApiError::bad("所选知识库已失效，请重新选择"));
    }
    let library_ids = serde_json::to_string(&active).map_err(ApiError::internal)?;
    app.db
        .execute(
            "UPDATE agent_policy SET enabled=?,library_ids=?,notes_write_enabled=COALESCE(?,notes_write_enabled) WHERE id=1",
            params![configuration.enabled, library_ids, configuration.notes_write_enabled],
        )
        .map_err(ApiError::internal)?;
    Ok(Json(Policy::load(&app.db)?.settings()))
}

pub(super) async fn rotate(State(state): State<Shared>, headers: HeaderMap) -> ApiResult<Token> {
    require_owner_origin(&headers)?;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let token_hash = crate::digest(token.as_bytes());
    state
        .lock()
        .unwrap()
        .db
        .execute(
            "UPDATE agent_policy SET token_hash=? WHERE id=1",
            [&token_hash],
        )
        .map_err(ApiError::internal)?;
    Ok(Json(Token { token }))
}

pub(super) async fn logs(State(state): State<Shared>) -> ApiResult<Vec<Log>> {
    let app = state.lock().unwrap();
    app.db
        .execute(
            "DELETE FROM agent_logs WHERE julianday(at) < julianday('now', '-40 days')",
            [],
        )
        .map_err(ApiError::internal)?;
    let mut query = app
        .db
        .prepare_cached("SELECT id,at,operation,status FROM agent_logs ORDER BY id DESC")
        .map_err(ApiError::internal)?;
    let logs = query
        .query_map([], |row| {
            Ok(Log {
                id: row.get(0)?,
                at: row.get(1)?,
                operation: row.get(2)?,
                status: row.get(3)?,
            })
        })
        .map_err(ApiError::internal)?
        .collect::<Result<_, _>>()
        .map_err(ApiError::internal)?;
    Ok(Json(logs))
}

fn audit(db: &mut Connection, operation: Operation, status: StatusCode) -> Result<(), ApiError> {
    db.execute(
        "DELETE FROM agent_logs WHERE julianday(at) < julianday('now', '-40 days')",
        [],
    )
    .map_err(ApiError::internal)?;
    if !crate::telemetry::recording_enabled(db)? {
        return Ok(());
    }
    let at = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(ApiError::internal)?;
    let action = match operation {
        Operation::Search => "search",
        Operation::Read => "read",
        Operation::NoteSave => "note_save",
        Operation::Outline => "outline",
        Operation::Grep => "grep",
        Operation::Libraries => "list_libraries",
        Operation::List => "list",
        Operation::Explore => "explore",
        Operation::FindPaths => "find_paths",
    };
    let tx = db.transaction().map_err(ApiError::internal)?;
    tx.execute(
        "INSERT INTO agent_logs (at,operation,status) VALUES (?,?,?)",
        params![at, action, status.as_u16()],
    )
    .map_err(ApiError::internal)?;
    tx.commit().map_err(ApiError::internal)
}

fn invoke<T>(
    app: &mut App,
    headers: &HeaderMap,
    operation: Operation,
    action: impl FnOnce(&App, Policy) -> Result<T, ApiError>,
) -> ApiResult<T> {
    let result = Policy::load(&app.db).and_then(|policy| {
        policy.authenticate(headers)?;
        action(app, policy)
    });
    let status = result
        .as_ref()
        .err()
        .map_or(StatusCode::OK, |error| error.0);
    if audit(&mut app.db, operation, status).is_err() {
        if !matches!(operation, Operation::NoteSave) || result.is_err() {
            return Err(service_error());
        }
        eprintln!("Agent 笔记已保存，但调用日志写入失败");
    }
    result.map(Json).map_err(|error| {
        if error.0.is_server_error() {
            service_error()
        } else {
            error
        }
    })
}

fn service_error() -> ApiError {
    ApiError::internal("本机 Agent 服务暂不可用")
}

struct PreparedSearch {
    input: Search,
    candidates: Vec<i64>,
    public_paths: BTreeMap<i64, String>,
    notes_scope: bool,
    annotations_scope: bool,
    limit: usize,
    sort: crate::SearchTimeSort,
}

#[derive(Serialize)]
struct SearchMetadata {
    search_mode: &'static str,
    semantic_status: String,
    semantic_coverage: SemanticCoverage,
}

#[derive(Serialize)]
struct SemanticCoverage {
    indexed: usize,
    eligible: usize,
}

fn validate_query(input: &Search) -> Result<(), ApiError> {
    if input.query.trim().chars().count() > 300 {
        return Err(ApiError::bad("搜索内容过长"));
    }
    Ok(())
}

fn prepare_agent_search(
    app: &App,
    policy: &Policy,
    input: &Search,
    audit_operation: Option<&str>,
) -> Result<PreparedSearch, ApiError> {
    let mut input = input.clone();
    if input.limit.is_some_and(|limit| !(1..=50).contains(&limit)) {
        return Err(ApiError::bad("搜索参数无效"));
    }
    let notes_scope = input.scope == crate::SearchScope::Notes;
    let annotations_scope = input.scope == crate::SearchScope::Annotations;
    if annotations_scope
        && regex::Regex::new(r"(?:^|\s)[\p{L}\p{N}_-]+:")
            .unwrap()
            .is_match(&input.query)
    {
        return Err(ApiError::bad("批注搜索不支持显式字段"));
    }
    let limit = input.limit.unwrap_or(20);
    let sort = input.time_sort;
    let path_pattern = if notes_scope {
        None
    } else {
        input.path_glob.as_deref().map(path_pattern).transpose()?
    };
    let after = input
        .modified_after
        .as_deref()
        .map(parse_list_date)
        .transpose()?;
    let before = input
        .modified_before
        .as_deref()
        .map(parse_list_date)
        .transpose()?;
    if after.zip(before).is_some_and(|(a, b)| a > b) {
        return Err(ApiError::bad("搜索时间范围无效"));
    }
    if input
        .format
        .as_deref()
        .is_some_and(|key| !crate::extraction::Format::TYPE_KEYS.contains(&key))
    {
        return Err(ApiError::bad("文件类型无效"));
    }
    let format = input.format.clone();
    let doc_types = input.doc_types.take();
    let library_id = input.library_id.take();
    let selected_library = if notes_scope { None } else { library_id };
    if notes_scope {
        input.path_glob = None;
    }
    validate_query(&input)?;
    let mut scope = policy.document_ids(app, selected_library)?;
    let projected = projection(app, &policy, selected_library, None, audit_operation)?;
    let public_paths: BTreeMap<i64, String> = projected
        .into_iter()
        .filter_map(|doc| {
            doc.doc_id
                .map(|id| (id, doc.relative_file.unwrap_or(doc.title)))
        })
        .collect();
    scope.retain(|id| public_paths.contains_key(id));
    if notes_scope || input.tags.as_ref().is_some_and(|tags| !tags.is_empty()) {
        let tags: BTreeSet<String> = input
            .tags
            .take()
            .unwrap_or_default()
            .iter()
            .map(|tag| normalize_tag(tag))
            .collect();
        let notes = live_notes_projection(app, &policy, selected_library, false, None)?;
        let ids: HashSet<i64> = notes
            .into_iter()
            .filter_map(|note| {
                let visible = note.note_metadata.as_ref()?;
                if tags.is_subset(&visible.tags) {
                    note.doc_id
                } else {
                    None
                }
            })
            .collect();
        scope.retain(|id| ids.contains(id));
    }
    input.root_id = None;
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut candidates = Vec::new();
    let mut eligible: Vec<_> = scope.into_iter().collect();
    eligible.sort_unstable();
    for id in eligible {
        let (path, body): (String, Option<String>) = app
            .db
            .query_row("SELECT path,body FROM documents WHERE id=?", [id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(ApiError::internal)?;
        if !crate::notes::matches_indexed_body(app, &path, body.as_deref()) {
            continue;
        }
        let file = std::path::Path::new(&path);
        if format.as_deref().is_some_and(|key| {
            !crate::extraction::Format::detect(file).is_some_and(|f| f.key() == key)
        }) || doc_types
            .as_ref()
            .is_some_and(|types| !ListDocType::detect(file).is_some_and(|t| types.contains(&t)))
        {
            continue;
        }
        if let Some(pattern) = &path_pattern {
            let mut visible = path.clone();
            protection.mask_document(&path, &mut String::new(), &mut visible);
            if visible != path || !pattern.is_match(&path) {
                continue;
            }
        }
        if after.is_some() || before.is_some() {
            let Some(modified) = file_modified(&path) else {
                continue;
            };
            let date = OffsetDateTime::from(modified);
            if after.is_some_and(|a| date < a) || before.is_some_and(|b| date > b) {
                continue;
            }
        }
        candidates.push(id);
    }
    Ok(PreparedSearch {
        input,
        candidates,
        public_paths,
        notes_scope,
        annotations_scope,
        limit,
        sort,
    })
}

async fn query_semantic(
    state: &Shared,
    input: &Search,
    candidates: &HashSet<i64>,
) -> Result<crate::semantic::SemanticResult, ApiError> {
    if input.scope == crate::SearchScope::Annotations || input.query.trim().is_empty() {
        let mut result = crate::semantic::query(state, "", candidates).await?;
        result.status = if input.scope == crate::SearchScope::Annotations {
            "annotations_only"
        } else {
            "empty_query"
        }
        .into();
        return Ok(result);
    }
    crate::semantic::query(state, &input.query, candidates).await
}

fn checked_semantic(
    app: &App,
    mut result: crate::semantic::SemanticResult,
    candidates: &HashSet<i64>,
) -> Result<crate::semantic::SemanticResult, ApiError> {
    if !result.ranked.is_empty() {
        if let Some(status) = result.current_failure(app) {
            result.ranked.clear();
            result.status = status;
        }
    }
    let valid: HashSet<_> = result
        .ranked
        .iter()
        .filter_map(|(id, _)| {
            (candidates.contains(id) && result.document_current(app, *id)).then_some(*id)
        })
        .collect();
    result.ranked.retain(|(id, _)| valid.contains(id));
    Ok(result)
}

fn search_metadata(
    app: &App,
    input: &Search,
    candidates: &HashSet<i64>,
    result: &crate::semantic::SemanticResult,
) -> Result<SearchMetadata, ApiError> {
    let cfg = crate::models::load(&app.db)?;
    let (indexed, eligible) = crate::semantic::coverage(&app.db, &cfg, Some(candidates))?;
    let status = if input.scope == crate::SearchScope::Annotations {
        "annotations_only".into()
    } else if input.query.trim().is_empty() {
        "empty_query".into()
    } else if !cfg.enabled {
        "disabled".into()
    } else if let Some(status) = result.current_failure(app) {
        status
    } else if matches!(result.status.as_str(), "ready" | "partial" | "empty") {
        if eligible == 0 {
            "empty"
        } else if indexed < eligible {
            "partial"
        } else {
            "ready"
        }
        .into()
    } else {
        result.status.clone()
    };
    let search_mode = if matches!(
        status.as_str(),
        "annotations_only" | "empty_query" | "disabled"
    ) {
        "keyword_only"
    } else if matches!(status.as_str(), "ready" | "partial")
        && (indexed > 0 || !result.ranked.is_empty())
    {
        "hybrid"
    } else {
        "keyword_fallback"
    };
    Ok(SearchMetadata {
        search_mode,
        semantic_status: status,
        semantic_coverage: SemanticCoverage { indexed, eligible },
    })
}

pub(super) async fn search(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<Search>, JsonRejection>,
) -> ApiResult<AgentHits> {
    let prepared = {
        let mut app = state.lock().unwrap();
        let result: Result<_, ApiError> = (|| {
            let policy = Policy::load(&app.db)?;
            policy.authenticate(&headers)?;
            let Json(input) = input.map_err(|_| ApiError::bad("搜索参数无效"))?;
            let prepared = prepare_agent_search(&app, &policy, &input, None)?;
            Ok((
                input,
                prepared.candidates.into_iter().collect::<HashSet<_>>(),
            ))
        })();
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                audit(&mut app.db, Operation::Search, error.0)?;
                Err(if error.0.is_server_error() {
                    service_error()
                } else {
                    error
                })
            }
        }
    }?;
    let (input, candidates) = prepared;
    let semantic = query_semantic(&state, &input, &candidates).await;
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Search,
        |app, policy| {
            let prepared = prepare_agent_search(app, &policy, &input, Some("search"))?;
            finish_agent_search(app, prepared, semantic?)
        },
    )
}

fn finish_agent_search(
    app: &App,
    prepared: PreparedSearch,
    semantic: crate::semantic::SemanticResult,
) -> Result<AgentHits, ApiError> {
    let PreparedSearch {
        mut input,
        candidates,
        public_paths,
        notes_scope,
        annotations_scope,
        limit,
        sort,
    } = prepared;
    let needle = input.query.trim().to_lowercase();
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut incomplete = candidates.len() > 10_000;
    let candidate_set: HashSet<i64> = candidates.iter().copied().collect();
    let semantic = checked_semantic(app, semantic, &candidate_set)?;
    let meta = search_metadata(app, &input, &candidate_set, &semantic)?;
    input.scope = crate::SearchScope::Folder;
    input.limit = Some(10_000);
    input.time_sort = crate::SearchTimeSort::Default;
    let result = search_documents(
        app,
        input.clone(),
        Some(&candidate_set),
        Some(&mut protection),
    )?;
    let keyword_order: Vec<_> = result.hits.iter().map(|hit| hit.id).collect();
    let content_scores: BTreeMap<i64, f32> = result
        .hits
        .into_iter()
        .map(|hit| (hit.id, hit.score))
        .collect();
    let semantic_ids: HashSet<_> = semantic.ranked.iter().map(|(id, _)| *id).collect();
    let mut literal_ids = HashSet::new();
    let mut hits = Vec::new();
    for (index, id) in candidates.into_iter().enumerate() {
        let content_hit = content_scores.contains_key(&id) && !annotations_scope;
        let semantic_hit = semantic_ids.contains(&id) && !annotations_scope;
        if !content_hit && !semantic_hit && index >= 10_000 {
            continue;
        }
        let mut document = app
            .db
            .query_row(
                "SELECT title,path,coalesce(body,''),revision FROM documents WHERE id=?",
                [id],
                |row| {
                    Ok(crate::Document {
                        title: row.get(0)?,
                        path: row.get(1)?,
                        body: row.get(2)?,
                        revision: row.get(3)?,
                        processing: None,
                    })
                },
            )
            .map_err(ApiError::internal)?;
        let annotation_text = if !notes_scope && !needle.is_empty() && index < 10_000 {
            match annotations::matches(&document.path, &needle, &mut protection) {
                Ok(value) => value,
                Err(_) => {
                    incomplete = true;
                    None
                }
            }
        } else {
            None
        };
        let annotation_hit = annotation_text.is_some();
        if !content_hit && !semantic_hit && !annotation_hit {
            continue;
        }
        if std::path::Path::new(&document.path)
            .starts_with(app.data_dir.join(crate::notes::DIRECTORY))
        {
            let note = crate::notes::note_at_path(app, &document.path)
                .ok_or_else(|| ApiError::missing("文件不存在"))?;
            document.body = note.body;
        }
        protection.mask_document(&document.path, &mut document.title, &mut document.body);
        let title_match = crate::query_matches(&document.title, &needle);
        let content_match = content_hit
            && crate::query_matches(&format!("{}\n{}", document.title, document.body), &needle);
        if !annotation_hit && !content_match && !semantic_hit {
            continue;
        }
        if content_match {
            literal_ids.insert(id);
        }
        let path = public_paths.get(&id).cloned().unwrap_or_default();
        let clean_body = document.body.replace('\r', "");
        let (word_count, terms, _) = explore_terms(&clean_body.replace("[已隐藏]", " "), 50_000);
        let mut terms: Vec<_> = terms.into_iter().collect();
        terms.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        hits.push(AgentHit {
            id,
            doc_id: id,
            title: document.title,
            path,
            kind: if !content_match && semantic_hit {
                "semantic"
            } else if !content_match {
                "annotation"
            } else if title_match {
                "filename"
            } else {
                "body"
            }
            .into(),
            snippet: if !content_match && !semantic_hit {
                annotation_text
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect()
            } else {
                document.body.chars().take(200).collect()
            },
            relevance: content_scores.get(&id).map(|score| {
                let score = f64::from(score.max(0.0));
                score / (1.0 + score)
            }),
            word_count,
            char_count: clean_body.chars().count(),
            total_lines: clean_body.split_inclusive('\n').count(),
            has_outline: markdown_has_outline(&document.path, &clean_body),
            modified_at: file_modified(&document.path)
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis()),
            keywords: terms.into_iter().take(10).map(|(term, _)| term).collect(),
            matched_in: [
                content_match.then_some("content"),
                semantic_hit.then_some("semantic"),
                annotation_hit.then_some("annotations"),
            ]
            .into_iter()
            .flatten()
            .collect(),
        });
    }
    if meta.search_mode == "hybrid" {
        let keyword_order: Vec<_> = keyword_order
            .into_iter()
            .filter(|id| literal_ids.contains(id))
            .collect();
        let scores: BTreeMap<_, _> = crate::semantic::rrf(&keyword_order, &semantic.ranked)
            .into_iter()
            .collect();
        for hit in &mut hits {
            hit.relevance = scores.get(&hit.id).map(|score| f64::from(*score));
        }
    }
    hits.sort_by(|a, b| {
        let base = (a.kind != "filename", &a.title, &a.path).cmp(&(
            b.kind != "filename",
            &b.title,
            &b.path,
        ));
        match sort {
            crate::SearchTimeSort::Default => (a.kind != "filename")
                .cmp(&(b.kind != "filename"))
                .then_with(|| {
                    b.relevance
                        .partial_cmp(&a.relevance)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then(base),
            crate::SearchTimeSort::Newest => b.modified_at.cmp(&a.modified_at).then(base),
            crate::SearchTimeSort::Oldest => match (a.modified_at, b.modified_at) {
                (Some(a), Some(b)) => a.cmp(&b).then(base),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => base,
            },
        }
    });
    hits.truncate(limit);
    protection.record(&app.db, "search")?;
    Ok(AgentHits {
        annotations_incomplete: incomplete,
        search: meta,
        count: hits.len(),
        hits,
        _meta: response_meta(),
    })
}

fn workspace_candidates(app: &App, input: &Search) -> Result<HashSet<i64>, ApiError> {
    validate_query(input)?;
    if input.scope == crate::SearchScope::Annotations {
        return Err(ApiError::bad("批注搜索请通过 Agent 接口调用"));
    }
    if input.root_id.is_some_and(|id| id <= 0) {
        return Err(ApiError::bad("资料夹编号无效"));
    }
    if input
        .format
        .as_deref()
        .is_some_and(|key| !crate::extraction::Format::TYPE_KEYS.contains(&key))
    {
        return Err(ApiError::bad("文件类型无效"));
    }
    let pattern = input.path_glob.as_deref().map(path_pattern).transpose()?;
    let after = input
        .modified_after
        .as_deref()
        .map(parse_list_date)
        .transpose()?;
    let before = input
        .modified_before
        .as_deref()
        .map(parse_list_date)
        .transpose()?;
    if after.zip(before).is_some_and(|(a, b)| a > b) {
        return Err(ApiError::bad("搜索时间范围无效"));
    }
    let library_ids = input
        .library_id
        .map(|id| libraries::document_ids(app, id))
        .transpose()?;
    let tags: BTreeSet<_> = input
        .tags
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|t| normalize_tag(t))
        .collect();
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut stmt = app.db.prepare("SELECT d.id,d.path,d.body FROM documents d WHERE EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id AND (?1 IS NULL OR rd.root_id=?1))").map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([input.root_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(ApiError::internal)?;
    let mut candidates = HashSet::new();
    for row in rows {
        let (id, path, body) = row.map_err(ApiError::internal)?;
        let file = std::path::Path::new(&path);
        if library_ids.as_ref().is_some_and(|ids| !ids.contains(&id))
            || input.format.as_deref().is_some_and(|key| {
                !crate::extraction::Format::detect(file).is_some_and(|f| f.key() == key)
            })
            || input
                .doc_types
                .as_ref()
                .is_some_and(|types| !ListDocType::detect(file).is_some_and(|t| types.contains(&t)))
            || !crate::notes::matches_indexed_body(app, &path, body.as_deref())
        {
            continue;
        }
        if input.scope == crate::SearchScope::Notes || !tags.is_empty() {
            let Some(note) = crate::notes::note_at_path(app, &path) else {
                continue;
            };
            let note_tags = note.tags.iter().map(|t| normalize_tag(t)).collect();
            if !tags.is_subset(&note_tags) {
                continue;
            }
        }
        if let Some(pattern) = &pattern {
            let mut visible = path.clone();
            protection.mask_document(&path, &mut String::new(), &mut visible);
            if visible != path || !pattern.is_match(&path) {
                continue;
            }
        }
        if after.is_some() || before.is_some() {
            let Some(modified) = file_modified(&path) else {
                continue;
            };
            let date = OffsetDateTime::from(modified);
            if after.is_some_and(|a| date < a) || before.is_some_and(|b| date > b) {
                continue;
            }
        }
        candidates.insert(id);
    }
    Ok(candidates)
}

pub(super) async fn workspace_search(
    State(state): State<Shared>,
    Json(input): Json<Search>,
) -> ApiResult<serde_json::Value> {
    let candidates = { workspace_candidates(&state.lock().unwrap(), &input)? };
    let semantic = query_semantic(&state, &input, &candidates).await?;
    let app = state.lock().unwrap();
    let candidates = workspace_candidates(&app, &input)?;
    let semantic = checked_semantic(&app, semantic, &candidates)?;
    let meta = search_metadata(&app, &input, &candidates, &semantic)?;
    let mut keyword_input = input.clone();
    keyword_input.time_sort = crate::SearchTimeSort::Default;
    let mut hits = search_documents(&app, keyword_input, Some(&candidates), None)?.hits;
    let keyword_order: Vec<_> = hits.iter().map(|hit| hit.id).collect();
    let existing: HashSet<_> = keyword_order.iter().copied().collect();
    for (id, score) in &semantic.ranked {
        if existing.contains(id) {
            continue;
        }
        let hit = app
            .db
            .query_row(
                "SELECT title,path,coalesce(body,'') FROM documents WHERE id=?",
                [id],
                |r| {
                    let body: String = r.get(2)?;
                    Ok(crate::Hit {
                        id: *id,
                        score: *score,
                        title: r.get(0)?,
                        path: r.get(1)?,
                        kind: "semantic".into(),
                        snippet: body.chars().take(200).collect(),
                    })
                },
            )
            .map_err(ApiError::internal)?;
        hits.push(hit);
    }
    if meta.search_mode == "hybrid" {
        let scores: BTreeMap<_, _> = crate::semantic::rrf(&keyword_order, &semantic.ranked)
            .into_iter()
            .collect();
        for hit in &mut hits {
            hit.score = scores.get(&hit.id).copied().unwrap_or_default();
        }
    }
    let modified_times: BTreeMap<_, _> =
        if matches!(input.time_sort, crate::SearchTimeSort::Default) {
            BTreeMap::new()
        } else {
            hits.iter()
                .map(|hit| (hit.id, file_modified(&hit.path)))
                .collect()
        };
    hits.sort_by(|a, b| {
        let base = (a.kind != "filename")
            .cmp(&(b.kind != "filename"))
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| (&a.title, &a.path).cmp(&(&b.title, &b.path)));
        match input.time_sort {
            crate::SearchTimeSort::Default => base,
            crate::SearchTimeSort::Newest => modified_times
                .get(&b.id)
                .cmp(&modified_times.get(&a.id))
                .then(base),
            crate::SearchTimeSort::Oldest => match (modified_times[&a.id], modified_times[&b.id]) {
                (Some(a), Some(b)) => a.cmp(&b).then(base),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => base,
            },
        }
    });
    if let Some(limit) = input.limit {
        hits.truncate(limit);
    }
    Ok(Json(
        serde_json::json!({"hits": hits,"search_mode": meta.search_mode,"semantic_status": meta.semantic_status,"semantic_coverage":meta.semantic_coverage}),
    ))
}

pub(super) async fn read(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    query: Result<Query<ReadQuery>, QueryRejection>,
) -> ApiResult<AgentDocument> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Read,
        |app, policy| {
            let Query(query) = query.map_err(|_| ApiError::bad("读取参数无效"))?;
            let offset = query.offset.unwrap_or(1);
            let limit = query.limit.unwrap_or(200);
            let column = query.column.unwrap_or(1);
            if offset == 0 || limit == 0 || limit > 500 || column == 0 {
                return Err(ApiError::bad("读取参数无效"));
            }
            let (document, credentials, masked) = scoped_document(app, &policy, id, "read")?;
            let (body, page, truncated) = page_body(&document.body, offset, limit, column);
            let page = Some(page);
            let images = read_images(
                app,
                &policy,
                &document.path,
                &document.body,
                &body,
                offset,
                column,
                query.image_text,
            )?;
            let (image, image_info) = read_image(
                app,
                id,
                &document.path,
                masked,
                query.include_image,
                offset,
                column,
            )?;
            let (note_id, note_version) = if !truncated && !masked {
                credentials.map_or((None, None), |(id, version)| (Some(id), Some(version)))
            } else {
                (None, None)
            };
            let annotations = if query.annotations_offset.is_some() || (offset == 1 && column == 1)
            {
                let mut protection = crate::privacy::Protection::load(&app.db)?;
                let page = annotations::page(
                    &document.path,
                    &document.body,
                    query.annotations_offset.unwrap_or(0),
                    &mut protection,
                )?;
                protection.record(&app.db, "read")?;
                Some(page)
            } else {
                None
            };
            Ok(AgentDocument {
                processing: document.processing,
                annotations,
                title: document.title,
                body,
                revision: document.revision,
                truncated,
                note_id,
                note_version,
                page,
                images,
                image,
                image_info,
                _meta: response_meta(),
            })
        },
    )
}

fn read_image(
    app: &App,
    id: i64,
    path: &str,
    masked: bool,
    requested: bool,
    offset: usize,
    column: usize,
) -> Result<(Option<crate::agent_image::EncodedImage>, Option<ImageInfo>), ApiError> {
    let path = std::path::Path::new(path);
    if !matches!(
        crate::extraction::Format::detect(path),
        Some(crate::extraction::Format::Image)
    ) {
        return Ok((None, None));
    }
    let info = |status, message| ImageInfo {
        status,
        width: None,
        height: None,
        format: None,
        message,
    };
    if masked {
        return Ok((
            None,
            Some(info("sensitive", "识别内容包含受保护信息，无法返回图片")),
        ));
    }
    let (state, hash): (String, String) = app
        .db
        .query_row(
            "SELECT state,source_hash FROM documents WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(ApiError::internal)?;
    if state != "ready" {
        return Ok((None, Some(info("unavailable", "图片识别尚未完成或不可用"))));
    }
    if path.canonicalize().ok().as_deref() != Some(path) {
        return Ok((None, Some(info("unavailable", "无法安全读取图片"))));
    }
    let bytes = match crate::read_limited(path) {
        Ok(Some(bytes)) => bytes,
        _ => return Ok((None, Some(info("unavailable", "无法安全读取图片")))),
    };
    if crate::digest(&bytes) != hash {
        return Ok((None, Some(info("stale", "图片已变化，请等待重新识别"))));
    }
    let first = offset == 1 && column == 1;
    let prepared = match crate::agent_image::prepare(&bytes, requested && first) {
        Ok(value) => value,
        Err(()) => {
            return Ok((
                None,
                Some(info("unavailable", "图片格式无效或超出处理限制")),
            ))
        }
    };
    let (status, message) = if !requested {
        ("not_requested", "传入 include_image=true 可查看图片")
    } else if !first {
        ("not_first_page", "仅在首页返回图片")
    } else {
        ("included", "图片已附带")
    };
    Ok((
        prepared.image,
        Some(ImageInfo {
            status,
            width: Some(prepared.width),
            height: Some(prepared.height),
            format: Some(prepared.format),
            message,
        }),
    ))
}

fn image_destination(input: &str) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    let angled = bytes.first() == Some(&b'<');
    let mut pos = usize::from(angled);
    let mut destination = Vec::new();
    let mut depth = 0usize;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if byte == b'\\' {
            let next = *bytes.get(pos + 1)?;
            if !next.is_ascii_punctuation() && next != b' ' {
                return None;
            }
            destination.push(next);
            pos += 2;
        } else if byte == b'%' {
            let high = (*bytes.get(pos + 1)? as char).to_digit(16)?;
            let low = (*bytes.get(pos + 2)? as char).to_digit(16)?;
            destination.push((high * 16 + low) as u8);
            pos += 3;
        } else if angled && byte == b'>' {
            pos += 1;
            break;
        } else if angled && (byte == b'<' || byte == b'\n' || byte == b'\r') {
            return None;
        } else if !angled && byte == b'(' {
            depth += 1;
            if depth > 32 {
                return None;
            }
            destination.push(byte);
            pos += 1;
        } else if !angled && byte == b')' && depth > 0 {
            depth -= 1;
            destination.push(byte);
            pos += 1;
        } else if !angled && (byte == b')' || byte.is_ascii_whitespace()) {
            break;
        } else {
            destination.push(byte);
            pos += 1;
        }
    }
    if (angled && (pos == 0 || bytes.get(pos - 1) != Some(&b'>'))) || depth != 0 {
        return None;
    }
    let before_space = pos;
    while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b')') {
        if pos == before_space {
            return None;
        }
        let delimiter = *bytes.get(pos)?;
        let close = match delimiter {
            b'\'' | b'"' => delimiter,
            b'(' => b')',
            _ => return None,
        };
        pos += 1;
        loop {
            match *bytes.get(pos)? {
                b'\r' | b'\n' => return None,
                b'\\' => pos += 2,
                byte if byte == close => {
                    pos += 1;
                    break;
                }
                _ => pos += 1,
            }
        }
        while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b')') {
            return None;
        }
    }
    let destination = String::from_utf8(destination).ok()?;
    if destination.is_empty()
        || destination.starts_with('/')
        || destination.contains([':', '\\', '#', '?'])
        || destination.chars().any(char::is_control)
    {
        return None;
    }
    Some((destination, pos + 1))
}

fn reference_label(label: &str) -> String {
    let mut decoded = String::new();
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(|c| c.is_ascii_punctuation()) {
            decoded.push(chars.next().unwrap());
        } else {
            decoded.push(ch);
        }
    }
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn reference_definitions(source: &str) -> std::collections::HashMap<String, Option<String>> {
    let mut definitions = std::collections::HashMap::new();
    let mut fence: Option<(char, usize)> = None;
    let mut inline_code: Option<usize> = None;
    for line in source.lines() {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let marker = trimmed.chars().next();
        let width = marker
            .map(|c| trimmed.chars().take_while(|v| *v == c).count())
            .unwrap_or(0);
        if let Some((open, count)) = fence {
            if indent <= 3
                && marker == Some(open)
                && width >= count
                && trimmed[width..].trim().is_empty()
            {
                fence = None;
            }
            continue;
        }
        if inline_code.is_none() && indent <= 3 && matches!(marker, Some('`' | '~')) && width >= 3 {
            fence = Some((marker.unwrap(), width));
            continue;
        }
        if inline_code.is_none() && indent <= 3 && !trimmed.starts_with('\t') {
            if let Some(rest) = trimmed.strip_prefix('[') {
                if let Some(end) = closing_bracket(rest) {
                    if let Some(destination) = rest[end + 1..].strip_prefix(':') {
                        let label = reference_label(&rest[..end]);
                        if !label.is_empty() {
                            let input = format!("{})", destination.trim());
                            let parsed = image_destination(&input)
                                .filter(|(_, length)| *length == input.len())
                                .map(|(path, _)| path);
                            definitions.entry(label).or_insert(parsed);
                        }
                        continue;
                    }
                }
            }
        }
        let bytes = line.as_bytes();
        let mut cursor = 0;
        while cursor < bytes.len() {
            if bytes[cursor] == b'\\' {
                cursor = (cursor + 2).min(bytes.len());
                continue;
            }
            if bytes[cursor] != b'`' {
                cursor += 1;
                continue;
            }
            let start = cursor;
            while cursor < bytes.len() && bytes[cursor] == b'`' {
                cursor += 1;
            }
            let run = cursor - start;
            match inline_code {
                None => inline_code = Some(run),
                Some(open) if open == run => inline_code = None,
                _ => {}
            }
        }
    }
    definitions
}

fn closing_bracket(input: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == ']' {
            return Some(index);
        } else if ch == '[' || ch == '\n' || ch == '\r' {
            return None;
        }
    }
    None
}

fn read_images(
    app: &App,
    policy: &Policy,
    source_path: &str,
    source: &str,
    returned: &str,
    offset: usize,
    column: usize,
    image_text: ImageText,
) -> Result<Vec<ReadImage>, ApiError> {
    use rusqlite::OptionalExtension;
    use std::path::Path;
    use std::sync::OnceLock;
    static IMAGE: OnceLock<regex::Regex> = OnceLock::new();
    let path = Path::new(source_path);
    if !path
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("md") || x.eq_ignore_ascii_case("mdx"))
    {
        return Ok(Vec::new());
    }
    let Some(parent) = path.parent() else {
        return Ok(Vec::new());
    };
    let allowed = policy.document_ids(app, None)?;
    let regex = IMAGE.get_or_init(|| regex::Regex::new(r"!\[((?:\\.|[^\]\\\n])*)\]").unwrap());
    let definitions = reference_definitions(source);
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut query = app
        .db
        .prepare_cached("SELECT id,title,body,state FROM documents WHERE path=?")
        .map_err(ApiError::internal)?;
    let mut images = Vec::new();
    let mut budget = 20_000usize;
    let mut fence: Option<(char, usize)> = None;
    let mut inline_code: Option<usize> = None;
    let mut remaining = returned.chars().count();
    for (index, line) in source.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_start_matches(' ');
        let marker = trimmed.chars().next();
        let width = marker
            .map(|c| trimmed.chars().take_while(|v| *v == c).count())
            .unwrap_or(0);
        if let Some((open, count)) = fence {
            if line.len() - trimmed.len() <= 3
                && marker == Some(open)
                && width >= count
                && trimmed[width..].trim().is_empty()
            {
                fence = None;
            }
        } else if line.len() - trimmed.len() <= 3 && matches!(marker, Some('`' | '~')) && width >= 3
        {
            fence = Some((marker.unwrap(), width));
        } else {
            let definition_line = {
                let text = line.trim_start_matches(' ');
                inline_code.is_none()
                    && line.len() - text.len() <= 3
                    && text
                        .strip_prefix('[')
                        .and_then(closing_bracket)
                        .is_some_and(|end| text.as_bytes().get(end + 2) == Some(&b':'))
            };
            let mut code_ranges = Vec::new();
            let bytes = line.as_bytes();
            let mut cursor = 0;
            let mut range_start = inline_code.map(|_| 0);
            while !definition_line && cursor < bytes.len() {
                if bytes[cursor] == b'\\' {
                    cursor = (cursor + 2).min(bytes.len());
                    continue;
                }
                if bytes[cursor] != b'`' {
                    cursor += 1;
                    continue;
                }
                let run_start = cursor;
                while cursor < bytes.len() && bytes[cursor] == b'`' {
                    cursor += 1;
                }
                let width = cursor - run_start;
                match inline_code {
                    None => {
                        inline_code = Some(width);
                        range_start = Some(run_start);
                    }
                    Some(open) if open == width => {
                        code_ranges.push((range_start.unwrap_or(0), cursor));
                        inline_code = None;
                        range_start = None;
                    }
                    _ => {}
                }
            }
            if let Some(start) = range_start {
                code_ranges.push((start, line.len()));
            }
            let start = if index + 1 == offset { column - 1 } else { 0 };
            let line_len = line.chars().count();
            let end = (start + remaining).min(line_len);
            let slice: String = if index + 1 >= offset
                && remaining > 0
                && !definition_line
                && !line.starts_with("    ")
                && !line.starts_with('\t')
            {
                line.chars()
                    .skip(start)
                    .take(end.saturating_sub(start))
                    .collect()
            } else {
                String::new()
            };
            let byte_start = line
                .char_indices()
                .nth(start)
                .map_or(line.len(), |(i, _)| i);
            let mut consumed = 0;
            for captures in regex.captures_iter(&slice) {
                let whole = captures.get(0).unwrap();
                if whole.start() < consumed {
                    continue;
                }
                let absolute = byte_start + whole.start();
                if code_ranges
                    .iter()
                    .any(|(start, end)| (*start..*end).contains(&absolute))
                    || line[..absolute]
                        .chars()
                        .rev()
                        .take_while(|c| *c == '\\')
                        .count()
                        % 2
                        == 1
                {
                    continue;
                }
                let suffix = &slice[whole.end()..];
                let full_suffix = &line[byte_start + whole.end()..];
                let (reference, length) = if full_suffix.starts_with('(') {
                    let Some(value) = suffix.strip_prefix('(').and_then(image_destination) else {
                        continue;
                    };
                    (value.0, value.1 + 1)
                } else {
                    let (label, length) = if full_suffix.starts_with('[') {
                        let Some(rest) = suffix.strip_prefix('[') else {
                            continue;
                        };
                        let Some(end) = closing_bracket(rest) else {
                            continue;
                        };
                        let label = if end == 0 {
                            captures.get(1).unwrap().as_str()
                        } else {
                            &rest[..end]
                        };
                        (label, end + 2)
                    } else {
                        (captures.get(1).unwrap().as_str(), 0)
                    };
                    let Some(Some(reference)) = definitions.get(&reference_label(label)) else {
                        continue;
                    };
                    (reference.clone(), length)
                };
                consumed = whole.end() + length;
                let mut candidate = parent.to_path_buf();
                let mut valid = true;
                for component in Path::new(&reference).components() {
                    match component {
                        std::path::Component::Normal(name) => candidate.push(name),
                        std::path::Component::CurDir => {}
                        std::path::Component::ParentDir => {
                            if !candidate.pop() {
                                valid = false;
                                break;
                            }
                        }
                        _ => {
                            valid = false;
                            break;
                        }
                    }
                }
                if !valid
                    || !candidate
                        .extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| {
                            ["png", "jpg", "jpeg", "bmp", "webp"]
                                .iter()
                                .any(|ext| x.eq_ignore_ascii_case(ext))
                        })
                {
                    continue;
                }
                let Some(target) = candidate.to_str() else {
                    continue;
                };
                let row: Option<(i64, String, Option<String>, String)> = query
                    .query_row([target], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })
                    .optional()
                    .map_err(ApiError::internal)?;
                let Some((id, mut title, Some(mut text), state)) = row else {
                    continue;
                };
                if state != "ready" || !allowed.contains(&id) {
                    continue;
                }
                if candidate.canonicalize().ok().as_deref() != Some(candidate.as_path()) {
                    continue;
                }
                let mut visible_path = target.to_string();
                protection.mask_document(target, &mut String::new(), &mut visible_path);
                if visible_path != target {
                    continue;
                }
                protection.mask_document(target, &mut title, &mut text);
                let count = text.chars().count();
                let (text, char_count, truncated) = match image_text {
                    ImageText::None => (None, None, None),
                    ImageText::Abstract => (
                        Some(
                            text.chars()
                                .take(200)
                                .collect::<String>()
                                .replace(['\r', '\n'], " "),
                        ),
                        Some(count),
                        Some(count > 200),
                    ),
                    ImageText::Full if count <= 2000 && count <= budget => {
                        budget -= count;
                        (Some(text), Some(count), Some(false))
                    }
                    ImageText::Full => (
                        Some(
                            text.chars()
                                .take(200)
                                .collect::<String>()
                                .replace(['\r', '\n'], " "),
                        ),
                        Some(count),
                        Some(true),
                    ),
                };
                images.push(ReadImage {
                    line: index + 1,
                    doc_id: id,
                    title,
                    text,
                    char_count,
                    truncated,
                });
                if images.len() == 50 {
                    break;
                }
            }
        }
        if index + 1 >= offset {
            remaining = remaining.saturating_sub(
                line.chars().count().saturating_sub(if index + 1 == offset {
                    column - 1
                } else {
                    0
                }),
            );
        }
        if images.len() == 50 || (index + 1 >= offset && remaining == 0) {
            break;
        }
    }
    protection.record(&app.db, "read")?;
    Ok(images)
}

fn scoped_document(
    app: &App,
    policy: &Policy,
    id: i64,
    operation: &str,
) -> Result<(crate::Document, Option<(String, String)>, bool), ApiError> {
    if !policy.document_ids(app, None)?.contains(&id) {
        return Err(ApiError::missing("文件不存在"));
    }
    let mut document = read_document(app, id)?;
    let credentials = if std::path::Path::new(&document.path)
        .starts_with(app.data_dir.join(crate::notes::DIRECTORY))
    {
        let note = crate::notes::note_at_path(app, &document.path)
            .ok_or_else(|| ApiError::missing("文件不存在"))?;
        if !libraries::allows_note_tags(&app.db, &policy.library_ids, &note.tags)? {
            return Err(ApiError::missing("文件不存在"));
        }
        document.body = note.body;
        Some((note.id, note.version))
    } else {
        None
    };
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let masked = protection.mask_document(&document.path, &mut document.title, &mut document.body);
    protection.record(&app.db, operation)?;
    Ok((document, credentials, masked))
}

#[derive(Deserialize)]
pub(super) struct OutlineInput {
    doc_ids: Vec<i64>,
}
#[derive(Serialize)]
struct Heading {
    line: usize,
    end_line: usize,
    depth: usize,
    title: String,
}
#[derive(Serialize)]
struct OutlineDocument {
    doc_id: i64,
    title: String,
    total_lines: usize,
    has_outline: bool,
    headings: Vec<Heading>,
    truncated: bool,
}
#[derive(Serialize)]
pub(super) struct Outlines {
    documents: Vec<OutlineDocument>,
}

pub(super) async fn outline(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<OutlineInput>, JsonRejection>,
) -> ApiResult<Outlines> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Outline,
        |app, policy| {
            let Json(input) = input.map_err(|_| ApiError::bad("大纲参数无效"))?;
            if !(1..=10).contains(&input.doc_ids.len()) {
                return Err(ApiError::bad("大纲需要 1 至 10 个文档"));
            }
            let mut documents = Vec::new();
            for id in input.doc_ids {
                let (doc, _, _) = scoped_document(app, &policy, id, "outline")?;
                let total_lines = doc.body.split_inclusive('\n').count();
                let markdown = std::path::Path::new(&doc.path)
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| {
                        x.eq_ignore_ascii_case("md")
                            || x.eq_ignore_ascii_case("mdx")
                            || x.eq_ignore_ascii_case("markdown")
                    });
                let mut headings: Vec<Heading> = Vec::new();
                let mut open_headings: Vec<usize> = Vec::new();
                let mut title_budget = MAX_READ_CHARS;
                let mut fence: Option<(char, usize)> = None;
                let mut truncated = false;
                if markdown {
                    for (i, line) in doc.body.lines().enumerate() {
                        let trimmed = line.trim_start_matches(' ');
                        if line.len() - trimmed.len() > 3 {
                            continue;
                        }
                        let marker = trimmed.chars().next().unwrap_or(' ');
                        let run = trimmed.chars().take_while(|&c| c == marker).count();
                        if let Some((open, size)) = fence {
                            if marker == open && run >= size && trimmed[run..].trim().is_empty() {
                                fence = None;
                            }
                            continue;
                        }
                        if (marker == '`' || marker == '~') && run >= 3 {
                            fence = Some((marker, run));
                            continue;
                        }
                        if marker != '#'
                            || run > 6
                            || !trimmed[run..].starts_with(char::is_whitespace)
                        {
                            continue;
                        }
                        while let Some(&index) = open_headings.last() {
                            if headings[index].depth < run {
                                break;
                            }
                            headings[index].end_line = i;
                            open_headings.pop();
                        }
                        if headings.len() == 1000 || title_budget == 0 {
                            truncated = true;
                            continue;
                        }
                        let heading = trimmed[run..].trim();
                        let without_hashes = heading.trim_end_matches('#');
                        let heading = if without_hashes.ends_with(char::is_whitespace) {
                            without_hashes.trim_end()
                        } else {
                            heading
                        };
                        let mut characters = heading.chars();
                        let title: String =
                            characters.by_ref().take(500.min(title_budget)).collect();
                        truncated |= characters.next().is_some();
                        title_budget -= title.chars().count();
                        open_headings.push(headings.len());
                        headings.push(Heading {
                            line: i + 1,
                            end_line: total_lines,
                            depth: run,
                            title,
                        });
                    }
                }
                documents.push(OutlineDocument {
                    doc_id: id,
                    title: doc.title,
                    total_lines,
                    has_outline: !headings.is_empty(),
                    headings,
                    truncated,
                });
            }
            Ok(Outlines { documents })
        },
    )
}

#[derive(Deserialize)]
pub(super) struct GrepInput {
    doc_id: i64,
    pattern: String,
    context: Option<usize>,
    before: Option<usize>,
    after: Option<usize>,
    case_insensitive: Option<bool>,
    output_mode: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}
#[derive(Serialize)]
struct GrepLine {
    line: usize,
    text: String,
}
#[derive(Serialize)]
struct GrepMatch {
    line: usize,
    text: String,
    context: Vec<GrepLine>,
}
#[derive(Serialize)]
pub(super) struct GrepResult {
    total: usize,
    matches: Vec<GrepMatch>,
    next_offset: Option<usize>,
}
pub(super) async fn grep(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<GrepInput>, JsonRejection>,
) -> ApiResult<GrepResult> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Grep,
        |app, policy| {
            let Json(input) = input.map_err(|_| ApiError::bad("搜索参数无效"))?;
            let limit = input.limit.unwrap_or(20);
            let offset = input.offset.unwrap_or(0);
            let before = input.before.or(input.context).unwrap_or(3);
            let after = input.after.or(input.context).unwrap_or(3);
            if input.pattern.len() > 1024
                || input.pattern.is_empty()
                || limit == 0
                || limit > 100
                || before > 10
                || after > 10
                || !matches!(
                    input.output_mode.as_deref(),
                    None | Some("content") | Some("count")
                )
            {
                return Err(ApiError::bad("搜索参数无效"));
            }
            let regex = regex::RegexBuilder::new(&input.pattern)
                .case_insensitive(input.case_insensitive.unwrap_or(false))
                .size_limit(1_000_000)
                .build()
                .map_err(|_| ApiError::bad("正则表达式无效"))?;
            let (doc, _, _) = scoped_document(app, &policy, input.doc_id, "grep")?;
            let lines: Vec<&str> = doc.body.lines().collect();
            let found: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter_map(|(i, text)| regex.is_match(text).then_some(i))
                .collect();
            let total = found.len();
            let count_only = input.output_mode.as_deref() == Some("count");
            let mut budget = MAX_READ_CHARS;
            let mut matches = Vec::new();
            let mut consumed = 0;
            if !count_only {
                for &i in found.iter().skip(offset).take(limit) {
                    let clipped = |s: &str| s.chars().take(500).collect::<String>();
                    let text = clipped(lines[i]);
                    let context: Vec<GrepLine> = (i.saturating_sub(before)
                        ..(i + after + 1).min(lines.len()))
                        .filter(|&j| j != i)
                        .map(|j| GrepLine {
                            line: j + 1,
                            text: clipped(lines[j]),
                        })
                        .collect();
                    let size = text.chars().count()
                        + context
                            .iter()
                            .map(|x| x.text.chars().count())
                            .sum::<usize>();
                    if size > budget && !matches.is_empty() {
                        break;
                    }
                    budget = budget.saturating_sub(size);
                    matches.push(GrepMatch {
                        line: i + 1,
                        text,
                        context,
                    });
                    consumed += 1;
                }
            }
            let next_offset = if !count_only && offset.saturating_add(consumed) < total {
                Some(offset + consumed)
            } else {
                None
            };
            Ok(GrepResult {
                total,
                matches,
                next_offset,
            })
        },
    )
}

#[derive(Serialize)]
struct AgentLibrary {
    id: i64,
    name: String,
    slug: String,
    description: String,
    count: usize,
}
#[derive(Serialize)]
pub(super) struct AgentLibraries {
    libraries: Vec<AgentLibrary>,
}
pub(super) async fn list_libraries(
    State(state): State<Shared>,
    headers: HeaderMap,
) -> ApiResult<AgentLibraries> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Libraries,
        |app, policy| {
            let mut protection = crate::privacy::Protection::load(&app.db)?;
            let mut libraries = Vec::new();
            for id in policy.library_ids {
                if let Some((mut name, mut slug, mut description)) =
                    libraries::agent_metadata(&app.db, id)?
                {
                    protection.mask_document("", &mut name, &mut description);
                    protection.mask_document("", &mut slug, &mut String::new());
                    libraries.push(AgentLibrary {
                        id,
                        name,
                        slug,
                        description,
                        count: libraries::document_ids(app, id)?.len(),
                    });
                }
            }
            protection.record(&app.db, "libraries")?;
            Ok(AgentLibraries { libraries })
        },
    )
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum NoteSave {
    Create {
        content: String,
        #[serde(default)]
        tags: Vec<String>,
    },
    Edit {
        content: String,
        note_id: String,
        base_version: String,
        #[serde(default)]
        tags: Vec<String>,
    },
}

#[derive(Serialize)]
pub(super) struct SavedNote {
    note_id: String,
    version: String,
    content: String,
    doc_id: Option<i64>,
}

fn note_content(mut content: String, tags: Vec<String>) -> Result<String, ApiError> {
    let invalid = || {
        ApiError(
            StatusCode::BAD_REQUEST,
            "NOTE_INVALID_INPUT".into(),
            "笔记正文或标签格式不受支持".into(),
        )
    };
    if content.trim().is_empty() || tags.len() > 50 {
        return Err(invalid());
    }
    for tag in tags {
        if tag.is_empty()
            || tag.chars().count() > 64
            || tag.chars().all(char::is_numeric)
            || !tag
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
        {
            return Err(invalid());
        }
        if !crate::notes::tags(&content).contains(&tag) {
            content.push_str(&format!("\n#{tag}"));
        }
    }
    if !supported_note_markdown(&content) {
        return Err(invalid());
    }
    Ok(content)
}

fn supported_note_markdown(content: &str) -> bool {
    use std::sync::OnceLock;
    static BLOCKS: OnceLock<regex::Regex> = OnceLock::new();
    static INLINE: OnceLock<regex::Regex> = OnceLock::new();
    static ITALIC: OnceLock<regex::Regex> = OnceLock::new();
    static STRONG: OnceLock<regex::Regex> = OnceLock::new();
    static STAR_ITALIC: OnceLock<regex::Regex> = OnceLock::new();
    static LIST_QUOTE: OnceLock<regex::Regex> = OnceLock::new();
    let mut visible = String::with_capacity(content.len());
    let mut chars = content.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(|c| c.is_ascii_punctuation()) {
            chars.next();
            visible.push('\u{fffc}');
        } else {
            visible.push(ch);
        }
    }
    let blocks = BLOCKS.get_or_init(|| regex::Regex::new(
        r"(?m)^ {0,3}(?:#{1,6}(?:\s|$)|>|`{3,}|~{3,}|(?:[-+*]|\d+[.)])\s+\[[ xX]\](?:\s|$)|\[[^\]\n]+\]:\s*\S|(?:[-*_]\s*){3,}$|\+\+\+\s*$)|(?m)^ {0,3}(?:=+|-+)\s*$"
    ).expect("valid note block pattern"));
    let inline = INLINE.get_or_init(|| {
        regex::Regex::new(r"`|!?\[[^\]\n]*\]\s*(?:\(|\[)|</?[a-zA-Z][a-zA-Z0-9-]*(?:\s[^>]*)?/?>|<!--|<\?|<![A-Z]|\x3c[a-zA-Z][a-zA-Z0-9+.-]{1,31}:[^\s<>]*>|<[^\s<>@]+@[^\s<>@]+>|(?:\*{3,}|_{3,})")
            .expect("valid note inline pattern")
    });
    let italic = ITALIC.get_or_init(|| regex::Regex::new(
        r"(?:^|[^\p{L}\p{N}_*])(?:\*[^\s*][^*\n]*[^\s*]\*|\*[^\s*]\*|_[^\s_][^_\n]*[^\s_]_|_[^\s_]_)(?:$|[^\p{L}\p{N}_*])"
    ).expect("valid note emphasis pattern"));
    let strong =
        STRONG.get_or_init(|| regex::Regex::new(r"\*\*[^*\n]+\*\*").expect("valid strong pattern"));
    let star_italic = STAR_ITALIC.get_or_init(|| {
        regex::Regex::new(r"\*[^\s*](?:[^*\n]*[^\s*])?\*").expect("valid star emphasis pattern")
    });
    let list_quote = LIST_QUOTE.get_or_init(|| {
        regex::Regex::new(r"^\s*(?:[-+*]|\d+[.)])\s+>").expect("valid list quote pattern")
    });
    let without_strong = strong.replace_all(&visible, "\u{fffc}");
    if blocks.is_match(&visible)
        || inline.is_match(&visible)
        || italic.is_match(&visible)
        || star_italic.is_match(&without_strong)
        || visible.lines().any(|line| list_quote.is_match(line))
    {
        return false;
    }
    let mut previous = "";
    for line in visible.lines() {
        let trimmed = line.trim();
        if (line.starts_with("    ") || line.starts_with('\t'))
            && previous.is_empty()
            && !trimmed.is_empty()
        {
            return false;
        }
        if trimmed.contains('|') && !previous.is_empty() && previous.contains('|') {
            let cells: Vec<_> = trimmed
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            if !cells.is_empty()
                && cells.iter().all(|cell| {
                    let dashes = cell.trim_matches(':');
                    dashes.len() >= 3 && dashes.chars().all(|ch| ch == '-')
                })
            {
                return false;
            }
        }
        previous = trimmed;
    }
    true
}

fn safe_note_body(app: &App, note: &crate::notes::Note) -> Result<bool, ApiError> {
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut title = String::new();
    let mut masked = note.body.clone();
    protection.mask_document(&note.path.to_string_lossy(), &mut title, &mut masked);
    Ok(masked == note.body && note.body.chars().count() <= MAX_READ_CHARS)
}

pub(super) async fn save_note(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<NoteSave>, JsonRejection>,
) -> ApiResult<SavedNote> {
    use rusqlite::OptionalExtension;
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::NoteSave,
        |app, policy| {
            if !policy.notes_write_enabled {
                return Err(forbidden("Agent 笔记写入已关闭"));
            }
            let Json(input) = input.map_err(|_| ApiError::bad("笔记参数无效"))?;
            let (content, existing) = match input {
                NoteSave::Create { content, tags } => (note_content(content, tags)?, None),
                NoteSave::Edit {
                    content,
                    tags,
                    note_id,
                    base_version,
                } => {
                    let note = crate::notes::get_note(app, &note_id)
                        .map_err(|_| ApiError::missing("笔记不存在"))?;
                    if !libraries::allows_note_tags(&app.db, &policy.library_ids, &note.tags)? {
                        return Err(ApiError::missing("笔记不存在"));
                    }
                    if !safe_note_body(app, &note)? {
                        return Err(forbidden("笔记正文无法完整安全读取，不能由 Agent 编辑"));
                    }
                    if note.version != base_version {
                        return Err(ApiError(
                            StatusCode::CONFLICT,
                            "NOTE_VERSION_CONFLICT".into(),
                            note.version,
                        ));
                    }
                    (note_content(content, tags)?, Some((note_id, base_version)))
                }
            };
            if !libraries::allows_note_tags(
                &app.db,
                &policy.library_ids,
                &crate::notes::tags(&content),
            )? {
                return Err(forbidden("笔记不在授权范围内"));
            }
            // A save response contains the complete body, so apply the same privacy boundary as read.
            let mut protection = crate::privacy::Protection::load(&app.db)?;
            let mut title = String::new();
            let mut masked = content.clone();
            protection.mask_document("", &mut title, &mut masked);
            if masked != content || content.chars().count() > MAX_READ_CHARS {
                return Err(forbidden("笔记正文无法完整安全返回"));
            }
            let note = if let Some((id, version)) = existing {
                match crate::notes::update_note(app, &id, content, &version, "agent") {
                    Ok(note) => note,
                    Err(error) if error.0 == StatusCode::CONFLICT => {
                        let current = crate::notes::get_note(app, &id)
                            .map_err(|_| ApiError::missing("笔记不存在"))?;
                        if !libraries::allows_note_tags(
                            &app.db,
                            &policy.library_ids,
                            &current.tags,
                        )? || !safe_note_body(app, &current)?
                        {
                            return Err(ApiError::missing("笔记不存在"));
                        }
                        return Err(ApiError(
                            StatusCode::CONFLICT,
                            "NOTE_VERSION_CONFLICT".into(),
                            current.version,
                        ));
                    }
                    Err(error) => return Err(error),
                }
            } else {
                crate::notes::create_note(app, content, "agent")?
            };
            let doc_id = app
                .db
                .query_row(
                    "SELECT id FROM documents WHERE path=?",
                    [note.path.to_string_lossy().as_ref()],
                    |row| row.get(0),
                )
                .optional()
                .unwrap_or(None);
            Ok(SavedNote {
                note_id: note.id,
                version: note.version,
                content: note.body,
                doc_id,
            })
        },
    )
}

#[cfg(test)]
mod note_tests {
    use super::*;

    #[test]
    fn relative_folder_paths_reject_escape_and_absolute_syntax() {
        assert!(valid_relative(""));
        assert!(valid_relative("资料/项目"));
        for path in [
            "../秘密",
            "/etc",
            "a/../b",
            "a//b",
            "C:/Users",
            "a\\b",
            "a/*",
        ] {
            assert!(!valid_relative(path), "{path}");
        }
    }

    #[test]
    fn reference_definitions_respect_code_and_first_definition() {
        let source = "[ A   Label ]: <images/first%20one.png> \"title\"\n[a label]: second.png\n```md\n[hidden]: hidden.png\n```\n    [indented]: hidden.png\n`open\n[inline]: hidden.png\nclose`\n[remote]: https://example.com/image.png\n[remote]: local.png\n";
        let definitions = reference_definitions(source);
        assert_eq!(
            definitions.get(&reference_label("a label")),
            Some(&Some("images/first one.png".into()))
        );
        assert!(!definitions.contains_key("hidden"));
        assert!(!definitions.contains_key("indented"));
        assert!(!definitions.contains_key("inline"));
        assert_eq!(definitions.get("remote"), Some(&None));
    }

    #[test]
    fn image_destinations_decode_paths_and_reject_invalid_inputs() {
        for (input, expected) in [
            ("<../card image.png>)", "../card image.png"),
            ("%E5%9B%BE%20%E7%89%87.png)", "图 片.png"),
            (r"foo\(one\).png)", "foo(one).png"),
            (r"foo\ bar.png)", "foo bar.png"),
            ("foo(one(two)).png \"title\")", "foo(one(two)).png"),
            ("foo%2520.png)", "foo%20.png"),
        ] {
            assert_eq!(
                image_destination(input)
                    .as_ref()
                    .map(|(path, _)| path.as_str()),
                Some(expected),
                "{input}"
            );
        }
        for input in [
            "<unterminated.png)",
            "file%2.png)",
            "file%GG.png)",
            "file%00.png)",
            "%FF.png)",
            "%2Fetc%2Fimage.png)",
            "https%3A%2F%2Fexample.invalid%2Fa.png)",
            "img.png metadata)",
            "img.png \"unfinished)",
            "img.png",
        ] {
            assert_eq!(image_destination(input), None, "{input}");
        }
    }

    #[test]
    fn pages_preserve_delimiters_and_resume_long_unicode_lines() {
        let input = format!("第一行\r\n{}\n末行", "中".repeat(16_001));
        let (first, page, partial) = page_body(&input, 1, 2, 1);
        assert!(partial);
        assert_eq!(first.chars().count(), MAX_READ_CHARS);
        let (second, page2, partial2) = page_body(
            &input,
            page.next_offset.unwrap(),
            2,
            page.next_column.unwrap(),
        );
        assert!(partial2);
        assert_eq!(format!("{first}{second}"), input);
        assert_eq!(page2.next_offset, None);
        assert_eq!(page.total_lines, 3);
        let (whole, _, partial) = page_body("一\r\n二\n", 1, 200, 1);
        assert_eq!(whole, "一\r\n二\n");
        assert!(!partial);
    }

    #[test]
    fn compatibility_logs_follow_recording_and_retention() {
        let mut db = Connection::open_in_memory().unwrap();
        register(&db).unwrap();
        crate::telemetry::register(&db).unwrap();
        db.execute("INSERT INTO agent_logs(at, operation, status) VALUES ('2000-01-01T00:00:00Z', 'read', 200)", []).unwrap();
        for _ in 0..501 {
            audit(&mut db, Operation::Read, StatusCode::OK).unwrap();
        }
        let count: i64 = db
            .query_row("SELECT count(*) FROM agent_logs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 501);
        db.execute("UPDATE activity_settings SET record_logs=0 WHERE id=1", [])
            .unwrap();
        audit(&mut db, Operation::Read, StatusCode::OK).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM agent_logs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 501);
    }

    #[test]
    fn default_read_page_stops_at_200_lines_and_resumes() {
        let body = (1..=201)
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        let (first, page, truncated) = page_body(&body, 1, 200, 1);
        assert!(truncated);
        assert_eq!(page.total_lines, 201);
        assert_eq!(page.next_offset, Some(201));
        assert_eq!(page.next_column, Some(1));
        assert!(first.ends_with("200\n"));
        let (last, next, _) = page_body(&body, 201, 200, 1);
        assert_eq!(last, "201\n");
        assert_eq!(next.next_offset, None);
    }

    #[test]
    fn note_tags_append_and_disallowed_markup_is_rejected() {
        let content = note_content(
            "正文 #阶段四/丙".into(),
            vec!["阶段四/丙".into(), "研究".into()],
        )
        .unwrap();
        assert_eq!(content, "正文 #阶段四/丙\n#研究");
        assert!(note_content("# 标题".into(), vec![]).is_err());
        assert!(note_content("[链接](https://example.com)".into(), vec![]).is_err());
        assert!(note_content("正文".into(), vec!["123".into()]).is_err());
    }

    #[test]
    fn note_format_accepts_supported_styles_and_rejects_unsupported_styles() {
        for text in [
            "普通文字，a_b 和 2*3",
            "**粗体** 和 ~~删除线~~",
            "- 清单\n1. 项目",
            r"\*字面\* 和 \`符号\`",
            "普通 | 文本",
            "1 < 2 > 0",
            "- 顶层\n    - 嵌套列表",
        ] {
            assert!(note_content(text.into(), vec![]).is_ok(), "{text}");
        }
        for text in [
            "*斜体*",
            "前*斜体*后",
            "    代码",
            "- > 引用",
            "_italic_",
            "***混合***",
            "# 标题",
            "标题\n===",
            "> 引用",
            "`代码`",
            "[链接](https://example.com)",
            "![图][ref]",
            "[ref]: https://example.com",
            "| a | b |\n| --- | --- |",
            "- [ ] 待办",
            "<b>HTML</b>",
            "<!-- HTML 注释 -->",
            "<user@example.invalid>",
        ] {
            assert!(note_content(text.into(), vec![]).is_err(), "{text}");
        }
    }
}

#[derive(Serialize)]
struct ProjectedDocument {
    doc_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    indexed: Option<bool>,
    title: String,
    format: String,
    doc_type: Option<ListDocType>,
    root_id: Option<i64>,
    path: Option<String>,
    snippet: Option<String>,
    #[serde(flatten)]
    note_metadata: Option<NoteListMetadata>,
    #[serde(flatten)]
    file_metadata: Option<FileListMetadata>,
    #[serde(skip)]
    source_path: String,
    #[serde(skip)]
    relative_file: Option<String>,
    #[serde(skip)]
    note_created_at: Option<String>,
    #[serde(skip)]
    modified_at: Option<SystemTime>,
}

#[derive(Serialize)]
struct FileListMetadata {
    word_count: Option<usize>,
    char_count: Option<usize>,
    total_lines: Option<usize>,
    has_outline: Option<bool>,
    modified_at: Option<u128>,
    keywords: Option<Vec<String>>,
    skip_reason: Option<String>,
}

#[derive(Serialize)]
struct ReadmePointer {
    doc_id: i64,
    title: String,
}

#[derive(Serialize)]
struct NoteListMetadata {
    tags: BTreeSet<String>,
    #[serde(flatten)]
    credentials: Option<NoteListCredentials>,
}

#[derive(Serialize)]
struct NoteListCredentials {
    note_id: String,
    version: String,
}

fn projection(
    app: &App,
    policy: &Policy,
    library_id: Option<i64>,
    requested_root: Option<i64>,
    audit_operation: Option<&str>,
) -> Result<Vec<ProjectedDocument>, ApiError> {
    let ids = policy.document_ids(app, library_id)?;
    let selected: Vec<i64> = policy
        .library_ids
        .iter()
        .copied()
        .filter(|id| library_id.is_none_or(|selected| selected == *id))
        .collect();
    let roots = libraries::granted_roots(&app.db, &selected)?;
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut query = app
        .db
        .prepare_cached("SELECT path,title FROM documents WHERE id=?")
        .map_err(ApiError::internal)?;
    let mut associated = app
        .db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM root_documents WHERE root_id=? AND document_id=?)",
        )
        .map_err(ApiError::internal)?;
    let mut documents = Vec::new();
    for id in ids {
        let (raw_path, mut title): (String, String) = query
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(ApiError::internal)?;
        let path = std::path::Path::new(&raw_path);
        let is_note = path.starts_with(app.data_dir.join(crate::notes::DIRECTORY));
        if is_note {
            let Some(note) = crate::notes::note_at_path(app, &raw_path) else {
                continue;
            };
            if !libraries::allows_note_tags(&app.db, &selected, &note.tags)? {
                continue;
            }
        }
        let format = if is_note {
            "note"
        } else {
            crate::extraction::Format::detect(path).map_or("unknown", |f| f.key())
        };
        let mut checked_path = raw_path.clone();
        protection.mask_document(&raw_path, &mut title, &mut checked_path);
        let (root_id, relative, relative_file) = if is_note || checked_path != raw_path {
            (None, None, None)
        } else {
            let mut best: Option<(i64, &str, usize)> = None;
            for (root_id, root) in &roots {
                if requested_root.is_some_and(|id| id != *root_id) {
                    continue;
                }
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                if !associated
                    .query_row(params![root_id, id], |row| row.get::<_, bool>(0))
                    .map_err(ApiError::internal)?
                {
                    continue;
                }
                let Some(relative) = relative.to_str() else {
                    continue;
                };
                let depth = std::path::Path::new(root).components().count();
                if best
                    .is_none_or(|(previous, _, d)| depth > d || (depth == d && *root_id < previous))
                {
                    best = Some((*root_id, relative, depth));
                }
            }
            if let Some((id, relative, _)) = best {
                let parent = std::path::Path::new(relative)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("");
                if valid_relative(parent) {
                    (
                        Some(id),
                        Some(parent.to_string()),
                        Some(relative.to_string()),
                    )
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            }
        };
        documents.push(ProjectedDocument {
            doc_id: Some(id),
            indexed: None,
            title,
            format: format.into(),
            doc_type: (!is_note).then(|| ListDocType::detect(path)).flatten(),
            root_id,
            path: relative,
            snippet: None,
            note_metadata: None,
            file_metadata: None,
            source_path: raw_path,
            relative_file,
            note_created_at: None,
            modified_at: None,
        });
    }
    if let Some(operation) = audit_operation {
        protection.record(&app.db, operation)?;
    }
    documents.sort_by_key(|doc| doc.doc_id);
    Ok(documents)
}

fn live_notes_projection(
    app: &App,
    policy: &Policy,
    library_id: Option<i64>,
    snippet: bool,
    audit_operation: Option<&str>,
) -> Result<Vec<ProjectedDocument>, ApiError> {
    use rusqlite::OptionalExtension;
    if library_id.is_some_and(|id| !policy.library_ids.contains(&id)) {
        return Err(forbidden("知识库不在授权范围内"));
    }
    let selected: Vec<i64> = policy
        .library_ids
        .iter()
        .copied()
        .filter(|id| library_id.is_none_or(|selected| selected == *id))
        .collect();
    let mut protection = crate::privacy::Protection::load(&app.db)?;
    let mut query = app
        .db
        .prepare_cached("SELECT d.id, d.title, d.body, d.state FROM documents d JOIN root_documents rd ON rd.document_id=d.id WHERE d.path=? AND rd.root_id=?")
        .map_err(ApiError::internal)?;
    let mut documents = Vec::new();
    for mut note in crate::notes::unique_notes(&app.data_dir.join(crate::notes::DIRECTORY))
        .map_err(ApiError::internal)?
    {
        if !libraries::allows_note_tags(&app.db, &selected, &note.tags)? {
            continue;
        }
        let Some(raw_path) = note.path.to_str().map(str::to_owned) else {
            continue;
        };
        let indexed: Option<(i64, String, Option<String>, String)> = query
            .query_row(params![raw_path, crate::notes::ROOT_ID], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()
            .map_err(ApiError::internal)?;
        let doc_id = indexed.as_ref().and_then(|(id, _, body, state)| {
            (state == "ready" && body.as_deref() == Some(note.body.as_str())).then_some(*id)
        });
        let mut title = indexed
            .as_ref()
            .map(|(_, title, _, _)| title.clone())
            .unwrap_or_else(|| {
                note.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        let mut tags: BTreeSet<_> = note.tags.iter().map(|tag| normalize_tag(tag)).collect();
        let body_masked = protection.mask_document(&raw_path, &mut title, &mut note.body);
        if body_masked {
            let visible: BTreeSet<_> = crate::notes::tags(&note.body)
                .iter()
                .map(|tag| normalize_tag(tag))
                .collect();
            tags.retain(|tag| visible.contains(tag));
        }
        let credentials = (policy.notes_write_enabled
            && !body_masked
            && note.body.chars().count() <= MAX_READ_CHARS)
            .then_some(NoteListCredentials {
                note_id: note.id,
                version: note.version,
            });
        documents.push(ProjectedDocument {
            doc_id,
            indexed: Some(doc_id.is_some()),
            title,
            format: "note".into(),
            doc_type: None,
            root_id: None,
            path: None,
            snippet: snippet.then(|| note.body.chars().take(200).collect()),
            note_metadata: Some(NoteListMetadata { tags, credentials }),
            file_metadata: None,
            source_path: raw_path,
            relative_file: None,
            note_created_at: Some(note.created_at),
            modified_at: None,
        });
    }
    if let Some(operation) = audit_operation {
        protection.record(&app.db, operation)?;
    }
    Ok(documents)
}

fn valid_relative(path: &str) -> bool {
    if path.len() > 4096
        || path.contains('\\')
        || path.contains(':')
        || path.contains(['*', '?', '\0'])
    {
        return false;
    }
    path.is_empty()
        || (!path.starts_with('/')
            && path
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."))
}

#[derive(Deserialize)]
pub(super) struct ListInput {
    scope: String,
    library_id: Option<i64>,
    root_id: Option<i64>,
    path: Option<String>,
    format: Option<String>,
    doc_types: Option<Vec<ListDocType>>,
    tags: Option<Vec<String>>,
    modified_after: Option<String>,
    modified_before: Option<String>,
    snippet: Option<bool>,
    #[serde(rename = "output_format")]
    _output_format: Option<ListOutputFormat>,
    #[serde(default)]
    sort: ListSort,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ListOutputFormat {
    Json,
    Markdown,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ListDocType {
    Pdf,
    Docx,
    Doc,
    Pptx,
    Xlsx,
    Csv,
    Epub,
    Rtf,
    Md,
    Txt,
    Html,
    Image,
    Audio,
    Video,
}

impl ListDocType {
    pub(super) fn detect(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            "doc" => Some(Self::Doc),
            "pptx" => Some(Self::Pptx),
            "xlsx" => Some(Self::Xlsx),
            "csv" => Some(Self::Csv),
            "epub" => Some(Self::Epub),
            "rtf" => Some(Self::Rtf),
            "md" | "mdx" => Some(Self::Md),
            "txt" => Some(Self::Txt),
            "html" | "htm" => Some(Self::Html),
            "png" | "jpg" | "jpeg" | "bmp" | "webp" => Some(Self::Image),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ListSort {
    #[default]
    Recent,
    Oldest,
    Name,
}

impl ListSort {
    fn apply(self, docs: &mut [ProjectedDocument], notes: bool) {
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        enum Key {
            Name(String),
            RecentNote(Option<Reverse<String>>),
            OldestNote(Option<String>),
            RecentFile(Option<Reverse<SystemTime>>),
            OldestFile(Option<SystemTime>),
        }

        docs.sort_by_cached_key(|doc| {
            let (missing, key) = match (self, notes) {
                (Self::Name, _) => (false, Key::Name(doc.title.to_lowercase())),
                (Self::Recent, true) => (
                    doc.note_created_at.is_none(),
                    Key::RecentNote(doc.note_created_at.clone().map(Reverse)),
                ),
                (Self::Oldest, true) => (
                    doc.note_created_at.is_none(),
                    Key::OldestNote(doc.note_created_at.clone()),
                ),
                (sort, false) => {
                    let date = doc.modified_at;
                    let key = match sort {
                        Self::Recent => Key::RecentFile(date.map(Reverse)),
                        _ => Key::OldestFile(date),
                    };
                    (date.is_none(), key)
                }
            };
            (
                missing,
                key,
                doc.relative_file.clone(),
                if notes { None } else { doc.doc_id },
                notes.then(|| doc.source_path.clone()),
            )
        });
    }
}

fn normalize_tag(tag: &str) -> String {
    tag.trim_start_matches('#').to_ascii_lowercase()
}

pub(super) fn parse_list_date(value: &str) -> Result<OffsetDateTime, ApiError> {
    let date_format = format_description!("[year]-[month]-[day]");
    if value.len() == 10 {
        return Date::parse(value, &date_format)
            .map(|date| date.midnight().assume_utc())
            .map_err(|_| ApiError::bad("时间无效"));
    }
    OffsetDateTime::parse(value, &Rfc3339).map_err(|_| ApiError::bad("时间无效"))
}

pub(super) fn file_modified(path: &str) -> Option<SystemTime> {
    let path = std::path::Path::new(path);
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || path.canonicalize().ok()? != path {
        return None;
    }
    metadata.modified().ok()
}

pub(super) fn markdown_has_outline(path: &str, body: &str) -> bool {
    let markdown = std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["md", "mdx", "markdown"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        });
    if !markdown {
        return false;
    }
    let mut fence: Option<(char, usize)> = None;
    for line in body.lines() {
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            continue;
        }
        let marker = trimmed.chars().next().unwrap_or(' ');
        let run = trimmed.chars().take_while(|&c| c == marker).count();
        if let Some((open, size)) = fence {
            if marker == open && run >= size && trimmed[run..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if (marker == '`' || marker == '~') && run >= 3 {
            fence = Some((marker, run));
            continue;
        }
        if marker == '#' && run <= 6 && trimmed[run..].starts_with(char::is_whitespace) {
            return true;
        }
    }
    false
}

#[derive(Serialize)]
pub(super) struct ListResult {
    items: Vec<ProjectedDocument>,
    total: usize,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    readme: Option<ReadmePointer>,
}
pub(super) async fn list(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<ListInput>, JsonRejection>,
) -> ApiResult<ListResult> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::List,
        |app, policy| {
            let Json(input) = input.map_err(|_| ApiError::bad("列表参数无效"))?;
            let limit = input.limit.unwrap_or(50);
            let with_snippet = input.snippet.unwrap_or(input.scope == "notes");
            if limit == 0
                || limit > 200
                || (with_snippet && limit > 50)
                || !matches!(input.scope.as_str(), "folder" | "library" | "notes")
                || (input.scope == "library" && input.library_id.is_none())
                || (input.path.is_some() && input.root_id.is_none())
                || (input.scope == "notes" && input.root_id.is_some())
                || (input.scope == "notes" && input.doc_types.is_some())
                || (input.scope == "notes"
                    && (input.modified_after.is_some() || input.modified_before.is_some()))
                || (input.scope != "notes" && input.tags.is_some())
                || input.root_id.is_some_and(|id| id <= 0)
                || input.path.as_deref().is_some_and(|p| !valid_relative(p))
            {
                return Err(ApiError::bad("列表参数无效"));
            }
            let after = input
                .modified_after
                .as_deref()
                .map(parse_list_date)
                .transpose()?;
            let before = input
                .modified_before
                .as_deref()
                .map(parse_list_date)
                .transpose()?;
            if after
                .zip(before)
                .is_some_and(|(after, before)| after > before)
            {
                return Err(ApiError::bad("列表时间范围无效"));
            }
            let tags: BTreeSet<String> = input
                .tags
                .unwrap_or_default()
                .iter()
                .map(|tag| normalize_tag(tag))
                .collect();
            let notes_scope = input.scope == "notes";
            let mut docs = if notes_scope {
                live_notes_projection(app, &policy, input.library_id, with_snippet, Some("list"))?
            } else {
                projection(app, &policy, input.library_id, input.root_id, Some("list"))?
            };
            let readme = if let (Some(root_id), Some(path)) = (input.root_id, input.path.as_deref())
            {
                if notes_scope {
                    None
                } else {
                    let mut candidates = Vec::new();
                    for doc in &docs {
                        if doc.root_id != Some(root_id) || doc.path.as_deref() != Some(path) {
                            continue;
                        }
                        let name = std::path::Path::new(&doc.source_path)
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("");
                        let lower = name.to_ascii_lowercase();
                        if !(lower == "readme" || lower.starts_with("readme.")) || doc.title != name
                        {
                            continue;
                        }
                        let Some(id) = doc.doc_id else { continue };
                        let readable: bool = app.db.query_row(
                            "SELECT state='ready' AND body IS NOT NULL FROM documents WHERE id=?",
                            [id], |row| row.get(0),
                        ).map_err(ApiError::internal)?;
                        if readable {
                            candidates.push((lower, id, doc.title.clone()));
                        }
                    }
                    candidates
                        .into_iter()
                        .min()
                        .map(|(_, doc_id, title)| ReadmePointer { doc_id, title })
                }
            } else {
                None
            };
            let available_tags = notes_scope.then(|| {
                let mut counts = BTreeMap::new();
                for note in docs.iter().filter_map(|doc| doc.note_metadata.as_ref()) {
                    for tag in &note.tags {
                        *counts.entry(tag.clone()).or_insert(0usize) += 1;
                    }
                }
                let mut ranked: Vec<_> = counts.into_iter().collect();
                ranked.sort_by(|(left_tag, left_count), (right_tag, right_count)| {
                    right_count
                        .cmp(left_count)
                        .then_with(|| left_tag.cmp(right_tag))
                });
                ranked.into_iter().take(50).map(|(tag, _)| tag).collect()
            });
            docs.retain(|doc| {
                let scope = match input.scope.as_str() {
                    "notes" => doc.format == "note",
                    "folder" => doc.format != "note",
                    _ => true,
                };
                scope
                    && (tags.is_empty()
                        || doc
                            .note_metadata
                            .as_ref()
                            .is_some_and(|note| tags.is_subset(&note.tags)))
                    && input.root_id.is_none_or(|id| doc.root_id == Some(id))
                    && input.path.as_deref().is_none_or(|requested| {
                        doc.path.as_deref().is_some_and(|path| {
                            requested.is_empty()
                                || path == requested
                                || path
                                    .strip_prefix(requested)
                                    .is_some_and(|tail| tail.starts_with('/'))
                        })
                    })
                    && input
                        .format
                        .as_ref()
                        .is_none_or(|format| doc.format.eq_ignore_ascii_case(format))
                    && input
                        .doc_types
                        .as_ref()
                        .is_none_or(|types| doc.doc_type.is_some_and(|kind| types.contains(&kind)))
            });
            let date_filter = after.is_some() || before.is_some();
            if input.scope != "notes" && (date_filter || !matches!(input.sort, ListSort::Name)) {
                for doc in &mut docs {
                    doc.modified_at = file_modified(&doc.source_path);
                }
                if date_filter {
                    docs.retain(|doc| {
                        doc.modified_at.is_some_and(|modified| {
                            let modified = OffsetDateTime::from(modified);
                            after.is_none_or(|after| modified >= after)
                                && before.is_none_or(|before| modified <= before)
                        })
                    });
                }
            }
            input.sort.apply(&mut docs, input.scope == "notes");
            let total = docs.len();
            let offset = input.offset.unwrap_or(0);
            let has_more = offset.saturating_add(limit) < total;
            let mut items: Vec<_> = docs.into_iter().skip(offset).take(limit).collect();
            if !notes_scope {
                let selected: Vec<i64> = policy
                    .library_ids
                    .iter()
                    .copied()
                    .filter(|id| input.library_id.is_none_or(|selected| selected == *id))
                    .collect();
                let mut protection = crate::privacy::Protection::load(&app.db)?;
                let mut query = app
                    .db
                    .prepare_cached("SELECT body,state,source_hash FROM documents WHERE id=?")
                    .map_err(ApiError::internal)?;
                for doc in &mut items {
                    if doc.format == "note" {
                        if with_snippet {
                            if let Some(note) = crate::notes::note_at_path(app, &doc.source_path) {
                                if libraries::allows_note_tags(&app.db, &selected, &note.tags)? {
                                    let mut body = note.body;
                                    protection.mask_document(
                                        &doc.source_path,
                                        &mut String::new(),
                                        &mut body,
                                    );
                                    doc.snippet = Some(body.chars().take(200).collect());
                                }
                            }
                        }
                        continue;
                    }
                    let (body, state, source_hash): (Option<String>, String, String) = query
                        .query_row([doc.doc_id.expect("indexed document")], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                        })
                        .map_err(ApiError::internal)?;
                    let modified_at = doc
                        .modified_at
                        .or_else(|| file_modified(&doc.source_path))
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_millis());
                    let skip_reason = match state.as_str() {
                        "pending" => Some("正文尚未处理".to_string()),
                        "failed" if source_hash.starts_with("oversized:") => {
                            Some("正文超过 4 MiB".to_string())
                        }
                        "failed" => Some(
                            crate::extraction::Format::detect(std::path::Path::new(
                                &doc.source_path,
                            ))
                            .map_or("未能提取文本", |format| format.failure_reason())
                            .to_string(),
                        ),
                        _ if body.is_none() => Some("正文不可用".to_string()),
                        _ => None,
                    };
                    let mut metadata = FileListMetadata {
                        word_count: None,
                        char_count: None,
                        total_lines: None,
                        has_outline: None,
                        modified_at,
                        keywords: None,
                        skip_reason,
                    };
                    if let Some(mut body) = body.filter(|_| metadata.skip_reason.is_none()) {
                        protection.mask_document(&doc.source_path, &mut String::new(), &mut body);
                        if with_snippet {
                            doc.snippet = Some(body.chars().take(200).collect());
                        }
                        metadata.char_count = Some(body.chars().count());
                        metadata.total_lines = Some(body.split_inclusive('\n').count());
                        metadata.has_outline = Some(markdown_has_outline(&doc.source_path, &body));
                        let (words, terms, _) =
                            explore_terms(&body.replace("[已隐藏]", " "), 50_000);
                        metadata.word_count = Some(words);
                        let mut terms: Vec<_> = terms.into_iter().collect();
                        terms.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                        metadata.keywords =
                            Some(terms.into_iter().take(10).map(|(term, _)| term).collect());
                    }
                    doc.file_metadata = Some(metadata);
                }
                protection.record(&app.db, "list")?;
            }
            Ok(ListResult {
                items,
                total,
                has_more,
                available_tags,
                readme,
            })
        },
    )
}

#[derive(Deserialize)]
pub(super) struct ExploreInput {
    library_id: Option<i64>,
}
#[derive(Serialize)]
struct Directory {
    root_id: i64,
    path: String,
    file_count: usize,
    median_word_count: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_glob: Option<String>,
}
#[derive(Serialize)]
struct Keyword {
    term: String,
    count: usize,
    document_count: usize,
}
#[derive(Serialize)]
struct FormatCount {
    format: String,
    count: usize,
}
#[derive(Serialize)]
pub(super) struct ExploreResult {
    total_files: usize,
    formats: Vec<FormatCount>,
    directories: Vec<Directory>,
    keywords: Vec<Keyword>,
    keywords_sampled: bool,
}
pub(super) async fn explore(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<ExploreInput>, JsonRejection>,
) -> ApiResult<ExploreResult> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::Explore,
        |app, policy| {
            let Json(input) = input.map_err(|_| ApiError::bad("统计参数无效"))?;
            let docs = projection(app, &policy, input.library_id, None, Some("explore"))?;
            let mut formats = std::collections::BTreeMap::new();
            let mut directories: std::collections::BTreeMap<(i64, String), (usize, Vec<usize>)> =
                std::collections::BTreeMap::new();
            let mut keywords: std::collections::HashMap<String, (usize, usize)> =
                std::collections::HashMap::new();
            let mut protection = crate::privacy::Protection::load(&app.db)?;
            let mut remaining = 1_000_000usize;
            let mut sampled = false;
            for doc in &docs {
                *formats.entry(doc.format.clone()).or_insert(0) += 1;
                let directory = match (doc.root_id, &doc.path) {
                    (Some(root), Some(path)) => {
                        Some(directories.entry((root, path.clone())).or_default())
                    }
                    _ => None,
                };
                let mut directory = directory;
                if let Some(entry) = directory.as_deref_mut() {
                    entry.0 += 1;
                }
                let Some(doc_id) = doc.doc_id else { continue };
                let Ok(mut document) = read_document(app, doc_id) else {
                    continue;
                };
                if !crate::notes::matches_indexed_body(app, &document.path, Some(&document.body)) {
                    continue;
                }
                protection.mask_document(&document.path, &mut document.title, &mut document.body);
                let body = document.body.replace("[已隐藏]", " ");
                let (word_count, terms, was_sampled) = explore_terms(&body, remaining);
                remaining = remaining.saturating_sub(body.chars().count());
                sampled |= was_sampled;
                if let Some(entry) = directory {
                    entry.1.push(word_count);
                }
                for (term, count) in terms {
                    let entry = keywords.entry(term).or_default();
                    entry.0 += count;
                    entry.1 += 1;
                }
            }
            protection.record(&app.db, "explore")?;
            let mut keywords: Vec<_> = keywords
                .into_iter()
                .map(|(term, (count, document_count))| Keyword {
                    term,
                    count,
                    document_count,
                })
                .collect();
            keywords.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| b.document_count.cmp(&a.document_count))
                    .then_with(|| a.term.cmp(&b.term))
            });
            keywords.truncate(50);
            Ok(ExploreResult {
                total_files: docs.len(),
                formats: formats
                    .into_iter()
                    .map(|(format, count)| FormatCount { format, count })
                    .collect(),
                directories: directories
                    .into_iter()
                    .map(|((root_id, path), (file_count, mut counts))| {
                        counts.sort_unstable();
                        let median_word_count = if counts.is_empty() {
                            None
                        } else {
                            let middle = counts.len() / 2;
                            Some(if counts.len() % 2 == 0 {
                                (counts[middle - 1] as f64 + counts[middle] as f64) / 2.0
                            } else {
                                counts[middle] as f64
                            })
                        };
                        Directory {
                            root_id,
                            path,
                            file_count,
                            median_word_count,
                            path_glob: None,
                        }
                    })
                    .collect(),
                keywords,
                keywords_sampled: sampled,
            })
        },
    )
}

fn explore_terms(
    body: &str,
    limit: usize,
) -> (usize, std::collections::HashMap<String, usize>, bool) {
    let mut words = 0;
    let mut terms = std::collections::HashMap::new();
    let mut latin = String::new();
    let mut previous_cjk: Option<char> = None;
    let mut sampled = false;
    let flush = |latin: &mut String, terms: &mut std::collections::HashMap<String, usize>| {
        if !latin.is_empty() {
            *terms.entry(std::mem::take(latin)).or_insert(0) += 1;
        }
    };
    let mut in_latin = false;
    for (index, ch) in body.chars().enumerate() {
        let included = index < limit;
        if !included {
            sampled = true;
        }
        let cjk = matches!(ch as u32, 0x3040..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x3134f);
        if ch.is_ascii_alphanumeric() {
            if !in_latin {
                words += 1;
            }
            in_latin = true;
            if included && latin.len() < 128 {
                latin.push(ch.to_ascii_lowercase());
            }
            previous_cjk = None;
        } else {
            in_latin = false;
            flush(&mut latin, &mut terms);
            if cjk {
                words += 1;
                if included {
                    if let Some(previous) = previous_cjk {
                        *terms.entry(format!("{previous}{ch}")).or_insert(0) += 1;
                    }
                    previous_cjk = Some(ch);
                } else {
                    previous_cjk = None;
                }
            } else {
                previous_cjk = None;
            }
        }
    }
    flush(&mut latin, &mut terms);
    (words, terms, sampled)
}

#[cfg(test)]
mod explore_tests {
    use super::explore_terms;

    #[test]
    fn counts_words_and_keyword_occurrences() {
        let (words, terms, sampled) =
            explore_terms("collectioncanary orbitmarker orbitmarker 中文中文", 100);
        assert_eq!(words, 7);
        assert_eq!(terms.get("orbitmarker"), Some(&2));
        assert_eq!(terms.get("中文"), Some(&2));
        assert!(!sampled);
        let (words, _, sampled) = explore_terms("one two", 3);
        assert_eq!(words, 2);
        assert!(sampled);
    }
}

#[derive(Deserialize)]
pub(super) struct FindPathsInput {
    patterns: Vec<String>,
    library_id: Option<i64>,
    limit: Option<usize>,
}
#[derive(Serialize)]
pub(super) struct FindPathsResult {
    total_files: usize,
    truncated: bool,
    directories: Vec<Directory>,
}
pub(super) async fn find_paths(
    State(state): State<Shared>,
    headers: HeaderMap,
    input: Result<Json<FindPathsInput>, JsonRejection>,
) -> ApiResult<FindPathsResult> {
    invoke(
        &mut state.lock().unwrap(),
        &headers,
        Operation::FindPaths,
        |app, policy| {
            let Json(input) = input.map_err(|_| ApiError::bad("路径搜索参数无效"))?;
            let limit = input.limit.unwrap_or(10);
            if limit == 0
                || limit > 50
                || input.patterns.is_empty()
                || input.patterns.len() > 50
                || input
                    .patterns
                    .iter()
                    .any(|p| p.is_empty() || p.len() > 256 || !valid_relative(p))
            {
                return Err(ApiError::bad("路径搜索参数无效"));
            }
            let patterns: Vec<String> = input.patterns.iter().map(|p| p.to_lowercase()).collect();
            let docs = projection(app, &policy, input.library_id, None, Some("find_paths"))?;
            let mut dirs = std::collections::BTreeMap::new();
            let mut total = 0;
            for doc in docs {
                if let (Some(root), Some(path)) = (doc.root_id, doc.path) {
                    let mut current = String::new();
                    for component in path.split('/').filter(|p| !p.is_empty()) {
                        if !current.is_empty() {
                            current.push('/');
                        }
                        current.push_str(component);
                        if patterns
                            .iter()
                            .any(|pattern| current.to_lowercase().contains(pattern))
                        {
                            *dirs.entry((root, current.clone())).or_insert(0) += 1;
                            total += 1;
                            break;
                        }
                    }
                }
            }
            let truncated = dirs.len() > limit;
            let mut ranked: Vec<_> = dirs.into_iter().collect();
            ranked.sort_by(|(a_path, a_count), (b_path, b_count)| {
                b_count.cmp(a_count).then_with(|| a_path.cmp(b_path))
            });
            Ok(FindPathsResult {
                total_files: total,
                truncated,
                directories: ranked
                    .into_iter()
                    .take(limit)
                    .map(|((root_id, path), file_count)| Directory {
                        root_id,
                        path_glob: Some(format!("/{}/", escape_path_pattern(&path))),
                        path,
                        file_count,
                        median_word_count: None,
                    })
                    .collect(),
            })
        },
    )
}

fn escape_path_pattern(path: &str) -> String {
    let mut escaped = String::new();
    for ch in path.chars() {
        if matches!(ch, '*' | '?' | '\\' | '[') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

pub(super) fn path_pattern(pattern: &str) -> Result<regex::Regex, ApiError> {
    if pattern.is_empty() || pattern.len() > 4096 || pattern.contains('\0') {
        return Err(ApiError::bad("路径模式无效"));
    }
    let mut expression = String::new();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '*' => expression.push_str("(?s:.*)"),
            '?' => expression.push_str("(?s:.)"),
            '\\' => {
                let literal = chars.next().ok_or_else(|| ApiError::bad("路径模式无效"))?;
                expression.push_str(&regex::escape(&literal.to_string()));
            }
            _ => expression.push_str(&regex::escape(&ch.to_string())),
        }
    }
    regex::RegexBuilder::new(&expression)
        .size_limit(1_000_000)
        .build()
        .map_err(|_| ApiError::bad("路径模式无效"))
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use axum::{
        routing::{get, post},
        Router,
    };
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::sync::Notify;

    struct Engine {
        endpoint: String,
        entered: Arc<Notify>,
        release: Arc<Notify>,
        requests: Arc<AtomicUsize>,
        embeddings: Arc<AtomicUsize>,
        gate_tags: Arc<AtomicBool>,
        model: Arc<Mutex<String>>,
        digest: Arc<Mutex<String>>,
        dimension: Arc<AtomicUsize>,
        invalid_embedding: Arc<AtomicBool>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Engine {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    async fn engine(gated: bool) -> Engine {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let requests = Arc::new(AtomicUsize::new(0));
        let embeddings = Arc::new(AtomicUsize::new(0));
        let gate_tags = Arc::new(AtomicBool::new(false));
        let model = Arc::new(Mutex::new("fixture-embedding".to_owned()));
        let digest = Arc::new(Mutex::new("fixture-digest".to_owned()));
        let dimension = Arc::new(AtomicUsize::new(2));
        let invalid_embedding = Arc::new(AtomicBool::new(false));
        let counted = requests.clone();
        let encoded = embeddings.clone();
        let invalid = invalid_embedding.clone();
        let tags_gated = gate_tags.clone();
        let tags_entered = entered.clone();
        let tags_release = release.clone();
        let model_digest = digest.clone();
        let model_name = model.clone();
        let vector_dimension = dimension.clone();
        let started = entered.clone();
        let resume = release.clone();
        let router = Router::new()
            .route("/api/tags", get(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                let started = tags_entered.clone();
                let resume = tags_release.clone();
                let gated = tags_gated.load(Ordering::SeqCst);
                let digest = model_digest.clone();
                let model = model_name.clone();
                async move {
                    if gated {
                        started.notify_one();
                        resume.notified().await;
                    }
                    Json(json!({"models":[{"name":model.lock().unwrap().clone(),"digest":digest.lock().unwrap().clone()}]}))
                }
            }))
            .route("/api/embed", post(move || {
                let started = started.clone();
                let resume = resume.clone();
                encoded.fetch_add(1, Ordering::SeqCst);
                let invalid = invalid.load(Ordering::SeqCst);
                let dimension = vector_dimension.load(Ordering::SeqCst);
                async move {
                    if gated {
                        started.notify_one();
                        resume.notified().await;
                    }
                    let mut vector = vec![0.0; dimension];
                    vector[0] = 1.0;
                    Json(if invalid { json!({"embeddings":[]}) } else { json!({"embeddings":[vector]}) })
                }
            }));
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Engine {
            endpoint,
            entered,
            release,
            requests,
            embeddings,
            gate_tags,
            model,
            digest,
            dimension,
            invalid_embedding,
            task,
        }
    }
    fn fixture(endpoint: &str) -> (tempfile::TempDir, Shared, HeaderMap) {
        let dir = tempfile::Builder::new()
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap();
        let mut app = crate::open_app(&dir.path().join("data")).unwrap();
        for (id, folder) in [(41, "allowed"), (42, "private")] {
            let path = dir.path().join(folder);
            std::fs::create_dir(&path).unwrap();
            app.db
                .execute(
                    "INSERT INTO roots(id,path) VALUES(?,?)",
                    params![id, path.to_str().unwrap()],
                )
                .unwrap();
        }
        let mut config = crate::models::load(&app.db).unwrap();
        config.endpoint = endpoint.into();
        config.model = "fixture-embedding".into();
        config.model_digest = Some("fixture-digest".into());
        config.status = "ready".into();
        config.dimension = Some(2);
        config.space_id = Some("fixture-space".into());
        crate::models::save(&app.db, &config).unwrap();
        let privacy_hash = crate::semantic::privacy_hash(&app.db).unwrap();
        for (id, root, title, body, vector) in [
            (
                501,
                41,
                "人员安排.txt",
                "约定交付期限，复核表现，再评估辅导或调岗。password=private-fixture",
                [1.0f32, 0.0],
            ),
            (502, 41, "家常菜.md", "番茄炖牛腩需要慢火熬煮。", [0.0, 1.0]),
            (
                503,
                42,
                "保密资料.txt",
                "授权范围之外的管理建议。",
                [1.0, 0.0],
            ),
            (504, 41, "员工问题.txt", "这份文件按名称匹配。", [0.6, 0.8]),
        ] {
            let path = dir
                .path()
                .join(if root == 41 { "allowed" } else { "private" })
                .join(title);
            std::fs::write(&path, body).unwrap();
            app.db.execute("INSERT INTO documents(id,path,title,source_hash,body,revision,state) VALUES(?,?,?,?,?,1,'ready')",params![id,path.to_str().unwrap(),title,crate::digest(body.as_bytes()),body]).unwrap();
            app.db
                .execute("INSERT INTO root_documents VALUES(?,?)", params![root, id])
                .unwrap();
            app.db
                .execute(
                    "INSERT INTO semantic_documents VALUES(?, 'fixture-space',1,?,?,1,0)",
                    params![id, crate::digest(body.as_bytes()), privacy_hash],
                )
                .unwrap();
            let bytes: Vec<_> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
            app.db
                .execute(
                    "INSERT INTO semantic_chunks VALUES(?,'fixture-space',0,?)",
                    params![id, bytes],
                )
                .unwrap();
        }
        app.db
            .execute(
                "INSERT INTO local_libraries(id,slug,settings) VALUES(7,'fixture-library',?)",
                [
                    json!({"name":"测试资料库","slug":"fixture-library","root_ids":[41]})
                        .to_string(),
                ],
            )
            .unwrap();
        let token = "a".repeat(64);
        app.db
            .execute(
                "UPDATE agent_policy SET enabled=1,library_ids='[7]',token_hash=? WHERE id=1",
                [crate::digest(token.as_bytes())],
            )
            .unwrap();
        app.rebuild().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        (dir, Arc::new(Mutex::new(app)), headers)
    }
    fn input(value: serde_json::Value) -> Search {
        serde_json::from_value(value).unwrap()
    }

    async fn workspace_query(state: &Shared) -> serde_json::Value {
        workspace_search(
            State(state.clone()),
            Json(input(json!({"query":"员工问题","root_id":41}))),
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn repeated_query_shares_encoding_between_workspace_and_agent_but_rechecks_scope() {
        let engine = engine(false).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        assert_eq!(
            workspace_query(&state).await["hits"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        for _ in 0..2 {
            let Json(result) = search(
                State(state.clone()),
                headers.clone(),
                Ok(Json(input(json!({"query":"员工问题"})))),
            )
            .await
            .unwrap();
            assert_eq!(
                result.hits.iter().map(|h| h.id).collect::<Vec<_>>(),
                vec![504, 501]
            );
        }
        {
            let app = state.lock().unwrap();
            app.db
                .execute(
                    "UPDATE local_libraries SET settings=? WHERE id=7",
                    [
                        json!({"name":"测试资料库","slug":"fixture-library","root_ids":[42]})
                            .to_string(),
                    ],
                )
                .unwrap();
        }
        let Json(result) = search(
            State(state),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        )
        .await
        .unwrap();
        assert_eq!(
            result.hits.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![503]
        );
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn cached_query_rereads_current_documents_and_new_vectors() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        assert_eq!(
            workspace_query(&state).await["hits"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        {
            let app = state.lock().unwrap();
            app.db.execute("UPDATE documents SET body='新的交付约定',title='新的人员安排.txt',revision=2 WHERE id=501", []).unwrap();
        }
        let stale = workspace_query(&state).await;
        assert_eq!(stale["hits"].as_array().unwrap().len(), 1);
        assert_eq!(stale["hits"][0]["id"], 504);
        assert_eq!(stale["semantic_status"], "partial");
        {
            let app = state.lock().unwrap();
            app.db
                .execute(
                    "UPDATE semantic_documents SET revision=2 WHERE document_id=501",
                    [],
                )
                .unwrap();
            let vector: Vec<_> = [1.0f32, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
            app.db
                .execute(
                    "UPDATE semantic_chunks SET vector=? WHERE document_id=502",
                    [vector],
                )
                .unwrap();
        }
        let updated = workspace_query(&state).await;
        let hits = updated["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 3);
        let changed = hits.iter().find(|h| h["id"] == 501).unwrap();
        assert_eq!(changed["snippet"], "新的交付约定");
        assert_eq!(changed["title"], "新的人员安排.txt");
        assert!(hits.iter().any(|h| h["id"] == 502));
        {
            let app = state.lock().unwrap();
            app.db
                .execute("DELETE FROM root_documents WHERE document_id=501", [])
                .unwrap();
            app.db
                .execute("DELETE FROM documents WHERE id=502", [])
                .unwrap();
        }
        let removed = workspace_query(&state).await;
        assert_eq!(removed["hits"].as_array().unwrap().len(), 1);
        assert_eq!(removed["hits"][0]["id"], 504);
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn cache_hit_rechecks_revocation_after_identity_io() {
        let engine = engine(false).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        workspace_query(&state).await;
        engine.gate_tags.store(true, Ordering::SeqCst);
        let pending = tokio::spawn(search(
            State(state.clone()),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        state
            .try_lock()
            .expect("身份检查等待期间应允许撤销授权")
            .db
            .execute("UPDATE agent_policy SET enabled=0 WHERE id=1", [])
            .unwrap();
        engine.release.notify_one();
        assert_eq!(
            pending.await.unwrap().err().unwrap().0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn cache_hit_preserves_changed_model_and_offline_fallback_status() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        workspace_query(&state).await;
        *engine.digest.lock().unwrap() = "replacement-digest".into();
        let changed = workspace_query(&state).await;
        assert_eq!(changed["semantic_status"], "model_changed");
        assert_eq!(changed["search_mode"], "keyword_fallback");
        assert_eq!(changed["hits"].as_array().unwrap().len(), 1);
        assert_eq!(changed["hits"][0]["id"], 504);
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 2);
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.status = "ready".into();
            crate::models::save(&app.db, &cfg).unwrap();
        }
        engine.task.abort();
        tokio::task::yield_now().await;
        let offline = workspace_query(&state).await;
        assert_eq!(offline["semantic_status"], "engine_unavailable");
        assert_eq!(offline["search_mode"], "keyword_fallback");
        assert_eq!(offline["hits"].as_array().unwrap().len(), 1);
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn cache_hit_cannot_rank_after_another_request_marks_model_unready() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        workspace_query(&state).await;
        engine.gate_tags.store(true, Ordering::SeqCst);
        let current = state.clone();
        let pending = tokio::spawn(async move { workspace_query(&current).await });
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        {
            let app = state.lock().unwrap();
            crate::models::record_error(&app.db, 1, &crate::models::ModelError("model_changed"))
                .unwrap();
        }
        engine.release.notify_one();
        let result = pending.await.unwrap();
        assert_eq!(result["semantic_status"], "model_changed");
        assert_eq!(result["search_mode"], "keyword_fallback");
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 1);
        let unready = workspace_query(&state).await;
        assert_eq!(unready["semantic_status"], "model_changed");
        assert_eq!(engine.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn query_domain_changes_reencode_without_reusing_old_vectors() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        let allowed = HashSet::from([501]);
        for change in 0..8 {
            {
                let app = state.lock().unwrap();
                let mut cfg = crate::models::load(&app.db).unwrap();
                match change {
                    1 => cfg.revision += 1,
                    2 => cfg.space_id = Some("replacement-space".into()),
                    3 => {
                        cfg.model_digest = Some("replacement-digest".into());
                        *engine.digest.lock().unwrap() = "replacement-digest".into();
                    }
                    4 => {
                        cfg.model = "replacement-model".into();
                        *engine.model.lock().unwrap() = "replacement-model".into();
                    }
                    5 => {
                        cfg.dimension = Some(3);
                        engine.dimension.store(3, Ordering::SeqCst);
                    }
                    6 => {
                        app.db
                            .execute(
                                "UPDATE privacy_policy SET policy=json_set(policy,'$.enabled',0)",
                                [],
                            )
                            .unwrap();
                    }
                    7 => {
                        app.db.execute("INSERT INTO roots(id,path) VALUES(43,'/unqueried-cache-domain-root')", []).unwrap();
                    }
                    _ => {}
                }
                crate::models::save(&app.db, &cfg).unwrap();
            }
            for _ in 0..2 {
                crate::semantic::query(&state, "员工问题", &allowed)
                    .await
                    .unwrap();
            }
            assert_eq!(
                engine.embeddings.load(Ordering::SeqCst),
                change + 1,
                "domain change {change}"
            );
        }
        let other = self::engine(false).await;
        *other.model.lock().unwrap() = "replacement-model".into();
        *other.digest.lock().unwrap() = "replacement-digest".into();
        other.dimension.store(3, Ordering::SeqCst);
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.endpoint = other.endpoint.clone();
            crate::models::save(&app.db, &cfg).unwrap();
        }
        for _ in 0..2 {
            crate::semantic::query(&state, "员工问题", &allowed)
                .await
                .unwrap();
        }
        assert_eq!(other.embeddings.load(Ordering::SeqCst), 1);
        assert_eq!(other.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn old_identity_request_cannot_restore_a_previous_cache_domain() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        workspace_query(&state).await;
        engine.gate_tags.store(true, Ordering::SeqCst);
        let current = state.clone();
        let pending = tokio::spawn(async move { workspace_query(&current).await });
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.revision += 1;
            crate::models::save(&app.db, &cfg).unwrap();
        }
        engine.gate_tags.store(false, Ordering::SeqCst);
        assert_eq!(workspace_query(&state).await["search_mode"], "hybrid");
        engine.release.notify_one();
        assert_eq!(
            pending.await.unwrap()["semantic_status"],
            "configuration_changed"
        );
        assert_eq!(workspace_query(&state).await["search_mode"], "hybrid");
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 2);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn invalid_embeddings_are_retried_and_never_cached() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        engine.invalid_embedding.store(true, Ordering::SeqCst);
        assert_eq!(
            workspace_query(&state).await["semantic_status"],
            "invalid_output"
        );
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.status = "ready".into();
            crate::models::save(&app.db, &cfg).unwrap();
        }
        engine.invalid_embedding.store(false, Ordering::SeqCst);
        assert_eq!(workspace_query(&state).await["search_mode"], "hybrid");
        assert_eq!(workspace_query(&state).await["search_mode"], "hybrid");
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 2);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn query_cache_evicts_least_recently_used_after_32_queries() {
        let engine = engine(false).await;
        let (_dir, state, _) = fixture(&engine.endpoint);
        let allowed = HashSet::from([501]);
        for query in 0..32 {
            crate::semantic::query(&state, &format!("人员问题{query}"), &allowed)
                .await
                .unwrap();
        }
        crate::semantic::query(&state, "人员问题0", &allowed)
            .await
            .unwrap();
        crate::semantic::query(&state, "人员问题32", &allowed)
            .await
            .unwrap();
        crate::semantic::query(&state, "人员问题0", &allowed)
            .await
            .unwrap();
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 33);
        crate::semantic::query(&state, "人员问题1", &allowed)
            .await
            .unwrap();
        assert_eq!(engine.embeddings.load(Ordering::SeqCst), 34);
        assert_eq!(engine.requests.load(Ordering::SeqCst), 36);
    }

    #[tokio::test]
    async fn agent_hybrid_retains_nonliteral_hits_without_leaking_paths_or_secrets() {
        let engine = engine(false).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        let Json(result) = search(
            State(state),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        )
        .await
        .unwrap();
        assert_eq!(
            result.hits.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![504, 501]
        );
        let semantic = &result.hits[1];
        assert_eq!(semantic.kind, "semantic");
        assert_eq!(semantic.path, "人员安排.txt");
        assert_eq!(semantic.matched_in, vec!["semantic"]);
        assert!(semantic.snippet.contains("[已隐藏]"));
        assert!(!semantic.snippet.contains("private-fixture"));
        assert_eq!(result.search.search_mode, "hybrid");
        assert_eq!(result.search.semantic_coverage.indexed, 3);
        assert_eq!(result.search.semantic_coverage.eligible, 3);
    }

    #[tokio::test]
    async fn agent_rechecks_revocation_after_model_io_without_holding_app_lock() {
        let engine = engine(true).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        let pending = tokio::spawn(search(
            State(state.clone()),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        {
            let app = state.try_lock().expect("模型等待期间应允许访问 App");
            app.db
                .execute("UPDATE agent_policy SET enabled=0 WHERE id=1", [])
                .unwrap();
        }
        engine.release.notify_one();
        let error = pending
            .await
            .unwrap()
            .err()
            .expect("撤销授权后不得返回结果");
        assert_eq!(error.0, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn changed_library_membership_discards_previous_semantic_candidates() {
        let engine = engine(true).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        let pending = tokio::spawn(search(
            State(state.clone()),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        {
            let app = state.lock().unwrap();
            app.db
                .execute(
                    "UPDATE local_libraries SET settings=? WHERE id=7",
                    [
                        json!({"name":"测试资料库","slug":"fixture-library","root_ids":[42]})
                            .to_string(),
                    ],
                )
                .unwrap();
        }
        engine.release.notify_one();
        let Json(result) = pending.await.unwrap().unwrap();
        assert!(result.hits.is_empty());
        assert_eq!(result.search.semantic_coverage.eligible, 1);
    }

    #[tokio::test]
    async fn disabling_model_during_query_returns_only_keyword_results() {
        let engine = engine(true).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        let pending = tokio::spawn(search(
            State(state.clone()),
            headers,
            Ok(Json(input(json!({"query":"员工问题"})))),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.entered.notified())
            .await
            .unwrap();
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.enabled = false;
            cfg.revision += 1;
            crate::models::save(&app.db, &cfg).unwrap();
        }
        engine.release.notify_one();
        let Json(result) = pending.await.unwrap().unwrap();
        assert_eq!(
            result.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            vec![504]
        );
        assert_eq!(result.search.search_mode, "keyword_only");
        assert_eq!(result.search.semantic_status, "disabled");
    }

    #[tokio::test]
    async fn workspace_applies_semantic_filters_and_reports_disabled_fallback() {
        let engine = engine(false).await;
        let (dir, state, _) = fixture(&engine.endpoint);
        let Json(result) = workspace_search(State(state.clone()),Json(input(json!({"query":"员工问题","root_id":41,"format":"text","path_glob":"**/人员安排.txt"})))).await.unwrap();
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert_eq!(result["hits"][0]["id"], 501);
        assert_eq!(
            result["hits"][0]["path"],
            dir.path().join("allowed/人员安排.txt").to_str().unwrap()
        );
        assert_eq!(result["semantic_coverage"]["eligible"], 1);
        for (name, seconds) in [("人员安排.txt", 200), ("员工问题.txt", 100)] {
            let times = std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds));
            std::fs::File::open(dir.path().join("allowed").join(name))
                .unwrap()
                .set_times(times)
                .unwrap();
        }
        let Json(result) = workspace_search(
            State(state.clone()),
            Json(input(
                json!({"query":"员工问题","root_id":41,"limit":1,"time_sort":"newest"}),
            )),
        )
        .await
        .unwrap();
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert_eq!(result["hits"][0]["id"], 501);
        {
            let app = state.lock().unwrap();
            let mut cfg = crate::models::load(&app.db).unwrap();
            cfg.enabled = false;
            cfg.revision += 1;
            crate::models::save(&app.db, &cfg).unwrap();
        }
        let requests = engine.requests.load(Ordering::SeqCst);
        let Json(result) = workspace_search(
            State(state),
            Json(input(json!({"query":"员工问题","library_id":7}))),
        )
        .await
        .unwrap();
        assert_eq!(result["search_mode"], "keyword_only");
        assert_eq!(result["semantic_status"], "disabled");
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert_eq!(result["hits"][0]["id"], 504);
        assert_eq!(engine.requests.load(Ordering::SeqCst), requests);
    }

    #[tokio::test]
    async fn authorization_invalid_filters_and_annotations_do_not_call_model() {
        let engine = engine(true).await;
        let (_dir, state, headers) = fixture(&engine.endpoint);
        assert!(search(
            State(state.clone()),
            HeaderMap::new(),
            Ok(Json(input(json!({"query":"员工问题"}))))
        )
        .await
        .is_err());
        assert!(search(
            State(state.clone()),
            headers.clone(),
            Ok(Json(input(json!({"query":"员工问题","library_id":999}))))
        )
        .await
        .is_err());
        assert!(workspace_search(
            State(state.clone()),
            Json(input(json!({"query":"员工问题","format":"invalid"})))
        )
        .await
        .is_err());
        let Json(result) = search(
            State(state),
            headers,
            Ok(Json(input(
                json!({"query":"员工问题","scope":"annotations"}),
            ))),
        )
        .await
        .unwrap();
        assert!(result.hits.is_empty());
        assert_eq!(result.search.search_mode, "keyword_only");
        assert_eq!(result.search.semantic_status, "annotations_only");
        assert_eq!(engine.requests.load(Ordering::SeqCst), 0);
    }
}
