use super::{extraction::Format, notes, ApiError, ApiResult, App, Shared};
use axum::{
    extract::{Path as RoutePath, State},
    http::StatusCode,
    Json,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    time::UNIX_EPOCH,
};

#[derive(Serialize, Deserialize)]
pub(super) struct Settings {
    name: String,
    slug: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    root_ids: BTreeSet<i64>,
    #[serde(default)]
    note_tag_groups: BTreeSet<BTreeSet<String>>,
}
#[derive(Serialize)]
pub(super) struct Library {
    id: i64,
    #[serde(flatten)]
    settings: Settings,
    count: usize,
}

#[derive(Serialize)]
struct Entry {
    id: i64,
    title: String,
    path: String,
    status: String,
    format: Option<&'static str>,
    sources: Vec<String>,
    modified_at: Option<u64>,
    size: Option<u64>,
}
#[derive(Serialize)]
pub(super) struct Entries {
    entries: Vec<Entry>,
    truncated: bool,
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_libraries (
        id INTEGER PRIMARY KEY AUTOINCREMENT, slug TEXT NOT NULL UNIQUE, settings TEXT NOT NULL
    );",
    )
}

fn validate(db: &Connection, settings: &mut Settings, except: Option<i64>) -> Result<(), ApiError> {
    settings.name = settings.name.trim().into();
    settings.slug = settings.slug.trim().into();
    settings.description = settings.description.trim().into();
    let slug = settings.slug.as_bytes();
    if settings.name.is_empty() || settings.name.chars().count() > 100 {
        return Err(ApiError::bad("库标题需为 1–100 个字符"));
    }
    if !(6..=60).contains(&slug.len())
        || !slug.first().is_some_and(u8::is_ascii_alphanumeric)
        || !slug.last().is_some_and(u8::is_ascii_alphanumeric)
        || slug
            .iter()
            .any(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-'))
    {
        return Err(ApiError::bad(
            "库标识需为 6–60 位小写字母、数字或连字符，且首尾不能为连字符",
        ));
    }
    if settings.description.chars().count() > 1000
        || settings.root_ids.len() > 100
        || settings.note_tag_groups.len() > 50
    {
        return Err(ApiError::bad("库描述或来源超过长度限制"));
    }
    for group in &settings.note_tag_groups {
        if group.is_empty()
            || group.len() > 50
            || group.iter().any(|tag| {
                tag.is_empty()
                    || tag.chars().count() > 64
                    || !tag
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
                    || tag.chars().all(char::is_numeric)
            })
        {
            return Err(ApiError::bad("标签组需包含有效笔记标签"));
        }
    }
    for id in &settings.root_ids {
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM roots WHERE id=? AND id>0)",
                [id],
                |row| row.get(0),
            )
            .map_err(ApiError::internal)?;
        if !exists {
            return Err(ApiError::bad("请选择已登记的资料夹"));
        }
    }
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM local_libraries WHERE slug=?1 AND id IS NOT ?2)",
            params![settings.slug, except],
            |row| row.get(0),
        )
        .map_err(ApiError::internal)?;
    if exists {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "LIBRARY_SLUG_EXISTS".into(),
            "库标识已存在".into(),
        ));
    }
    Ok(())
}

