use super::{digest, read_limited, ApiError, ApiResult, Shared, MAX_FILE_BYTES};
use axum::{
    extract::{Path as RoutePath, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};
use time::{macros::format_description, OffsetDateTime};
use uuid::Uuid;

pub(super) const ROOT_ID: i64 = -1;
pub(super) const DIRECTORY: &str = "Notes";

#[derive(Serialize)]
pub(super) struct Note {
    pub(super) id: String,
    pub(super) body: String,
    pub(super) tags: Vec<String>,
    pub(super) created_at: String,
    updated_at: String,
    source: String,
    pub(super) version: String,
    pub(super) path: PathBuf,
}

#[derive(Deserialize)]
pub(super) struct Filters {
    query: Option<String>,
    tag: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Create {
    body: String,
}

#[derive(Deserialize)]
pub(super) struct Update {
    body: String,
    version: String,
}

struct Record {
    note: Note,
    metadata: Mapping,
}

fn field<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a str> {
    mapping.get(key)?.as_str()
}

fn set(mapping: &mut Mapping, key: &str, text: &str) {
    mapping.insert(
        Value::String(key.to_owned()),
        Value::String(text.to_owned()),
    );
}

fn record(path: &Path) -> Option<Record> {
    if !fs::symlink_metadata(path).ok()?.is_file() || path.canonicalize().ok()? != path {
        return None;
    }
    let bytes = read_limited(path).ok()??;
    let version = digest(&bytes);
    let file = std::str::from_utf8(&bytes).ok()?;
    let (header, body) = split_header(file)?;
    let metadata: Mapping = serde_yaml::from_str(header).ok()?;
    let id = Uuid::parse_str(field(&metadata, "note_id")?)
        .ok()?
        .to_string();
    let body = body.to_owned();
    let tags = tags(&body);
    Some(Record {
        note: Note {
            id,
            body,
            tags,
            created_at: field(&metadata, "created_at")?.to_owned(),
            updated_at: field(&metadata, "updated_at")?.to_owned(),
            source: field(&metadata, "source").unwrap_or("user").to_owned(),
            version,
            path: path.to_owned(),
        },
        metadata,
    })
}

pub(super) fn tags(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in body.lines() {
        let start = line.trim_start();
        let marker = start.chars().next().filter(|c| matches!(c, '`' | '~'));
        if let Some(marker) = marker {
            let count = start.chars().take_while(|c| *c == marker).count();
            if let Some((open, width)) = fence {
                if marker == open && count >= width && start[count..].trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if count >= 3 {
                fence = Some((marker, count));
                continue;
            }
        }
        if fence.is_some() {
            continue;
        }
        let cursor = line.char_indices();
        let mut boundary = true;
        let mut code = false;
        for (index, c) in cursor {
            if c == '`' {
                code = !code;
            }
            if c == '#' && boundary && !code {
                let candidate = &line[index + 1..];
                let tag: String = candidate
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
                    .take(65)
                    .collect();
                if !tag.is_empty()
                    && tag.chars().count() <= 64
                    && !tag.chars().all(|c| c.is_numeric())
                    && !found.contains(&tag)
                {
                    found.push(tag);
                    if found.len() == 50 {
                        return found;
                    }
                }
            }
            boundary =
                c.is_whitespace() || matches!(c, '(' | '（' | '[' | '【' | ',' | '，' | '。');
        }
    }
    found
}

fn is_month(path: &Path) -> bool {
    let Some(text) = path.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    let Some((year, month)) = text.split_once('-') else {
        return false;
    };
    year.len() == 4
        && year.bytes().all(|byte| byte.is_ascii_digit())
        && month.len() == 2
        && month
            .parse::<u8>()
            .is_ok_and(|value| (1..=12).contains(&value))
}

fn read_records(directory: &Path) -> io::Result<Vec<Record>> {
    if directory.canonicalize()? != directory {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "笔记目录越界",
        ));
    }
    let mut notes = Vec::new();
    for month in fs::read_dir(directory)? {
        let month = month?;
        if !month.file_type()?.is_dir() || !is_month(&month.path()) {
            continue;
        }
        for file in fs::read_dir(month.path())? {
            let file = file?;
            let path = file.path();
            if file.file_type()?.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                if let Some(item) = record(&path) {
                    notes.push(item);
                }
            }
        }
    }
    Ok(notes)
}

pub(super) fn unique_notes(directory: &Path) -> io::Result<Vec<Note>> {
    let records = read_records(directory)?;
    let mut counts = std::collections::HashMap::new();
    for record in &records {
        *counts.entry(record.note.id.clone()).or_insert(0usize) += 1;
    }
    Ok(records
        .into_iter()
        .filter(|record| counts[&record.note.id] == 1)
        .map(|record| record.note)
        .collect())
}

