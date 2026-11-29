use crate::{privacy::Protection, ApiError};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const PAGE_ITEMS: usize = 20;
const PAGE_CHARS: usize = 20_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileData {
    schema: u64,
    clip_id: String,
    carrier: String,
    items: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(rename = "type")]
    kind: Kind,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    anchor: Option<Anchor>,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Highlight,
    Note,
    Comment,
}
#[derive(Deserialize)]
struct Anchor {
    quote: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Page {
    shown: Vec<Shown>,
    total: usize,
    has_more: bool,
    next_annotations_offset: Option<usize>,
}
#[derive(Serialize)]
struct Shown {
    id: String,
    #[serde(rename = "type")]
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    lost: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    text_truncated: bool,
}

fn load(path: &str) -> Result<Vec<Item>, ApiError> {
    let path = Path::new(path);
    if path.canonicalize().ok().as_deref() != Some(path) {
        return Ok(Vec::new());
    }
    let Some(stem) = path.file_stem() else {
        return Ok(Vec::new());
    };
    let mut name = stem.to_os_string();
    name.push(".annotations.json");
    let sidecar = path.with_file_name(name);
    let meta = match std::fs::symlink_metadata(&sidecar) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BYTES => meta,
        Ok(_) => return Err(ApiError::bad("批注文件不可读取或过大")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(ApiError::bad("批注文件不可读取")),
    };
    let mut file = File::open(&sidecar).map_err(|_| ApiError::bad("批注文件不可读取"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file
            .metadata()
            .map_err(|_| ApiError::bad("批注文件不可读取"))?;
        if opened.dev() != meta.dev() || opened.ino() != meta.ino() || !opened.is_file() {
            return Err(ApiError::bad("批注文件不可读取"));
        }
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ApiError::bad("批注文件不可读取"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ApiError::bad("批注文件过大"));
    }
    let data: FileData =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::bad("批注文件格式无效"))?;
    if data.schema != 1
        || data.clip_id.is_empty()
        || data.carrier.is_empty()
        || data.items.iter().any(|item| {
            item.id.trim().is_empty()
                || item.id.len() > 256
                || item
                    .author
                    .as_deref()
                    .is_some_and(|author| author != "user")
        })
    {
        return Err(ApiError::bad("批注文件格式无效"));
    }
    Ok(data.items)
}

pub(super) fn matches(
    path: &str,
    needle: &str,
    protection: &mut Protection,
) -> Result<Option<String>, ApiError> {
    for item in load(path)? {
        if item.kind == Kind::Highlight {
            continue;
        }
        if let Some(mut text) = item.text {
            protection.mask_document(path, &mut String::new(), &mut text);
            if crate::query_matches(&text, needle) {
                return Ok(Some(text));
            }
        }
    }
    Ok(None)
}

pub(super) fn page(
    path: &str,
    body: &str,
    offset: usize,
    protection: &mut Protection,
) -> Result<Page, ApiError> {
    let items = load(path)?;
    let total = items.len();
    if offset > total {
        return Err(ApiError::bad("批注偏移超出范围"));
    }
    let mut shown = Vec::new();
    let mut remaining = PAGE_CHARS;
    for item in items.into_iter().skip(offset).take(PAGE_ITEMS) {
        if remaining == 0 {
            break;
        }
        let raw_quote = item.anchor.and_then(|anchor| anchor.quote);
        let line = raw_quote.as_ref().filter(|q| !q.is_empty()).and_then(|q| {
            let mut found = body.match_indices(q);
            let first = found.next();
            if found.next().is_some() {
                None
            } else {
                first.map(|(at, _)| body[..at].bytes().filter(|b| *b == b'\n').count() + 1)
            }
        });
        let lost = item.kind != Kind::Comment && line.is_none();
        let mut quote = raw_quote;
        let mut text = item.text;
        for value in [&mut quote, &mut text].into_iter().flatten() {
            protection.mask_document(path, &mut String::new(), value);
        }
        if let Some(value) = &mut quote {
            *value = value.chars().take(120.min(remaining)).collect();
            remaining -= value.chars().count();
        }
        let mut text_truncated = false;
        if let Some(value) = &mut text {
            text_truncated = value.chars().count() > remaining;
            *value = value.chars().take(remaining).collect();
            remaining -= value.chars().count();
        }
        shown.push(Shown {
            id: item.id,
            kind: item.kind,
            text,
            quote,
            line,
            lost,
            text_truncated,
        });
    }
    let next = offset + shown.len();
    Ok(Page {
        shown,
        total,
        has_more: next < total,
        next_annotations_offset: (next < total).then_some(next),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::{json, Value};

    fn protection() -> Protection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL);")
            .unwrap();
        crate::privacy::register(&db).unwrap();
        Protection::load(&db).unwrap()
    }

    fn item(kind: &str, text: &str, quote: &str) -> Value {
        json!({"id":"00000000-0000-4000-8000-000000000001", "type":kind, "text":text, "author":"user", "anchor":{"quote":quote}})
    }

    #[test]
    fn reads_live_sidecar_pages_masks_and_tracks_lost_anchors() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        let doc = dir.join("example.md");
        std::fs::write(&doc, "first\nquoted text\n").unwrap();
        let sidecar = dir.join("example.annotations.json");
        let mut items = vec![
            item("note", "password=secretvalue", "quoted text"),
            item("highlight", "", "missing"),
        ];
        items.extend((0..20).map(|_| item("comment", "searchable", "")));
        let write = |items: &Vec<Value>| {
            std::fs::write(
                &sidecar,
                serde_json::to_vec(
                    &json!({"schema":1,"clipId":"synthetic","carrier":"ignored.md","items":items}),
                )
                .unwrap(),
            )
            .unwrap()
        };
        write(&items);
        let path = doc.to_str().unwrap();
        let page =
            serde_json::to_value(page(path, "first\nquoted text\n", 0, &mut protection()).unwrap())
                .unwrap();
        assert_eq!(page["total"], 22);
        assert_eq!(page["shown"].as_array().unwrap().len(), 20);
        assert_eq!(page["shown"][0]["line"], 2);
        assert!(!page.to_string().contains("secretvalue"));
        assert_eq!(page["shown"][1]["lost"], true);
        assert_eq!(page["next_annotations_offset"], 20);
        assert_eq!(
            serde_json::to_value(super::page(path, "", 22, &mut protection()).unwrap()).unwrap()
                ["shown"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert!(super::page(path, "", 23, &mut protection()).is_err());
        assert!(matches(path, "searchable", &mut protection())
            .unwrap()
            .is_some());
        assert!(matches(path, "quoted text", &mut protection())
            .unwrap()
            .is_none());
        items.clear();
        write(&items);
        assert!(matches(path, "searchable", &mut protection())
            .unwrap()
            .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_and_unknown_schema() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        let doc = dir.join("example.md");
        std::fs::write(&doc, "body").unwrap();
        let sidecar = dir.join("example.annotations.json");
        let other = dir.join("other.json");
        std::fs::write(&other, "{}").unwrap();
        std::os::unix::fs::symlink(&other, &sidecar).unwrap();
        assert!(load(doc.to_str().unwrap()).is_err());
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::write(
            &sidecar,
            br#"{"schema":2,"clipId":"x","carrier":"x","items":[]}"#,
        )
        .unwrap();
        assert!(load(doc.to_str().unwrap()).is_err());
    }
}
