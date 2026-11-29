mod agent;
mod chat;
mod agent_image;
mod enhancements;
mod extraction;
mod index_management;
mod index_metrics;
mod jobs;
mod home;
mod libraries;
mod local_rules;
mod maintenance;
mod media;
mod models;
mod notes;
mod office;
mod privacy;
mod rules;
mod semantic;
mod sources;
mod strategy;
mod telemetry;
mod watcher;

use axum::{
    extract::{Path as RoutePath, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env, fs,
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tantivy::{
    collector::TopDocs,
    query::{BooleanQuery, Occur, QueryParser, TermSetQuery},
    schema::{Schema, STORED, STRING, TEXT},
    Index, IndexReader, IndexWriter, TantivyDocument, Term,
};
use tower_http::services::{ServeDir, ServeFile};

type Shared = Arc<Mutex<App>>;
type ApiResult<T> = Result<Json<T>, ApiError>;

#[derive(Debug)]
struct ApiError(StatusCode, String, String);
impl ApiError {
    fn internal(error: impl std::fmt::Display) -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR".into(),
            error.to_string(),
        )
    }
    fn bad(message: impl Into<String>) -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST".into(),
            message.into(),
        )
    }
    fn missing(message: impl Into<String>) -> Self {
        Self(StatusCode::NOT_FOUND, "NOT_FOUND".into(), message.into())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(if self.1 == "NOTE_VERSION_CONFLICT" { serde_json::json!({"code": self.1, "message": "笔记已被修改，请重新载入", "current_version": self.2}) } else { serde_json::json!({"code": self.1, "message": self.2}) }),
        )
            .into_response()
    }
}
#[derive(Serialize)]
struct Root {
    id: i64,
    path: String,
    status: String,
}
#[derive(Serialize)]
struct Status {
    discovered: i64,
    pending: i64,
    processed: i64,
    failed: i64,
    paused: bool,
}
#[derive(Serialize)]
struct Hit {
    id: i64,
    score: f32,
    title: String,
    path: String,
    kind: String,
    snippet: String,
}
#[derive(Serialize)]
struct Hits {
    hits: Vec<Hit>,
}
#[derive(Serialize)]
struct Document {
    title: String,
    path: String,
    body: String,
    revision: i64,
    processing: Option<jobs::Processing>,
}
#[derive(Deserialize)]
struct AddRoot {
    path: String,
}
#[derive(Deserialize)]
struct Action {
    action: String,
}
#[derive(Clone, Deserialize)]
struct Search {
    query: String,
    root_id: Option<i64>,
    library_id: Option<i64>,
    format: Option<String>,
    doc_types: Option<Vec<agent::ListDocType>>,
    path_glob: Option<String>,
    #[serde(default)]
    scope: SearchScope,
    tags: Option<Vec<String>>,
    limit: Option<usize>,
    modified_after: Option<String>,
    modified_before: Option<String>,
    #[serde(default)]
    time_sort: SearchTimeSort,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SearchScope {
    #[default]
    Folder,
    Notes,
    Annotations,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SearchTimeSort {
    #[default]
    Default,
    Newest,
    Oldest,
}

struct App {
    db: Connection,
    index: Index,
    reader: IndexReader,
    writer: IndexWriter,
    paused: bool,
    index_dirty: bool,
    data_dir: PathBuf,
    rules: rules::Rules,
    extraction_cursor: i64,
    host: strategy::HostSample,
    retention: models::RetentionState,
    model_io: Arc<tokio::sync::Mutex<()>>,
    query_vectors: semantic::QueryVectors,
}

#[derive(Clone, Copy)]
enum Sequence {
    Root,
    Document,
}

impl Sequence {
    fn next_id(self, db: &Connection) -> rusqlite::Result<i64> {
        let name = match self {
            Self::Root => "roots",
            Self::Document => "documents",
        };
        db.query_row(
            "UPDATE id_sequences SET last_id = last_id + 1
             WHERE name = ? RETURNING last_id",
            [name],
            |row| row.get(0),
        )
    }
}

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 64 * 1024 * 1024;

// Character tokens make substring search work for Chinese and mixed-language files.
fn tokens(input: &str) -> String {
    input
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| format!("u{:x}", c as u32))
        .collect::<Vec<_>>()
        .join(" ")
}
fn query_matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    let terms: Vec<_> = query
        .split_whitespace()
        .filter(|term| !term.is_empty())
        .collect();
    !terms.is_empty() && terms.iter().all(|term| text.contains(&term.to_lowercase()))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn open_app(data: &Path) -> Result<App, Box<dyn std::error::Error>> {
    fs::create_dir_all(data)?;
    let data_dir = fs::canonicalize(data)?;
    let db = Connection::open(data_dir.join("linkly.sqlite3"))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
       CREATE TABLE IF NOT EXISTS roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL UNIQUE,status TEXT NOT NULL DEFAULT 'ready');
       CREATE TABLE IF NOT EXISTS documents(id INTEGER PRIMARY KEY,path TEXT NOT NULL UNIQUE,title TEXT NOT NULL,source_hash TEXT NOT NULL,body TEXT,revision INTEGER NOT NULL DEFAULT 1,state TEXT NOT NULL DEFAULT 'pending');
       CREATE TABLE IF NOT EXISTS root_documents(root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,PRIMARY KEY(root_id,document_id));")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS id_sequences(
             name TEXT PRIMARY KEY, last_id INTEGER NOT NULL
         );
         INSERT OR IGNORE INTO id_sequences VALUES
             ('roots', (SELECT COALESCE(MAX(id), 0) FROM roots)),
             ('documents', (SELECT COALESCE(MAX(id), 0) FROM documents));",
    )?;
    enhancements::register(&db)?;
    strategy::register(&db)?;
    index_metrics::register(&db)?;
    jobs::register(&db)?;
    models::register(&db)?;
    semantic::register(&db)?;
    notes::register(&data_dir, &db)?;
    libraries::register(&db)?;
    agent::register(&db)?;
    privacy::register(&db)?;
    telemetry::register(&db)?;
    watcher::register(&db)?;
    home::register(&db)?;
    chat::register(&db)?;
    let rules = rules::Rules::load(&db)?;
    let tx = db.unchecked_transaction()?;
    rules.prune(&tx)?;
    tx.commit()?;
    let index_dir = data_dir.join("search");
    fs::create_dir_all(&index_dir)?;
    let mut builder = Schema::builder();
    builder.add_text_field("id", STRING | STORED);
    builder.add_text_field("name", TEXT);
    builder.add_text_field("body", TEXT);
    let schema = builder.build();
    let index = Index::open_or_create(tantivy::directory::MmapDirectory::open(index_dir)?, schema)?;
    let reader = index.reader()?;
    let writer = index.writer(50_000_000)?;
    let mut app = App {
        db,
        index,
        reader,
        writer,
        extraction_cursor: 0,
        host: strategy::HostSample::default(),
        retention: models::RetentionState::default(),
        model_io: Arc::new(tokio::sync::Mutex::new(())),
        query_vectors: semantic::QueryVectors::default(),
        paused: false,
        index_dirty: false,
        data_dir,
        rules,
    };
    app.scan()?;
    app.rebuild()?;
    Ok(app)
}
impl App {
    fn rebuild(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let schema = self.index.schema();
        let id_field = schema.get_field("id")?;
        let name_field = schema.get_field("name")?;
        let body_field = schema.get_field("body")?;
        self.writer.delete_all_documents()?;
        let mut stmt = self
            .db
            .prepare("SELECT id,title,COALESCE(body,'') FROM documents")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (id, title, body) = row?;
            let mut document = TantivyDocument::default();
            document.add_text(id_field, id.to_string());
            document.add_text(name_field, tokens(&title));
            document.add_text(body_field, tokens(&body));
            self.writer.add_document(document)?;
        }
        self.writer.commit()?;
        self.reader.reload()?;
        index_metrics::record_index_update(&self.db)?;
        Ok(())
    }
    fn status(&self) -> Result<Status, rusqlite::Error> {
        let (discovered,pending,processed,failed) = self.db.query_row("SELECT COUNT(*), COALESCE(SUM(state='pending'),0), COALESCE(SUM(state='ready'),0), COALESCE(SUM(state='failed'),0) FROM documents", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        Ok(Status {
            discovered,
            pending,
            processed,
            failed,
            paused: self.paused,
        })
    }
    fn scan(&mut self) -> Result<bool, Box<dyn std::error::Error>> {
        let roots: Vec<(i64, String)> = {
            let mut stmt = self.db.prepare("SELECT id,path FROM roots")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut changed = false;
        for (root_id, root) in roots {
            let mut files = Vec::new();
            let managed = root_id == notes::ROOT_ID
                && Path::new(&root) == self.data_dir.join(notes::DIRECTORY);
            if (!managed
                && (Path::new(&root).starts_with(&self.data_dir)
                    || self.data_dir.starts_with(Path::new(&root))))
                || fs::canonicalize(&root)
                    .map(|path| path != Path::new(&root))
                    .unwrap_or(true)
                || collect_files(Path::new(&root), &mut files).is_err()
            {
                self.db.execute(
                    "UPDATE roots SET status='unavailable' WHERE id=?",
                    [root_id],
                )?;
                continue;
            }
            let mut local = local_rules::LocalRules::new(Path::new(&root));
            if !managed
                && files
                    .iter()
                    .filter_map(|path| path.strip_prefix(&root).ok())
                    .any(|relative| local.prepare(relative).is_err())
            {
                self.db.execute(
                    "UPDATE roots SET status='unavailable' WHERE id=?",
                    [root_id],
                )?;
                continue;
            }
            self.db
                .execute("UPDATE roots SET status='ready' WHERE id=?", [root_id])?;
            let mut seen = HashSet::new();
            let mut complete = true;
            for path in files {
                let Ok(relative) = path.strip_prefix(&root) else {
                    continue;
                };
                if managed && path.extension().is_none_or(|extension| extension != "md") {
                    continue;
                }
                if !managed
                    && self
                        .rules
                        .source_exclusion(&local, root_id, relative, false)
                        .is_some()
                {
                    if let Some(path) = path.to_str() {
                        self.db.execute(
                            "DELETE FROM root_documents WHERE root_id=? AND document_id=(SELECT id FROM documents WHERE path=?)",
                            params![root_id, path],
                        )?;
                    }
                    continue;
                }
                let Some(text_path) = path.to_str().map(str::to_owned) else {
                    continue;
                };
                if fs::canonicalize(&path).map(|p| p != path).unwrap_or(true) {
                    complete = false;
                    continue;
                }
                let (hash, oversized) = match source_snapshot(&path) {
                    Ok(Some(snapshot)) => (snapshot.hash, false),
                    Ok(None) => {
                        let metadata = fs::metadata(&path)?;
                        let modified = metadata
                            .modified()?
                            .duration_since(std::time::UNIX_EPOCH)?
                            .as_nanos();
                        (format!("oversized:{}:{modified}", metadata.len()), true)
                    }
                    Err(_) => {
                        complete = false;
                        continue;
                    }
                };
                let title = path
                    .file_name()
                    .unwrap_or_default()
                    .to_str()
                    .unwrap_or_default()
                    .to_owned();
                let existing: Option<(i64, String)> = self
                    .db
                    .query_row(
                        "SELECT id,source_hash FROM documents WHERE path=?",
                        [&text_path],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let id = match existing {
                    Some((id, old_hash)) => {
                        if old_hash != hash {
                            self.db.execute("UPDATE documents SET source_hash=?,body=NULL,state='pending',revision=revision+1 WHERE id=?", params![hash,id])?;
                            self.db.execute(
                                "DELETE FROM extraction_pages WHERE document_id=?",
                                [id],
                            )?;
                            self.db
                                .execute("DELETE FROM extraction_meta WHERE document_id=?", [id])?;
                            changed = true;
                        }
                        id
                    }
                    None => {
                        let id = Sequence::Document.next_id(&self.db)?;
                        let tx = self.db.unchecked_transaction()?;
                        tx.execute("INSERT INTO documents(id,path,title,source_hash) VALUES(?,?,?,?)", params![id, text_path, title, hash])?;
                        home::discovery(&tx, &text_path)?;
                        tx.commit()?;
                        changed = true;
                        id
                    }
                };
                if oversized {
                    self.db.execute(
                        "UPDATE documents SET body=NULL,state='failed' WHERE id=?",
                        [id],
                    )?;
                }
                self.db.execute(
                    "INSERT OR IGNORE INTO root_documents(root_id,document_id) VALUES(?,?)",
                    params![root_id, id],
                )?;
                seen.insert(id);
            }
            if complete {
                let existing_ids: Vec<i64> = {
                    let mut stmt = self
                        .db
                        .prepare("SELECT document_id FROM root_documents WHERE root_id=?")?;
                    let rows = stmt.query_map([root_id], |r| r.get(0))?;
                    rows.collect::<Result<_, _>>()?
                };
                for id in existing_ids {
                    if !seen.contains(&id) {
                        self.db.execute(
                            "DELETE FROM root_documents WHERE root_id=? AND document_id=?",
                            params![root_id, id],
                        )?;
                    }
                }
            }
        }
        changed |= self.db.execute("DELETE FROM documents WHERE NOT EXISTS (SELECT 1 FROM root_documents WHERE document_id=documents.id)", [])? > 0;
        Ok(changed)
    }
}
fn read_limited(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes))
}
struct SourceSnapshot {
    bytes: Vec<u8>,
    sidecar: Option<Vec<u8>>,
    hash: String,
}
fn source_snapshot(path: &Path) -> std::io::Result<Option<SourceSnapshot>> {
    let media = matches!(
        extraction::Format::detect(path),
        Some(extraction::Format::Audio | extraction::Format::Video)
    );
    let limit = if media {
        MAX_MEDIA_BYTES
    } else {
        MAX_FILE_BYTES
    };
    let read = |path: &Path, limit: u64| -> std::io::Result<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        Ok((bytes.len() as u64 <= limit).then_some(bytes))
    };
    let Some(bytes) = read(path, limit)? else {
        return Ok(None);
    };
    let mut sidecar = None;
    let mut label = "";
    if media {
        for extension in ["srt", "vtt"] {
            let candidate = path.with_extension(extension);
            match fs::symlink_metadata(&candidate) {
                Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                    let Some(data) = read(&candidate, MAX_FILE_BYTES)? else {
                        return Ok(None);
                    };
                    if media::subtitle(&data).is_some() {
                        sidecar = Some(data);
                        label = extension;
                        break;
                    }
                }
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "字幕不是普通文件",
                    ))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    let hash = if media {
        let mut hash = Sha256::new();
        hash.update(b"media-v1\0");
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
        hash.update(label.as_bytes());
        if let Some(ref side) = sidecar {
            hash.update(side)
        }
        format!("{:x}", hash.finalize())
    } else {
        digest(&bytes)
    };
    Ok(Some(SourceSnapshot {
        bytes,
        sidecar,
        hash,
    }))
}