fn config(db: &Connection, id: i64) -> Result<Option<Settings>, ApiError> {
    let raw: Option<String> = db
        .query_row(
            "SELECT settings FROM local_libraries WHERE id=?",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(ApiError::internal)?;
    raw.map(|json| serde_json::from_str(&json).map_err(ApiError::internal))
        .transpose()
}

pub(super) fn allows_note_tags(
    db: &Connection,
    ids: &[i64],
    tags: &[String],
) -> Result<bool, ApiError> {
    for id in ids {
        if let Some(settings) = config(db, *id)? {
            if settings
                .note_tag_groups
                .iter()
                .any(|group| group.iter().all(|tag| tags.contains(tag)))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

type Membership = HashMap<i64, Vec<String>>;

fn membership(
    app: &App,
    settings: &Settings,
    note_tags: &HashMap<String, Vec<String>>,
) -> Result<Membership, ApiError> {
    let mut result: Membership = HashMap::new();
    let mut source = app.db.prepare_cached("SELECT d.id,r.path FROM root_documents rd JOIN roots r ON r.id=rd.root_id JOIN documents d ON d.id=rd.document_id WHERE rd.root_id=? AND r.id>0").map_err(ApiError::internal)?;
    for id in &settings.root_ids {
        let entries = source
            .query_map([id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(ApiError::internal)?;
        for entry in entries {
            let (doc, path) = entry.map_err(ApiError::internal)?;
            result.entry(doc).or_default().push(path);
        }
    }

    if settings.note_tag_groups.is_empty() {
        return Ok(result);
    }

    let mut query = app.db.prepare_cached("SELECT d.id,d.path FROM root_documents rd JOIN documents d ON d.id=rd.document_id WHERE rd.root_id=?").map_err(ApiError::internal)?;
    let records = query
        .query_map([notes::ROOT_ID], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(ApiError::internal)?;
    for record in records {
        let (id, path) = record.map_err(ApiError::internal)?;
        let Some(tags) = note_tags.get(&path) else {
            continue;
        };
        for group in &settings.note_tag_groups {
            if group.iter().all(|tag| tags.contains(tag)) {
                let labels = group
                    .iter()
                    .map(|tag| format!("#{tag}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                result
                    .entry(id)
                    .or_default()
                    .push(format!("笔记：{labels}"));
            }
        }
    }
    Ok(result)
}

fn tags_for(app: &App, needed: bool) -> Result<HashMap<String, Vec<String>>, ApiError> {
    if needed {
        notes::path_tags(&app.data_dir.join(notes::DIRECTORY)).map_err(ApiError::internal)
    } else {
        Ok(HashMap::new())
    }
}

pub(super) fn granted_roots(db: &Connection, ids: &[i64]) -> Result<Vec<(i64, String)>, ApiError> {
    let mut roots = std::collections::BTreeMap::new();
    for id in ids {
        if let Some(settings) = config(db, *id)? {
            for root_id in settings.root_ids {
                let path: Option<String> = db
                    .query_row(
                        "SELECT path FROM roots WHERE id=? AND id>0",
                        [root_id],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(ApiError::internal)?;
                if let Some(path) = path {
                    roots.insert(root_id, path);
                }
            }
        }
    }
    Ok(roots.into_iter().collect())
}

pub(super) fn document_ids(app: &App, id: i64) -> Result<HashSet<i64>, ApiError> {
    let Some(settings) = config(&app.db, id)? else {
        return Ok(HashSet::new());
    };
    let tags = tags_for(app, !settings.note_tag_groups.is_empty())?;
    Ok(membership(app, &settings, &tags)?.into_keys().collect())
}

pub(super) async fn list(State(state): State<Shared>) -> ApiResult<Vec<Library>> {
    let app = state.lock().unwrap();
    let mut query = app
        .db
        .prepare("SELECT id,settings FROM local_libraries ORDER BY id")
        .map_err(ApiError::internal)?;
    let saved = query
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(ApiError::internal)?;
    let saved: Vec<(i64, Settings)> = saved
        .map(|row| {
            let (id, json) = row.map_err(ApiError::internal)?;
            Ok((id, serde_json::from_str(&json).map_err(ApiError::internal)?))
        })
        .collect::<Result<_, ApiError>>()?;
    let tags = tags_for(
        &app,
        saved
            .iter()
            .any(|(_, settings)| !settings.note_tag_groups.is_empty()),
    )?;
    let mut active_roots = app
        .db
        .prepare_cached("SELECT id FROM roots WHERE id>0")
        .map_err(ApiError::internal)?;
    let active_roots: HashSet<i64> = active_roots
        .query_map([], |row| row.get(0))
        .map_err(ApiError::internal)?
        .collect::<Result<_, _>>()
        .map_err(ApiError::internal)?;
    let mut result = Vec::with_capacity(saved.len());
    for (id, mut settings) in saved {
        let count = membership(&app, &settings, &tags)?.len();
        settings.root_ids.retain(|id| active_roots.contains(id));
        result.push(Library {
            id,
            settings,
            count,
        });
    }
    Ok(Json(result))
}

pub(super) async fn create(
    State(state): State<Shared>,
    Json(mut settings): Json<Settings>,
) -> ApiResult<Library> {
    let app = state.lock().unwrap();
    validate(&app.db, &mut settings, None)?;
    let tags = tags_for(&app, !settings.note_tag_groups.is_empty())?;
    let count = membership(&app, &settings, &tags)?.len();
    let json = serde_json::to_string(&settings).map_err(ApiError::internal)?;
    app.db
        .execute(
            "INSERT INTO local_libraries (slug,settings) VALUES (?,?)",
            params![settings.slug, json],
        )
        .map_err(ApiError::internal)?;
    Ok(Json(Library {
        id: app.db.last_insert_rowid(),
        settings,
        count,
    }))
}

pub(super) async fn update(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<i64>,
    Json(mut settings): Json<Settings>,
) -> ApiResult<Library> {
    let app = state.lock().unwrap();
    validate(&app.db, &mut settings, Some(id))?;
    let tags = tags_for(&app, !settings.note_tag_groups.is_empty())?;
    let count = membership(&app, &settings, &tags)?.len();
    let json = serde_json::to_string(&settings).map_err(ApiError::internal)?;
    if app
        .db
        .execute(
            "UPDATE local_libraries SET slug=?,settings=? WHERE id=?",
            params![settings.slug, json, id],
        )
        .map_err(ApiError::internal)?
        == 0
    {
        return Err(ApiError::missing("库不存在"));
    }
    Ok(Json(Library {
        id,
        settings,
        count,
    }))
}

pub(super) async fn remove(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<i64>,
) -> Result<StatusCode, ApiError> {
    let app = state.lock().unwrap();
    app.db
        .execute("DELETE FROM local_libraries WHERE id=?", [id])
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn entries(
    State(state): State<Shared>,
    RoutePath(id): RoutePath<i64>,
) -> ApiResult<Entries> {
    const LIMIT: usize = 1000;
    let app = state.lock().unwrap();
    let settings = config(&app.db, id)?.ok_or_else(|| ApiError::missing("库不存在"))?;
    let tags = tags_for(&app, !settings.note_tag_groups.is_empty())?;
    let mut members = membership(&app, &settings, &tags)?;
    let truncated = members.len() > LIMIT;
    let mut query = app
        .db
        .prepare("SELECT id,title,path,state FROM documents ORDER BY title,id")
        .map_err(ApiError::internal)?;
    let rows = query
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(ApiError::internal)?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, title, path, status) = row.map_err(ApiError::internal)?;
        let Some(sources) = members.remove(&id) else {
            continue;
        };
        let path_value = Path::new(&path);
        let metadata = path_value
            .canonicalize()
            .ok()
            .filter(|candidate| candidate == path_value)
            .and_then(|candidate| candidate.metadata().ok())
            .filter(|meta| meta.is_file());
        let size = metadata.as_ref().map(|meta| meta.len());
        let modified_at = metadata
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|time| time.as_millis().try_into().ok());
        let format = Format::detect(path_value).map(Format::key);
        entries.push(Entry {
            id,
            title,
            path,
            status,
            format,
            sources,
            modified_at,
            size,
        });
        if entries.len() == LIMIT {
            break;
        }
    }
    Ok(Json(Entries { entries, truncated }))
}

pub(super) fn agent_metadata(
    db: &Connection,
    id: i64,
) -> Result<Option<(String, String, String)>, ApiError> {
    Ok(config(db, id)?.map(|s| (s.name, s.slug, s.description)))
}
