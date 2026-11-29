use super::{local_rules::LocalRules, supported_document, ApiError, ApiResult, Shared};
use axum::{
    extract::{Path as RoutePath, Query, State},
    http::StatusCode,
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

const MAX_ENTRIES: usize = 1000;

#[derive(Deserialize)]
pub(super) struct EntriesQuery {
    #[serde(default)]
    path: String,
}

#[derive(Serialize)]
pub(super) struct Entries {
    path: String,
    entries: Vec<Entry>,
    truncated: bool,
}

#[derive(Serialize)]
struct Entry {
    path: String,
    name: String,
    modified_at: Option<u64>,
    #[serde(flatten)]
    kind: EntryKind,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EntryKind {
    Directory {
        id: Option<i64>,
        status: Option<String>,
        size: Option<u64>,
    },
    File {
        id: i64,
        status: String,
        size: u64,
    },
}

fn unavailable() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "SOURCE_UNAVAILABLE".into(),
        "资料目录暂不可访问".into(),
    )
}

fn authorized_directory(root: &Path, requested: &str) -> Result<(PathBuf, String), ApiError> {
    let mut relative = Vec::new();
    let mut path = root.to_owned();
    for component in Path::new(requested).components() {
        let Component::Normal(segment) = component else {
            return Err(ApiError::bad("请输入资料目录内的相对路径"));
        };
        relative.push(segment.to_str().ok_or_else(|| ApiError::bad("路径无效"))?);
        path.push(segment);
    }
    if fs::canonicalize(root).ok().as_deref() != Some(root) {
        return Err(unavailable());
    }
    let canonical = fs::canonicalize(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => ApiError::missing("目录不存在"),
        _ => unavailable(),
    })?;
    if canonical != path || !canonical.is_dir() {
        return Err(ApiError::missing("目录不存在或不在资料来源范围内"));
    }
    Ok((canonical, relative.join("/")))
}

pub(super) async fn entries(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<i64>,
    Query(query): Query<EntriesQuery>,
) -> ApiResult<Entries> {
    let app = state.lock().unwrap();
    let root: String = app
        .db
        .query_row("SELECT path FROM roots WHERE id=?", [id], |row| row.get(0))
        .optional()
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::missing("资料来源不存在"))?;
    let root = Path::new(&root);
    if root.starts_with(&app.data_dir) || app.data_dir.starts_with(root) {
        return Err(unavailable());
    }
    let (directory, relative) = authorized_directory(root, &query.path)?;
    let mut local = LocalRules::new(root);
    local
        .prepare(Path::new(&relative))
        .map_err(|_| unavailable())?;
    if !relative.is_empty()
        && app
            .rules
            .source_exclusion(&local, id, Path::new(&relative), true)
            .is_some()
    {
        return Err(ApiError::missing("目录受排除规则限制"));
    }
    let directory_entries = fs::read_dir(&directory).map_err(|_| unavailable())?;
    let mut document = app
        .db
        .prepare_cached(
            "SELECT d.id, d.state FROM documents d
             INNER JOIN root_documents r ON r.document_id = d.id
             WHERE d.path = ? AND r.root_id = ?",
        )
        .map_err(ApiError::internal)?;

    let mut entries = BTreeMap::new();
    let mut truncated = false;
    for child in directory_entries {
        let child = child.map_err(|_| unavailable())?;
        let Ok(name) = child.file_name().into_string() else {
            continue;
        };
        let child_path = directory.join(&name);
        let metadata = match fs::symlink_metadata(&child_path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(unavailable()),
        };
        let child_relative = child_path.strip_prefix(root).map_err(ApiError::internal)?;
        local.prepare(child_relative).map_err(|_| unavailable())?;
        if app
            .rules
            .source_exclusion(&local, id, child_relative, metadata.is_dir())
            .is_some()
        {
            continue;
        }
        let kind = if metadata.is_dir() {
            EntryKind::Directory {
                id: None,
                status: None,
                size: None,
            }
        } else if metadata.is_file() && supported_document(&child_path) {
            let Some((doc_id, status)) = document
                .query_row(params![child_path.to_str(), id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()
                .map_err(ApiError::internal)?
            else {
                continue;
            };
            EntryKind::File {
                id: doc_id,
                status,
                size: metadata.len(),
            }
        } else {
            continue;
        };
        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|date| date.duration_since(UNIX_EPOCH).ok())
            .and_then(|age| u64::try_from(age.as_millis()).ok());
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        entries.insert(
            name.clone(),
            Entry {
                path,
                name,
                modified_at,
                kind,
            },
        );
        if entries.len() > MAX_ENTRIES {
            entries.pop_last();
            truncated = true;
        }
    }
    Ok(Json(Entries {
        path: relative,
        entries: entries.into_values().collect(),
        truncated,
    }))
}

pub(super) async fn remove_root(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<i64>,
) -> Result<StatusCode, ApiError> {
    let mut app = state.lock().unwrap();
    let tx = app.db.transaction().map_err(ApiError::internal)?;
    if tx
        .execute("DELETE FROM roots WHERE id=? AND id>0", [id])
        .map_err(ApiError::internal)?
        == 0
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    crate::privacy::remove_exempt_root(&tx, id)?;
    let removed_documents = tx
        .execute(
            "DELETE FROM documents WHERE NOT EXISTS (
                 SELECT 1 FROM root_documents WHERE document_id=documents.id
             )",
            [],
        )
        .map_err(ApiError::internal)?;
    tx.commit().map_err(ApiError::internal)?;
    app.index_dirty |= removed_documents > 0;
    Ok(StatusCode::NO_CONTENT)
}