fn collect_files(dir: &Path, result: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect_files(&entry.path(), result)?;
        } else if kind.is_file() && supported_document(&entry.path()) {
            result.push(entry.path());
        }
    }
    Ok(())
}
fn supported_document(path: &Path) -> bool {
    extraction::Format::detect(path).is_some()
}

async fn roots(State(state): State<Shared>) -> ApiResult<Vec<Root>> {
    let app = state.lock().unwrap();
    let mut stmt = app
        .db
        .prepare("SELECT id,path,status FROM roots WHERE id>0 ORDER BY id")
        .map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Root {
                id: r.get(0)?,
                path: r.get(1)?,
                status: r.get(2)?,
            })
        })
        .map_err(ApiError::internal)?;
    Ok(Json(
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(ApiError::internal)?,
    ))
}
async fn add_root(State(state): State<Shared>, Json(input): Json<AddRoot>) -> ApiResult<Root> {
    let path = fs::canonicalize(&input.path).map_err(|_| ApiError::bad("目录不存在或无法访问"))?;
    if !path.is_dir() {
        return Err(ApiError::bad("请输入目录路径"));
    }
    fs::read_dir(&path).map_err(|_| ApiError::bad("目录无法读取"))?;
    let path = path
        .to_str()
        .ok_or_else(|| ApiError::bad("目录路径不是有效的 UTF-8"))?;
    let mut app = state.lock().unwrap();
    let root_path = Path::new(path);
    if root_path.starts_with(&app.data_dir) || app.data_dir.starts_with(root_path) {
        return Err(ApiError::bad("资料目录不能与应用数据目录重叠"));
    }
    let App { db, rules, .. } = &mut *app;
    let tx = db.transaction().map_err(ApiError::internal)?;
    let root = tx
        .query_row(
            "SELECT id,path,status FROM roots WHERE path=?",
            [path],
            |r| {
                Ok(Root {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    status: r.get(2)?,
                })
            },
        )
        .optional()
        .map_err(ApiError::internal)?;
    if let Some(root) = root {
        return Ok(Json(root));
    }

    let id = Sequence::Root.next_id(&tx).map_err(ApiError::internal)?;
    tx.execute("INSERT INTO roots(id,path) VALUES(?,?)", params![id, path])
        .map_err(ApiError::internal)?;
    tx.execute("UPDATE home_state SET sources=1 WHERE id=1", []).map_err(ApiError::internal)?;
    let prefix = format!("{path}{}", std::path::MAIN_SEPARATOR);
    tx.execute(
        "INSERT INTO root_documents(root_id,document_id)
         SELECT ?, id FROM documents WHERE substr(path, 1, length(?)) = ?",
        params![id, prefix, prefix],
    )
    .map_err(ApiError::internal)?;
    rules
        .prune_registered_source(&tx, id, root_path)
        .map_err(ApiError::internal)?;
    tx.commit().map_err(ApiError::internal)?;
    Ok(Json(Root {
        id,
        path: path.to_owned(),
        status: "ready".into(),
    }))
}
async fn status(State(state): State<Shared>) -> ApiResult<Status> {
    Ok(Json(
        state.lock().unwrap().status().map_err(ApiError::internal)?,
    ))
}
async fn action(State(state): State<Shared>, Json(input): Json<Action>) -> ApiResult<Status> {
    let mut app = state.lock().unwrap();
    app.paused = match input.action.as_str() {
        "pause" => true,
        "resume" => false,
        _ => return Err(ApiError::bad("不支持的操作")),
    };
    Ok(Json(app.status().map_err(ApiError::internal)?))
}
async fn search(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Search>,
) -> ApiResult<serde_json::Value> {
    let nonempty = !input.query.trim().is_empty();
    if let Some(id) = headers.get("x-linkly-operation-id") {
        let valid = id.to_str().ok().and_then(|value| uuid::Uuid::parse_str(value).ok()).is_some();
        if !valid { return Err(ApiError::bad("操作标识须为 UUID")); }
    }
    let result = agent::workspace_search(State(state.clone()), Json(input)).await;
    if result.is_ok() && nonempty {
        if let Some(id) = headers.get("x-linkly-operation-id").and_then(|h| h.to_str().ok()) {
            if home::search_record(&state.lock().unwrap().db, id).is_err() { eprintln!("工作台搜索统计写入失败"); }
        }
    }
    result
}
fn search_documents(
    app: &App,
    input: Search,
    allowed_documents: Option<&HashSet<i64>>,
    mut protection: Option<&mut privacy::Protection>,
) -> Result<Hits, ApiError> {
    if input.scope == SearchScope::Annotations {
        return Err(ApiError::bad("批注搜索请通过 Agent 接口调用"));
    }
    let path_pattern = input
        .path_glob
        .as_deref()
        .map(agent::path_pattern)
        .transpose()?;
    let mut path_protection = if path_pattern.is_some() {
        Some(privacy::Protection::load(&app.db)?)
    } else {
        None
    };
    let after = input
        .modified_after
        .as_deref()
        .map(agent::parse_list_date)
        .transpose()?;
    let before = input
        .modified_before
        .as_deref()
        .map(agent::parse_list_date)
        .transpose()?;
    if after
        .zip(before)
        .is_some_and(|(after, before)| after > before)
    {
        return Err(ApiError::bad("搜索时间范围无效"));
    }
    let needle = input.query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Hits { hits: vec![] });
    }
    if needle.chars().count() > 300 {
        return Err(ApiError::bad("搜索内容过长"));
    }
    let schema = app.index.schema();
    let id_field = schema.get_field("id").map_err(ApiError::internal)?;
    let parser = QueryParser::for_index(
        &app.index,
        vec![
            schema.get_field("name").map_err(ApiError::internal)?,
            schema.get_field("body").map_err(ApiError::internal)?,
        ],
    );
    let query_text = tokens(&needle)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" AND ");
    if query_text.is_empty() {
        return Ok(Hits { hits: vec![] });
    }
    let query = parser
        .parse_query(&query_text)
        .map_err(ApiError::internal)?;
    let date_filter = after.is_some() || before.is_some();
    let mut modified_times = std::collections::HashMap::new();
    let query = if input.root_id.is_some()
        || input.format.is_some()
        || input.doc_types.is_some()
        || input.library_id.is_some()
        || allowed_documents.is_some()
        || date_filter
        || path_pattern.is_some()
    {
        if input.root_id.is_some_and(|id| id <= 0) {
            return Err(ApiError::bad("资料夹编号无效"));
        }
        if input
            .format
            .as_deref()
            .is_some_and(|key| !extraction::Format::TYPE_KEYS.contains(&key))
        {
            return Err(ApiError::bad("文件类型无效"));
        }
        let library_ids = input
            .library_id
            .map(|id| libraries::document_ids(app, id))
            .transpose()?;
        let sql = match input.root_id {
            Some(_) => "SELECT d.id,d.path FROM root_documents rd JOIN documents d ON d.id=rd.document_id WHERE rd.root_id=?1",
            None => "SELECT id,path FROM documents WHERE ?1 IS NULL",
        };
        let mut stmt = app.db.prepare(sql).map_err(ApiError::internal)?;
        let rows = stmt
            .query_map([input.root_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(ApiError::internal)?;
        let mut terms = Vec::new();
        for row in rows {
            let (id, path) = row.map_err(ApiError::internal)?;
            if allowed_documents.is_none_or(|ids| ids.contains(&id))
                && library_ids.as_ref().is_none_or(|ids| ids.contains(&id))
                && input.format.as_deref().is_none_or(|key| {
                    extraction::Format::detect(Path::new(&path))
                        .is_some_and(|format| format.key() == key)
                })
                && input.doc_types.as_ref().is_none_or(|types| {
                    agent::ListDocType::detect(Path::new(&path))
                        .is_some_and(|kind| types.contains(&kind))
                })
            {
                if let Some(pattern) = &path_pattern {
                    let mut visible = path.clone();
                    path_protection
                        .as_mut()
                        .expect("path protection")
                        .mask_document(&path, &mut String::new(), &mut visible);
                    if visible != path || !pattern.is_match(&path) {
                        continue;
                    }
                }
                if date_filter {
                    let Some(modified) = agent::file_modified(&path) else {
                        continue;
                    };
                    let date = time::OffsetDateTime::from(modified);
                    if after.is_some_and(|after| date < after)
                        || before.is_some_and(|before| date > before)
                    {
                        continue;
                    }
                    modified_times.insert(id, modified);
                }
                terms.push(Term::from_field_text(id_field, &id.to_string()));
            }
        }
        if terms.is_empty() {
            return Ok(Hits { hits: vec![] });
        }
        Box::new(BooleanQuery::new(vec![
            (Occur::Must, query),
            (Occur::Must, Box::new(TermSetQuery::new(terms))),
        ]))
    } else {
        query
    };
    let searcher = app.reader.searcher();
    let addresses = searcher
        .search(&query, &TopDocs::with_limit(10_000))
        .map_err(ApiError::internal)?;
    let mut hits = Vec::new();
    for (score, address) in addresses {
        use tantivy::schema::Value;
        let doc: TantivyDocument = searcher.doc(address).map_err(ApiError::internal)?;
        let Some(id) = doc
            .get_first(id_field)
            .and_then(|v| v.as_str())
            .and_then(|v| v.parse::<i64>().ok())
        else {
            continue;
        };
        let row: Option<(String, String, Option<String>)> = app
            .db
            .query_row(
                "SELECT title,path,body FROM documents WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(ApiError::internal)?;
        if let Some((title, path, body)) = row {
            if protection.is_some() && !notes::matches_indexed_body(app, &path, body.as_deref()) {
                continue;
            }
            let name_match = query_matches(&title, &needle);
            let body_match = body
                .as_deref()
                .map(|v| query_matches(v, &needle))
                .unwrap_or(false);
            if name_match || body_match {
                let snippet = body.as_deref().unwrap_or("").chars().take(200).collect();
                hits.push(Hit {
                    id,
                    score,
                    title,
                    path,
                    kind: if name_match { "filename" } else { "body" }.into(),
                    snippet,
                });
            }
        }
    }
    hits.sort_by(|a, b| {
        (a.kind != "filename")
            .cmp(&(b.kind != "filename"))
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| (&a.title, &a.path).cmp(&(&b.title, &b.path)))
    });
    if !matches!(input.time_sort, SearchTimeSort::Default) {
        let mut timed: Vec<_> = hits
            .into_iter()
            .map(|hit| {
                let modified = modified_times
                    .get(&hit.id)
                    .copied()
                    .or_else(|| agent::file_modified(&hit.path));
                (hit, modified)
            })
            .collect();
        match input.time_sort {
            SearchTimeSort::Default => {}
            SearchTimeSort::Newest => timed.sort_by(|a, b| match (a.1, b.1) {
                (Some(a), Some(b)) => b.cmp(&a),
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            }),
            SearchTimeSort::Oldest => timed.sort_by(|a, b| match (a.1, b.1) {
                (Some(a), Some(b)) => a.cmp(&b),
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            }),
        }
        hits = timed.into_iter().map(|(hit, _)| hit).collect();
    }
    if protection.is_some() {
        hits.truncate(input.limit.unwrap_or(20));
    }
    for hit in &mut hits {
        if let Some(protection) = protection.as_deref_mut() {
            let body: Option<String> = app
                .db
                .query_row("SELECT body FROM documents WHERE id=?", [hit.id], |row| {
                    row.get(0)
                })
                .map_err(ApiError::internal)?;
            let mut full_body = body.unwrap_or_default();
            protection.mask_document(&hit.path, &mut hit.title, &mut full_body);
            hit.snippet = full_body.chars().take(200).collect();
        }
    }
    Ok(Hits { hits })
}
async fn read(State(state): State<Shared>, RoutePath(id): RoutePath<i64>) -> ApiResult<Document> {
    read_document(&state.lock().unwrap(), id).map(Json)
}
fn read_document(app: &App, id: i64) -> Result<Document, ApiError> {
    let row: Option<(String, String, Option<String>, i64)> = app
        .db
        .query_row(
            "SELECT title,path,body,revision FROM documents WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(ApiError::internal)?;
    let (title, path, body, revision) = row.ok_or_else(|| ApiError::missing("文件不存在"))?;
    let body = body.ok_or_else(|| {
        ApiError(
            StatusCode::CONFLICT,
            "CONTENT_UNAVAILABLE".into(),
            "正文尚未处理或无法解析".into(),
        )
    })?;
    Ok(Document {
        title,
        path,
        body,
        revision,
        processing: jobs::metadata(&app.db, id).map_err(ApiError::internal)?,
    })
}
fn allowed_origin(origin: &str, port: &str, dev_origin: Option<&str>) -> bool {
    if origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}") {
        return true;
    }
    // Development is opt-in and only admits one explicit HTTP loopback origin.
    dev_origin.is_some_and(|configured| {
        configured == origin
            && configured
                .strip_prefix("http://127.0.0.1:")
                .or_else(|| configured.strip_prefix("http://localhost:"))
                .and_then(|value| value.parse::<u16>().ok())
                .is_some_and(|value| value != 0)
    })
}

