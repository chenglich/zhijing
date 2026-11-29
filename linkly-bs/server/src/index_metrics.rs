use super::{agent, models, semantic, ApiError, ApiResult, Shared};
use axum::{extract::State, Json};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

#[derive(Serialize)]
pub(super) struct Metrics {
    discovered: i64,
    pending: i64,
    processed: i64,
    failed: i64,
    formats: Vec<FormatCount>,
    coverage: Coverage,
    semantic: Semantic,
    sampled_at: String,
    updated_at: Option<String>,
}
#[derive(Serialize)]
struct FormatCount {
    extension: String,
    count: i64,
}
#[derive(Serialize)]
struct Coverage {
    filename: i64,
    fulltext: i64,
    semantic: i64,
    outline: i64,
}
#[derive(Serialize)]
struct Semantic {
    enabled: bool,
    status: String,
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS index_outline_coverage(document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,revision INTEGER NOT NULL,has_outline INTEGER NOT NULL); CREATE TABLE IF NOT EXISTS index_update_clock(id INTEGER PRIMARY KEY CHECK(id=1),updated_at TEXT); INSERT OR IGNORE INTO index_update_clock VALUES(1,NULL);")
}

pub(super) fn record_index_update(db: &Connection) -> rusqlite::Result<()> {
    let now = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    db.execute(
        "UPDATE index_update_clock SET updated_at=? WHERE id=1",
        [now],
    )?;
    Ok(())
}

fn refresh_outlines(db: &Connection) -> rusqlite::Result<()> {
    let mut statement = db.prepare("SELECT d.id,d.path,d.revision,coalesce(d.body,'') FROM documents d LEFT JOIN index_outline_coverage c ON c.document_id=d.id WHERE d.state='ready' AND (lower(d.path) GLOB '*.md' OR lower(d.path) GLOB '*.mdx' OR lower(d.path) GLOB '*.markdown') AND (c.document_id IS NULL OR c.revision<>d.revision)")?;
    let rows = statement.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (id, path, revision, body) = row?;
        db.execute("INSERT INTO index_outline_coverage VALUES(?,?,?) ON CONFLICT(document_id) DO UPDATE SET revision=excluded.revision,has_outline=excluded.has_outline", params![id, revision, agent::markdown_has_outline(&path, &body)])?;
    }
    Ok(())
}

fn snapshot(db: &Connection) -> Result<Metrics, ApiError> {
    refresh_outlines(db).map_err(ApiError::internal)?;
    let (discovered, pending, processed, failed, fulltext): (i64, i64, i64, i64, i64) = db.query_row("SELECT count(*),coalesce(sum(state='pending'),0),coalesce(sum(state='ready'),0),coalesce(sum(state='failed'),0),coalesce(sum(state='ready' AND length(trim(coalesce(body,'')))>0),0) FROM documents", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(ApiError::internal)?;
    let outline = db.query_row("SELECT count(*) FROM documents d JOIN index_outline_coverage c ON c.document_id=d.id AND c.revision=d.revision WHERE d.state='ready' AND c.has_outline=1", [], |r| r.get(0)).map_err(ApiError::internal)?;
    let mut statement = db
        .prepare("SELECT path FROM documents")
        .map_err(ApiError::internal)?;
    let paths = statement
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(ApiError::internal)?;
    let mut counts = BTreeMap::new();
    for path in paths {
        let path = path.map_err(ApiError::internal)?;
        let extension = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("其他")
            .to_ascii_uppercase();
        *counts.entry(extension).or_insert(0i64) += 1;
    }
    let mut formats: Vec<_> = counts
        .into_iter()
        .map(|(extension, count)| FormatCount { extension, count })
        .collect();
    formats.sort_by(|a, b| b.count.cmp(&a.count).then(a.extension.cmp(&b.extension)));
    let config = models::load(db)?;
    let (indexed, _) = semantic::coverage(db, &config, None)?;
    Ok(Metrics {
        discovered,
        pending,
        processed,
        failed,
        formats,
        coverage: Coverage {
            filename: discovered,
            fulltext,
            semantic: i64::try_from(indexed).map_err(ApiError::internal)?,
            outline,
        },
        semantic: Semantic {
            enabled: config.enabled,
            status: if config.enabled {
                config.status
            } else {
                "disabled".into()
            },
        },
        updated_at: db
            .query_row(
                "SELECT updated_at FROM index_update_clock WHERE id=1",
                [],
                |r| r.get(0),
            )
            .map_err(ApiError::internal)?,
        sampled_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(ApiError::internal)?,
    })
}

pub(super) async fn get(State(state): State<Shared>) -> ApiResult<Metrics> {
    Ok(Json(snapshot(&state.lock().unwrap().db)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_metrics_does_not_pretend_the_index_was_updated() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::open_app(&dir.path().join("data")).unwrap();
        record_index_update(&app.db).unwrap();
        let before = snapshot(&app.db).unwrap();
        assert!(before.updated_at.is_some());
        assert_eq!(snapshot(&app.db).unwrap().updated_at, before.updated_at);
    }

    #[test]
    fn metrics_follow_document_state_revision_and_outline_rules() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::open_app(&dir.path().join("data")).unwrap();
        register(&app.db).unwrap();
        for (id, path, body, state) in [
            (101, "/fixture/a.md", "# Heading\nbody", "ready"),
            (102, "/fixture/b.MDX", "```\n# code heading\n```", "ready"),
            (103, "/fixture/c.txt", "", "ready"),
            (104, "/fixture/d.pdf", "", "pending"),
            (105, "/fixture/e.wav", "", "failed"),
        ] {
            app.db.execute("INSERT INTO documents(id,path,title,source_hash,body,state) VALUES(?,?,?,'fixture',?,?)", params![id,path,path,body,state]).unwrap();
        }
        let metrics = snapshot(&app.db).unwrap();
        assert_eq!(
            (
                metrics.discovered,
                metrics.processed,
                metrics.pending,
                metrics.failed
            ),
            (5, 3, 1, 1)
        );
        assert_eq!(
            (
                metrics.coverage.filename,
                metrics.coverage.fulltext,
                metrics.coverage.outline
            ),
            (5, 2, 1)
        );
        assert_eq!(metrics.formats.iter().map(|v| v.count).sum::<i64>(), 5);
        app.db
            .execute(
                "UPDATE documents SET revision=revision+1,body='plain text' WHERE id=101",
                [],
            )
            .unwrap();
        assert_eq!(snapshot(&app.db).unwrap().coverage.outline, 0);
        app.db
            .execute(
                "UPDATE documents SET revision=revision+1,body='# new heading' WHERE id=102",
                [],
            )
            .unwrap();
        assert_eq!(snapshot(&app.db).unwrap().coverage.outline, 1);
        app.db
            .execute(
                "UPDATE documents SET revision=revision+1,state='pending',body=NULL WHERE id=102",
                [],
            )
            .unwrap();
        assert_eq!(snapshot(&app.db).unwrap().coverage.outline, 0);
    }
}