pub(super) fn path_tags(
    directory: &Path,
) -> io::Result<std::collections::HashMap<String, Vec<String>>> {
    Ok(read_records(directory)?
        .into_iter()
        .filter_map(|record| {
            let note = record.note;
            Some((note.path.into_os_string().into_string().ok()?, note.tags))
        })
        .collect())
}

fn lookup(directory: &Path, id: &str) -> Result<Record, ApiError> {
    let id = Uuid::parse_str(id)
        .map_err(|_| ApiError::bad("笔记编号无效"))?
        .to_string();
    let mut matches = read_records(directory)
        .map_err(ApiError::internal)?
        .into_iter()
        .filter(|record| record.note.id == id);
    let note = matches
        .next()
        .ok_or_else(|| ApiError::missing("笔记不存在"))?;
    if matches.next().is_some() {
        return Err(conflict("有多个文件使用相同的笔记编号，请检查笔记目录"));
    }
    Ok(note)
}

fn conflict(message: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, "NOTE_CONFLICT".into(), message.into())
}

fn serialize(metadata: &Mapping, body: &str) -> Result<Vec<u8>, ApiError> {
    let content = format!(
        "---\n{}---\n\n{body}",
        serde_yaml::to_string(metadata).map_err(ApiError::internal)?
    );
    if content.len() as u64 > MAX_FILE_BYTES {
        return Err(ApiError::bad("笔记超过 4 MiB"));
    }
    Ok(content.into_bytes())
}

fn checked_body(body: &str) -> Result<(), ApiError> {
    if body.trim().is_empty() {
        Err(ApiError::bad("请输入笔记正文"))
    } else {
        Ok(())
    }
}

fn timestamp(time: OffsetDateTime) -> Result<String, ApiError> {
    time.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    ))
    .map_err(ApiError::internal)
}

fn file_stem(body: &str, now: OffsetDateTime) -> Result<String, ApiError> {
    let title: String = body
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '`'
            ) && (!c.is_control() || c.is_whitespace())
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(10)
        .collect();
    let title = title.trim_matches([' ', '.']);
    let upper = title.to_ascii_uppercase();
    if !title.chars().any(char::is_alphanumeric)
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
    {
        now.format(format_description!(
            "[year]-[month]-[day]-[hour][minute][second]"
        ))
        .map_err(ApiError::internal)
    } else {
        Ok(title.to_owned())
    }
}

fn replace(path: &Path, bytes: &[u8], expected: Option<&str>) -> Result<(), ApiError> {
    let parent = path.parent().ok_or_else(|| ApiError::bad("笔记路径无效"))?;
    if parent.canonicalize().map_err(ApiError::internal)? != parent {
        return Err(ApiError::bad("笔记目录越界"));
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(ApiError::internal)?;
    temp.write_all(bytes).map_err(ApiError::internal)?;
    temp.as_file().sync_all().map_err(ApiError::internal)?;
    if let Some(expected) = expected {
        if record(path).is_none_or(|current| current.note.version != expected) {
            return Err(conflict("笔记已被修改，请重新载入"));
        }
        temp.persist(path).map_err(ApiError::internal)?;
    } else {
        temp.persist_noclobber(path).map_err(ApiError::internal)?;
    }
    Ok(())
}

pub(super) fn register(
    data_dir: &Path,
    db: &rusqlite::Connection,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = data_dir.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    if directory.canonicalize()? != directory {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "笔记目录越界").into());
    }
    let path = directory
        .to_str()
        .ok_or_else(|| io::Error::other("无效的笔记目录"))?;
    db.execute(
        "INSERT INTO roots(id,path) VALUES (?,?) ON CONFLICT(id) DO UPDATE SET path=excluded.path",
        rusqlite::params![ROOT_ID, path],
    )?;
    Ok(())
}

fn split_header(file: &str) -> Option<(&str, &str)> {
    let mut lines = file.split_inclusive('\n');
    let opening = lines.next()?;
    if opening.trim_end_matches(['\r', '\n']) != "---" {
        return None;
    }
    let mut closing_start = opening.len();
    for line in lines {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            let remainder = &file[closing_start + line.len()..];
            let body = remainder
                .strip_prefix("\r\n")
                .or_else(|| remainder.strip_prefix('\n'))
                .unwrap_or(remainder);
            return Some((&file[opening.len()..closing_start], body));
        }
        closing_start += line.len();
    }
    None
}

pub(super) fn index_body(file: &str) -> &str {
    if let Some((header, body)) = split_header(file) {
        if serde_yaml::from_str::<Mapping>(header).is_ok_and(|mapping| {
            field(&mapping, "note_id")
                .and_then(|id| Uuid::parse_str(id).ok())
                .is_some()
        }) {
            return body;
        }
    }
    file
}