#[test]
fn development_origin_does_not_relax_production_origin_checks() {
    assert!(allowed_origin("http://127.0.0.1:17862", "17862", None));
    assert!(!allowed_origin("http://127.0.0.1:3000", "17862", None));
    assert!(allowed_origin("http://127.0.0.1:3000", "17862", Some("http://127.0.0.1:3000")));
    for origin in ["http://evil.example:3000", "http://127.0.0.1.evil:3000", "http://user@127.0.0.1:3000", "http://127.0.0.1:3000/path", "null", "http://127.0.0.1:0"] {
        assert!(!allowed_origin(origin, "17862", Some(origin)));
    }
    assert!(!allowed_origin("http://127.0.0.1:3001", "17862", Some("http://127.0.0.1:3000")));
}

async fn check_origin(headers: HeaderMap, request: axum::extract::Request, next: Next) -> Response {
    let port = env::var("LINKLY_PORT").unwrap_or_else(|_| "17861".into());
    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let valid_host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|v| allowed.iter().any(|a| a == v))
        .unwrap_or(false);
    let valid_origin = headers
        .get(header::ORIGIN)
        .map(|v| {
            v.to_str()
                .ok()
                .map(|v| allowed_origin(v, &port, env::var("LINKLY_DEV_ORIGIN").ok().as_deref()))
                .unwrap_or(false)
        })
        .unwrap_or(true);
    let chat_route = request.uri().path().starts_with("/api/v1/chat/");
    let chat_source = headers.get(header::ORIGIN).is_some() || headers.get("sec-fetch-site").is_some_and(|v| v == "same-origin");
    if chat_route && !chat_source {
        return ApiError(StatusCode::FORBIDDEN, "FORBIDDEN".into(), "问答仅允许同源工作台访问".into()).into_response();
    }
    let private_route = chat_route || request.uri().path().starts_with("/api/v1/home/")
        || request.uri().path().starts_with("/api/v1/agent/")
        || request.uri().path().starts_with("/api/v1/privacy/")
        || request.uri().path().starts_with("/api/v1/models")
        || matches!(
            request.uri().path(),
            "/api/v1/index/enhancements" | "/api/v1/index/strategy" | "/api/v1/index/metrics"
        );
    let token_route = request.uri().path() == "/api/v1/agent/search"
        || request.uri().path().starts_with("/api/v1/agent/read/")
        || request.uri().path() == "/api/v1/agent/notes/save"
        || request.uri().path() == "/api/v1/agent/outline"
        || request.uri().path() == "/api/v1/agent/grep"
        || request.uri().path() == "/api/v1/agent/libraries"
        || matches!(
            request.uri().path(),
            "/api/v1/agent/list" | "/api/v1/agent/explore" | "/api/v1/agent/find-paths"
        );
    if !valid_host || !valid_origin || (!token_route && headers.contains_key(header::AUTHORIZATION))
    {
        return ApiError(
            StatusCode::FORBIDDEN,
            "FORBIDDEN".into(),
            "请求来源不受允许".into(),
        )
        .into_response();
    }
    let mut response = next.run(request).await;
    if private_route {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    }
    response
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data = env::var_os("LINKLY_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data"));
    let public = env::var_os("LINKLY_PUBLIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../web/.output/public"));
    let port: u16 = env::var("LINKLY_PORT")
        .unwrap_or_else(|_| "17861".into())
        .parse()?;
    let state = Arc::new(Mutex::new(open_app(&data)?));
    strategy::start(state.clone());
    models::start_retention(state.clone());
    watcher::start(state.clone());
    semantic::spawn(state.clone());
    let maintenance = maintenance::Maintenance::new(state.lock().unwrap().data_dir.clone());
    let maintenance_worker = maintenance.clone();
    let worker = state.clone();
    thread::spawn(move || {
        let mut last_scan = std::time::Instant::now() - Duration::from_secs(2);
        loop {
            if let Ok(mut app) = worker.lock() {
                maintenance_worker.begin_cycle(&mut app);
                if last_scan.elapsed() >= Duration::from_secs(2) {
                    match app.scan() {
                        Ok(changed) => app.index_dirty |= changed,
                        Err(e) => {
                            app.index_dirty = true;
                            maintenance_worker.fail_cycle(&e.to_string());
                            eprintln!("scan: {e}");
                        }
                    }
                    last_scan = std::time::Instant::now();
                }
                if app.index_dirty {
                    match app.rebuild() {
                        Ok(()) => app.index_dirty = false,
                        Err(e) => {
                            maintenance_worker.fail_cycle(&e.to_string());
                            eprintln!("index rebuild: {e}");
                        }
                    }
                }
                maintenance_worker.end_cycle(&app);
            }
            match jobs::work(&worker) {
                Ok(_) => {}
                Err(error) => {
                    maintenance_worker.fail_cycle(&error.to_string());
                    eprintln!("process: {error}");
                }
            }
            let delay = strategy::decision(&worker.lock().unwrap()).extraction_delay_ms;
            thread::sleep(Duration::from_millis(delay));
        }
    });
    let static_files =
        ServeDir::new(&public).not_found_service(ServeFile::new(public.join("index.html")));
    let app = Router::new()
        .merge(chat::routes())
        .route("/api/v1/home/assets", get(home::assets))
        .route("/api/v1/home/usage", get(home::usage))
        .route("/api/v1/home/guide", get(home::guide).put(home::set_guide))
        .route(
            "/api/v1/index/strategy",
            get(strategy::get).put(strategy::put),
        )
        .route("/api/v1/index/metrics", get(index_metrics::get))
        .route("/api/v1/models", get(models::settings))
        .route(
            "/api/v1/models/embedding",
            axum::routing::put(models::update_embedding),
        )
        .route(
            "/api/v1/models/embedding/check",
            post(models::check_embedding),
        )
        .route("/api/v1/models/asr/check", post(models::check_asr))
        .route(
            "/api/v1/agent/settings",
            get(agent::settings).put(agent::configure),
        )
        .route(
            "/api/v1/privacy/settings",
            get(privacy::settings).put(privacy::configure),
        )
        .route("/api/v1/privacy/events", get(privacy::events))
        .route("/api/v1/privacy/summary", get(privacy::summary))
        .route(
            "/api/v1/privacy/watch/settings",
            get(watcher::settings).put(watcher::configure),
        )
        .route("/api/v1/privacy/watch/actions", post(watcher::action))
        .route("/api/v1/privacy/watch/events", get(watcher::events))
        .route("/api/v1/agent/activity", get(telemetry::activity))
        .route(
            "/api/v1/agent/activity/settings",
            axum::routing::put(telemetry::configure),
        )
        .route("/api/v1/agent/integration", get(telemetry::integration))
        .route(
            "/api/v1/agent/integration/actions",
            post(telemetry::integration_action),
        )
        .route("/api/v1/agent/token", post(agent::rotate))
        .route("/api/v1/agent/logs", get(agent::logs))
        .route("/api/v1/agent/search", post(agent::search))
        .route("/api/v1/agent/list", post(agent::list))
        .route("/api/v1/agent/explore", post(agent::explore))
        .route("/api/v1/agent/find-paths", post(agent::find_paths))
        .route("/api/v1/agent/outline", post(agent::outline))
        .route("/api/v1/agent/grep", post(agent::grep))
        .route("/api/v1/agent/libraries", get(agent::list_libraries))
        .route("/api/v1/agent/notes/save", post(agent::save_note))
        .route("/api/v1/agent/read/:id", get(agent::read))
        .route(
            "/api/v1/libraries",
            get(libraries::list).post(libraries::create),
        )
        .route(
            "/api/v1/libraries/:id",
            axum::routing::put(libraries::update).delete(libraries::remove),
        )
        .route("/api/v1/libraries/:id/entries", get(libraries::entries))
        .route("/api/v1/notes", get(notes::list).post(notes::create))
        .route("/api/v1/notes/:id", get(notes::get).put(notes::update))
        .route("/api/v1/roots", get(roots).post(add_root))
        .route("/api/v1/roots/:id", delete(sources::remove_root))
        .route("/api/v1/roots/:id/entries", get(sources::entries))
        .route("/api/v1/index/status", get(status))
        .route(
            "/api/v1/index/enhancements",
            get(enhancements::get).put(enhancements::put),
        )
        .route(
            "/api/v1/index/maintenance",
            get(maintenance::get).post(maintenance::start),
        )
        .route("/api/v1/index/rules", get(rules::get).put(rules::put))
        .route("/api/v1/index/rules/preview", post(rules::preview))
        .route("/api/v1/index/failures", get(index_management::failures))
        .route(
            "/api/v1/index/failures/:id/retry",
            post(index_management::retry),
        )
        .route("/api/v1/index/actions", post(action))
        .route("/api/v1/search", post(search))
        .route("/api/v1/documents/:id/read", get(read))
        .fallback_service(static_files)
        .layer(axum::Extension(maintenance))
        .layer(middleware::from_fn(check_origin))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            telemetry::capture,
        ))
        .with_state(state);
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Linkly running at http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}