pub(super) async fn list(
    State(state): State<Shared>,
    Query(filters): Query<Filters>,
) -> ApiResult<Vec<Note>> {
    let app = state.lock().unwrap();
    let query = filters.query.unwrap_or_default().to_lowercase();
    let query = query.trim();
    let mut results: Vec<_> = read_records(&app.data_dir.join(DIRECTORY))
        .map_err(ApiError::internal)?
        .into_iter()
        .map(|record| record.note)
        .filter(|note| {
            filters
                .tag
                .as_ref()
                .is_none_or(|tag| tag.is_empty() || note.tags.contains(tag))
        })
        .filter(|note| query.is_empty() || note.body.to_lowercase().contains(query))
        .collect();
    results.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
    if !query.is_empty() {
        results.truncate(20);
    }
    Ok(Json(results))
}

pub(super) async fn get(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Note> {
    let app = state.lock().unwrap();
    Ok(Json(lookup(&app.data_dir.join(DIRECTORY), &id)?.note))
}

pub(super) async fn create(
    State(state): State<Shared>,
    Json(input): Json<Create>,
) -> ApiResult<Note> {
    let app = state.lock().unwrap();
    create_note(&app, input.body, "user").map(Json)
}

pub(super) fn create_note(app: &super::App, body: String, actor: &str) -> Result<Note, ApiError> {
    checked_body(&body)?;
    let directory = app.data_dir.join(DIRECTORY);
    if directory.canonicalize().map_err(ApiError::internal)? != directory {
        return Err(ApiError::bad("笔记目录越界"));
    }
    let now = OffsetDateTime::now_utc();
    let id = Uuid::new_v4().to_string();
    let stamp = timestamp(now)?;
    let month = directory.join(&stamp[..7]);
    fs::create_dir_all(&month).map_err(ApiError::internal)?;
    let path = month.join(format!("{}-{}.md", file_stem(&body, now)?, &id[..8]));
    let mut metadata = Mapping::new();
    set(&mut metadata, "note_id", &id);
    set(&mut metadata, "created_at", &stamp);
    set(&mut metadata, "updated_at", &stamp);
    set(&mut metadata, "source", actor);
    set(&mut metadata, "updated_by", actor);
    let tags = tags(&body);
    metadata.insert(
        "tags".into(),
        serde_yaml::to_value(&tags).map_err(ApiError::internal)?,
    );
    let bytes = serialize(&metadata, &body)?;
    replace(&path, &bytes, None)?;
    Ok(Note {
        id,
        body,
        tags,
        created_at: stamp.clone(),
        updated_at: stamp,
        source: actor.into(),
        version: digest(&bytes),
        path,
    })
}

pub(super) async fn update(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<String>,
    Json(input): Json<Update>,
) -> ApiResult<Note> {
    let app = state.lock().unwrap();
    update_note(&app, &id, input.body, &input.version, "user").map(Json)
}

pub(super) fn get_note(app: &super::App, id: &str) -> Result<Note, ApiError> {
    Ok(lookup(&app.data_dir.join(DIRECTORY), id)?.note)
}

pub(super) fn note_at_path(app: &super::App, path: &str) -> Option<Note> {
    let note = record(Path::new(path))?.note;
    let verified = lookup(&app.data_dir.join(DIRECTORY), &note.id).ok()?.note;
    (verified.path == note.path).then_some(verified)
}

pub(super) fn matches_indexed_body(app: &super::App, path: &str, body: Option<&str>) -> bool {
    let path = Path::new(path);
    !path.starts_with(app.data_dir.join(DIRECTORY))
        || record(path).is_some_and(|entry| body == Some(entry.note.body.as_str()))
}

pub(super) fn update_note(
    app: &super::App,
    id: &str,
    body: String,
    version: &str,
    actor: &str,
) -> Result<Note, ApiError> {
    checked_body(&body)?;
    let Record {
        mut note,
        mut metadata,
    } = lookup(&app.data_dir.join(DIRECTORY), id)?;
    if note.version != version {
        return Err(conflict("笔记已被修改，请重新载入"));
    }
    if note.body == body {
        return Ok(note);
    }
    note.updated_at = timestamp(OffsetDateTime::now_utc())?;
    note.tags = tags(&body);
    note.body = body;
    set(&mut metadata, "updated_at", &note.updated_at);
    set(&mut metadata, "updated_by", actor);
    metadata.remove("updated_by_agent");
    metadata.insert(
        "tags".into(),
        serde_yaml::to_value(&note.tags).map_err(ApiError::internal)?,
    );
    let bytes = serialize(&metadata, &note.body)?;
    replace(&note.path, &bytes, Some(&version))?;
    note.version = digest(&bytes);
    Ok(note)
}
