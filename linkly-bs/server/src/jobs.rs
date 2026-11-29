use super::{enhancements, extraction, media, notes, source_snapshot, strategy, App, Shared};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone)]
struct Ticket {
    id: i64,
    path: PathBuf,
    hash: String,
    revision: i64,
    generation: i64,
    policy: enhancements::Settings,
    permit: Option<strategy::Permit>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Processing {
    pub status: String,
    pub error_code: Option<String>,
    pub page_count: Option<i64>,
    pub ocr_count: i64,
    pub cached_pages: i64,
    pub truncated: bool,
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS extraction_generation(id INTEGER PRIMARY KEY CHECK(id=1),generation INTEGER NOT NULL); INSERT OR IGNORE INTO extraction_generation VALUES(1,0);
    CREATE TABLE IF NOT EXISTS extraction_meta(document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,status TEXT NOT NULL,error_code TEXT,page_count INTEGER,ocr_count INTEGER NOT NULL DEFAULT 0,cached_pages INTEGER NOT NULL DEFAULT 0,truncated INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS extraction_pages(document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,source_hash TEXT NOT NULL,generation INTEGER NOT NULL,page INTEGER NOT NULL,method TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(document_id,source_hash,generation,page));")
}
pub(super) fn metadata(db: &Connection, id: i64) -> rusqlite::Result<Option<Processing>> {
    db.query_row("SELECT status,error_code,page_count,ocr_count,cached_pages,truncated FROM extraction_meta WHERE document_id=?",[id],|r| Ok(Processing { status:r.get(0)?,error_code:r.get(1)?,page_count:r.get(2)?,ocr_count:r.get(3)?,cached_pages:r.get(4)?,truncated:r.get(5)? })).optional()
}
fn claim(app: &mut App) -> rusqlite::Result<Option<Ticket>> {
    if app.paused {
        return Ok(None);
    }
    if strategy::decision(app).permit.is_some() {
        let tx = app.db.unchecked_transaction()?;
        tx.execute("UPDATE documents SET state='pending' WHERE id IN (SELECT document_id FROM extraction_meta WHERE error_code='BATTERY_PAUSED') OR id IN (SELECT p.document_id FROM extraction_pages p JOIN documents d ON d.id=p.document_id WHERE method='waiting_power' AND p.source_hash=d.source_hash AND p.generation=(SELECT generation FROM extraction_generation WHERE id=1))",[])?;
        tx.execute(
            "DELETE FROM extraction_pages WHERE method='waiting_power'",
            [],
        )?;
        tx.execute("UPDATE extraction_meta SET status='queued',error_code=NULL WHERE error_code='BATTERY_PAUSED'",[])?;
        tx.commit()?;
    }
    let permit = strategy::decision(app).permit;
    let policy = enhancements::load(&app.db)?;
    let generation = app.db.query_row(
        "SELECT generation FROM extraction_generation WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    let ticket=app.db.query_row("SELECT d.id,d.path,d.source_hash,d.revision FROM documents d WHERE d.state='pending' AND NOT EXISTS (SELECT 1 FROM extraction_meta m WHERE m.document_id=d.id AND m.status='paused' AND m.error_code='BATTERY_PAUSED') AND EXISTS (SELECT 1 FROM root_documents rd JOIN roots r ON r.id=rd.root_id WHERE rd.document_id=d.id AND r.status='ready') ORDER BY CASE WHEN ?1 THEN 0 WHEN lower(d.path) GLOB '*.png' OR lower(d.path) GLOB '*.jpg' OR lower(d.path) GLOB '*.jpeg' OR lower(d.path) GLOB '*.bmp' OR lower(d.path) GLOB '*.webp' THEN 2 WHEN lower(d.path) GLOB '*.pdf' OR lower(d.path) GLOB '*.mp3' OR lower(d.path) GLOB '*.wav' OR lower(d.path) GLOB '*.m4a' OR lower(d.path) GLOB '*.flac' OR lower(d.path) GLOB '*.aac' OR lower(d.path) GLOB '*.ogg' OR lower(d.path) GLOB '*.mp4' OR lower(d.path) GLOB '*.mov' OR lower(d.path) GLOB '*.mkv' OR lower(d.path) GLOB '*.webm' THEN 1 ELSE 0 END, CASE WHEN d.id>?2 THEN 0 ELSE 1 END,d.id LIMIT 1",params![permit.is_some(),app.extraction_cursor],|r|Ok(Ticket { id:r.get(0)?,path:PathBuf::from(r.get::<_,String>(1)?),hash:r.get(2)?,revision:r.get(3)?,generation,policy,permit })).optional()?;
    if let Some(ticket) = &ticket {
        app.extraction_cursor = ticket.id;
    }
    Ok(ticket)
}
fn valid(app: &App, t: &Ticket) -> bool {
    if app.paused {
        return false;
    }
    let q=app.db.query_row("SELECT EXISTS(SELECT 1 FROM documents d WHERE id=?1 AND path=?2 AND source_hash=?3 AND revision=?4 AND state='pending' AND EXISTS (SELECT 1 FROM root_documents rd JOIN roots r ON r.id=rd.root_id WHERE rd.document_id=d.id AND r.status='ready')) AND (SELECT generation FROM extraction_generation WHERE id=1)=?5 AND (SELECT revision FROM enhancement_settings WHERE id=1)=?6",params![t.id,t.path.to_string_lossy(),t.hash,t.revision,t.generation,t.policy.revision],|r|r.get(0));
    q.unwrap_or(false)
}
fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let m = fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}
fn matching(t: &Ticket) -> bool {
    fs::canonicalize(&t.path).ok().as_deref() == Some(t.path.as_path())
        && source_snapshot(&t.path)
            .ok()
            .flatten()
            .is_some_and(|snapshot| snapshot.hash == t.hash)
}
fn record(
    app: &mut App,
    t: &Ticket,
    status: &str,
    code: Option<&str>,
    count: Option<u32>,
) -> rusqlite::Result<()> {
    app.db.execute("INSERT INTO extraction_meta(document_id,status,error_code,page_count,ocr_count,cached_pages,truncated) VALUES(?1,?2,?3,?4,(SELECT COUNT(*) FROM extraction_pages WHERE document_id=?1 AND source_hash=?5 AND generation=?6 AND method='ocr'),(SELECT COUNT(*) FROM extraction_pages WHERE document_id=?1 AND source_hash=?5 AND generation=?6),?7) ON CONFLICT(document_id) DO UPDATE SET status=excluded.status,error_code=excluded.error_code,page_count=excluded.page_count,ocr_count=excluded.ocr_count,cached_pages=excluded.cached_pages,truncated=excluded.truncated",params![t.id,status,code,count,t.hash,t.generation,matches!(code,Some("PAGE_LIMIT"|"OUTPUT_LIMIT"|"RENDER_LIMIT"|"OCR_PAGE_LIMIT"))])?;
    Ok(())
}
fn commit_body(app: &App, id: i64, body: &str) -> rusqlite::Result<()> {
    app.db.execute("UPDATE documents SET revision=revision+CASE WHEN body IS NOT ?1 THEN 1 ELSE 0 END,body=?1,state='ready' WHERE id=?2", params![body,id])?;
    Ok(())
}

pub(super) fn work(state: &Shared) -> Result<bool, Box<dyn std::error::Error>> {
    let Some(t) = claim(&mut state.lock().unwrap())? else {
        return Ok(false);
    };
    let Some(source) = source_snapshot(&t.path)? else {
        return Ok(false);
    };
    if fs::canonicalize(&t.path).ok().as_deref() != Some(t.path.as_path()) || source.hash != t.hash
    {
        return Ok(false);
    }
    let initial = stamp(&t.path);
    let sidecar_stamps = [
        stamp(&t.path.with_extension("srt")),
        stamp(&t.path.with_extension("vtt")),
    ];
    let bytes = source.bytes;
    let dir = tempfile::tempdir()?;
    let snapshot = dir.path().join("source");
    fs::write(&snapshot, &bytes)?;
    let cancel = || {
        stamp(&t.path) != initial
            || [
                stamp(&t.path.with_extension("srt")),
                stamp(&t.path.with_extension("vtt")),
            ] != sidecar_stamps
            || !state.lock().map(|a| valid(&a, &t)).unwrap_or(false)
    };
    let enhancement_cancel = || {
        t.permit.is_none_or(|p| {
            !state
                .lock()
                .map(|a| strategy::current(&a, p))
                .unwrap_or(false)
        })
    };
    let expensive_cancel = || cancel() || enhancement_cancel();
    let is_pdf = t
        .path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"));
    if is_pdf {
        let count = match extraction::pdf::page_count(&snapshot, &cancel) {
            Ok(n) => n,
            Err("CANCELLED") => return Ok(false),
            Err(e) => {
                if matching(&t) {
                    let mut app = state.lock().unwrap();
                    if valid(&app, &t) {
                        record(&mut app, &t, "failed", Some(e), None)?;
                        app.db.execute(
                            "UPDATE documents SET state='failed',body=NULL WHERE id=?",
                            [t.id],
                        )?;
                        app.index_dirty = true;
                    }
                }
                return Ok(true);
            }
        };
        let next = {
            let app = state.lock().unwrap();
            if !valid(&app, &t) {
                return Ok(false);
            };
            (1..=count).find(|p| !app.db.query_row("SELECT EXISTS(SELECT 1 FROM extraction_pages WHERE document_id=? AND source_hash=? AND generation=? AND page=?)",params![t.id,t.hash,t.generation,p],|r|r.get::<_,bool>(0)).unwrap_or(false))
        };
        if let Some(page) = next {
            let used: i64 = {
                let app = state.lock().unwrap();
                app.db.query_row("SELECT COUNT(*) FROM extraction_pages WHERE document_id=? AND source_hash=? AND generation=? AND method='ocr'",params![t.id,t.hash,t.generation],|r|r.get(0))?
            };
            let result = extraction::pdf::page(
                &snapshot,
                page,
                t.policy.ocr_enabled,
                used < 20,
                dir.path(),
                &cancel,
                &enhancement_cancel,
            );
            if !matching(&t) {
                return Ok(false);
            }
            let mut app = state.lock().unwrap();
            if !valid(&app, &t) {
                return Ok(false);
            }
            match result {
                Ok((mut body, mut method)) => {
                    if method == "ocr" && t.permit.is_none_or(|p| !strategy::current(&app, p)) {
                        body.clear();
                        method = "waiting_power";
                    }
                    app.db.execute(
                        "INSERT OR REPLACE INTO extraction_pages VALUES(?,?,?,?,?,?)",
                        params![t.id, t.hash, t.generation, page, method, body],
                    )?;
                    record(&mut app, &t, "processing", None, Some(count))?;
                }
                Err("CANCELLED") => return Ok(false),
                Err(e) => {
                    record(&mut app, &t, "failed", Some(e), Some(count))?;
                    app.db.execute(
                        "UPDATE documents SET state='failed',body=NULL WHERE id=?",
                        [t.id],
                    )?;
                    app.index_dirty = true;
                }
            }
        } else {
            if !matching(&t) {
                return Ok(false);
            }
            let mut app = state.lock().unwrap();
            if !valid(&app, &t) {
                return Ok(false);
            }
            let (body, waiting, limited, power_waiting) = {
                let mut q=app.db.prepare("SELECT body,method FROM extraction_pages WHERE document_id=? AND source_hash=? AND generation=? ORDER BY page")?;
                let rows = q
                    .query_map(params![t.id, t.hash, t.generation], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let waiting = rows.iter().any(|(_, m)| m == "waiting_ocr");
                let limited = rows.iter().any(|(_, m)| m == "ocr_limit");
                let power_waiting = rows.iter().any(|(_, m)| m == "waiting_power");
                (
                    rows.into_iter()
                        .map(|(s, _)| s)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    waiting,
                    limited,
                    power_waiting,
                )
            };
            if body.len() > super::MAX_FILE_BYTES as usize {
                record(&mut app, &t, "failed", Some("OUTPUT_LIMIT"), Some(count))?;
                app.db.execute(
                    "UPDATE documents SET state='failed',body=NULL WHERE id=?",
                    [t.id],
                )?;
            } else {
                record(
                    &mut app,
                    &t,
                    if waiting || limited || power_waiting {
                        "partial"
                    } else {
                        "complete"
                    },
                    if power_waiting {
                        Some("BATTERY_PAUSED")
                    } else if waiting {
                        Some("OCR_DISABLED")
                    } else if limited {
                        Some("OCR_PAGE_LIMIT")
                    } else {
                        None
                    },
                    Some(count),
                )?;
                commit_body(&app, t.id, &body)?;
            }
            app.index_dirty = true;
        }
    } else if matches!(
        extraction::Format::detect(&t.path),
        Some(extraction::Format::Audio | extraction::Format::Video)
    ) {
        let is_audio = matches!(
            extraction::Format::detect(&t.path),
            Some(extraction::Format::Audio)
        );
        let ext = t.path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let result = media::extract(
            &bytes,
            ext,
            source.sidecar.as_deref(),
            if is_audio {
                t.policy.audio_transcription
            } else {
                t.policy.video_transcription
            },
            &cancel,
            &enhancement_cancel,
        );
        if !matching(&t) {
            return Ok(false);
        }
        let mut app = state.lock().unwrap();
        if !valid(&app, &t) {
            return Ok(false);
        }
        let result = match result {
            Ok(result)
                if result.method == "asr"
                    && t.permit.is_none_or(|p| !strategy::current(&app, p)) =>
            {
                Err("BATTERY_PAUSED")
            }
            Err("CANCELLED") if t.permit.is_none_or(|p| !strategy::current(&app, p)) => {
                Err("BATTERY_PAUSED")
            }
            result => result,
        };
        match result {
            Err("BATTERY_PAUSED") => {
                record(&mut app, &t, "paused", Some("BATTERY_PAUSED"), None)?;
            }
            Ok(result) => {
                commit_body(&app, t.id, &result.text)?;
                let _method = result.method;
                record(&mut app, &t, "complete", None, None)?;
            }
            Err("CANCELLED") => return Ok(false),
            Err(error) => {
                app.db.execute(
                    "UPDATE documents SET body=NULL,state='failed' WHERE id=?",
                    [t.id],
                )?;
                record(&mut app, &t, "failed", Some(error), None)?;
            }
        }
        app.index_dirty = true;
    } else {
        let is_image = matches!(
            extraction::Format::detect(&t.path),
            Some(extraction::Format::Image)
        );
        let output = if is_image && (!t.policy.ocr_enabled || enhancement_cancel()) {
            None
        } else if is_image {
            extraction::image_ocr_cancellable(bytes, &expensive_cancel)
        } else {
            extraction::text(&t.path, bytes)
        };
        if !matching(&t) {
            return Ok(false);
        }
        let mut app = state.lock().unwrap();
        if !valid(&app, &t) {
            return Ok(false);
        }
        if is_image && t.policy.ocr_enabled && t.permit.is_none_or(|p| !strategy::current(&app, p))
        {
            record(&mut app, &t, "paused", Some("BATTERY_PAUSED"), None)?;
            return Ok(true);
        }
        match output {
            Some(body) => {
                let body = if t.path.starts_with(app.data_dir.join(notes::DIRECTORY)) {
                    notes::index_body(&body)
                } else {
                    &body
                };
                commit_body(&app, t.id, body)?;
                record(&mut app, &t, "complete", None, None)?;
            }
            None => {
                let code = if is_image && !t.policy.ocr_enabled {
                    "OCR_DISABLED"
                } else {
                    "EXTRACTION_FAILED"
                };
                app.db.execute(
                    "UPDATE documents SET body=NULL,state='failed' WHERE id=?",
                    [t.id],
                )?;
                record(&mut app, &t, "failed", Some(code), None)?;
            }
        }
        app.index_dirty = true;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery_text_passes_many_earlier_images_in_one_turn() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("source");
        fs::create_dir(&root).unwrap();
        let mut app = super::super::open_app(&dir.path().join("data")).unwrap();
        app.db
            .execute(
                "INSERT INTO roots(id,path,status) VALUES(100,?,'ready')",
                [root.to_str().unwrap()],
            )
            .unwrap();
        for id in 1..=65 {
            let path = root.join(if id == 65 {
                "last.txt".into()
            } else {
                format!("{id}.png")
            });
            fs::write(&path, "text follows many image tasks").unwrap();
            let path = fs::canonicalize(path).unwrap();
            let hash = source_snapshot(&path).unwrap().unwrap().hash;
            app.db.execute("INSERT INTO documents(id,path,title,source_hash,state) VALUES(?,?,?,?,'pending')",params![id,path.to_str().unwrap(),"test",hash]).unwrap();
            app.db
                .execute("INSERT INTO root_documents VALUES(100,?)", [id])
                .unwrap();
        }
        app.host.power = strategy::Power::Battery;
        app.db
            .execute("UPDATE strategy_settings SET battery_saver=1", [])
            .unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        assert!(work(&state).unwrap());
        assert_eq!(
            metadata(&state.lock().unwrap().db, 65)
                .unwrap()
                .unwrap()
                .status,
            "complete"
        );
    }

    #[test]
    fn battery_waiting_image_does_not_starve_text_or_subtitles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("source");
        fs::create_dir(&root).unwrap();
        image::RgbImage::new(32, 32)
            .save(root.join("first.png"))
            .unwrap();
        fs::write(root.join("second.txt"), "basic text remains available").unwrap();
        fs::write(root.join("third.wav"), "media with a valid sidecar").unwrap();
        fs::write(
            root.join("third.srt"),
            "1\n00:00:00,000 --> 00:00:01,000\nsubtitles remain available\n",
        )
        .unwrap();
        let mut app = super::super::open_app(&dir.path().join("data")).unwrap();
        app.db
            .execute(
                "INSERT INTO roots(id,path,status) VALUES(100,?,'ready')",
                [root.to_str().unwrap()],
            )
            .unwrap();
        for (id, name) in [(100, "first.png"), (101, "second.txt"), (102, "third.wav")] {
            let path = fs::canonicalize(root.join(name)).unwrap();
            let hash = source_snapshot(&path).unwrap().unwrap().hash;
            app.db.execute("INSERT INTO documents(id,path,title,source_hash,state) VALUES(?,?,?,?,'pending')",params![id,path.to_str().unwrap(),name,hash]).unwrap();
            app.db
                .execute("INSERT INTO root_documents VALUES(100,?)", [id])
                .unwrap();
        }
        app.db
            .execute("UPDATE strategy_settings SET battery_saver=1", [])
            .unwrap();
        app.host.power = strategy::Power::Battery;
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        for _ in 0..3 {
            assert!(work(&state).unwrap());
        }
        assert!(!work(&state).unwrap());
        {
            let mut app = state.lock().unwrap();
            assert_eq!(metadata(&app.db, 100).unwrap().unwrap().status, "paused");
            for id in [101, 102] {
                assert_eq!(metadata(&app.db, id).unwrap().unwrap().status, "complete");
            }
            let body: String = app
                .db
                .query_row("SELECT body FROM documents WHERE id=102", [], |r| r.get(0))
                .unwrap();
            assert!(body.contains("subtitles remain available"));
            app.host.power = strategy::Power::Ac;
            app.host.power_generation += 1;
        }
        assert!(work(&state).unwrap());
        assert_eq!(
            metadata(&state.lock().unwrap().db, 100)
                .unwrap()
                .unwrap()
                .status,
            "complete"
        );
        assert!(!work(&state).unwrap());
    }
    #[test]
    fn changed_extracted_body_invalidates_semantic_coverage() {
        let dir = tempfile::tempdir().unwrap();
        let app = super::super::open_app(&dir.path().join("data")).unwrap();
        app.db
            .execute("INSERT INTO roots(id,path) VALUES(100,'/fixture')", [])
            .unwrap();
        app.db.execute("INSERT INTO documents(id,path,title,source_hash,state) VALUES(101,'/fixture/sample.pdf','sample.pdf','fixture','pending')", []).unwrap();
        app.db
            .execute("INSERT INTO root_documents VALUES(100,101)", [])
            .unwrap();
        commit_body(&app, 101, "native partial body").unwrap();
        let revision: i64 = app
            .db
            .query_row("SELECT revision FROM documents WHERE id=101", [], |r| {
                r.get(0)
            })
            .unwrap();
        let mut config = super::super::models::load(&app.db).unwrap();
        config.space_id = Some("test-space".into());
        super::super::models::save(&app.db, &config).unwrap();
        let privacy = super::super::semantic::privacy_hash(&app.db).unwrap();
        app.db
            .execute(
                "INSERT INTO semantic_documents VALUES(101,'test-space',?,'partial-hash',?,1,0)",
                params![revision, privacy],
            )
            .unwrap();
        assert_eq!(
            super::super::semantic::coverage(&app.db, &config, None).unwrap(),
            (1, 1)
        );
        commit_body(&app, 101, "native partial body").unwrap();
        assert_eq!(
            super::super::semantic::coverage(&app.db, &config, None).unwrap(),
            (1, 1)
        );
        commit_body(&app, 101, "native and newly OCRed full body").unwrap();
        let changed: i64 = app
            .db
            .query_row("SELECT revision FROM documents WHERE id=101", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(changed > revision);
        assert_eq!(
            super::super::semantic::coverage(&app.db, &config, None).unwrap(),
            (0, 1)
        );
    }

    #[test]
    fn battery_pdf_keeps_native_text_and_recovers_only_waiting_pages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("source");
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.audit/06-fixtures/mixed-scanned-native.pdf");
        fs::copy(&fixture, root.join("mixed.pdf")).unwrap();
        let original = fs::read(&fixture).unwrap();
        let mut app = super::super::open_app(&dir.path().join("data")).unwrap();
        app.db
            .execute(
                "INSERT INTO roots(id,path,status) VALUES(100,?,'ready')",
                [root.to_str().unwrap()],
            )
            .unwrap();
        app.scan().unwrap();
        app.db
            .execute("UPDATE strategy_settings SET battery_saver=1", [])
            .unwrap();
        app.host.power = strategy::Power::Battery;
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        for _ in 0..3 {
            assert!(work(&state).unwrap());
        }
        {
            let mut app = state.lock().unwrap();
            let body: String = app
                .db
                .query_row("SELECT body FROM documents WHERE id=1", [], |r| r.get(0))
                .unwrap();
            assert!(body.contains("PEACH"));
            assert!(!body.contains("ORCHID"));
            let meta = metadata(&app.db, 1).unwrap().unwrap();
            assert_eq!(meta.status, "partial");
            assert_eq!(meta.error_code.as_deref(), Some("BATTERY_PAUSED"));
            assert_eq!(meta.ocr_count, 0);
            app.host.power = strategy::Power::Ac;
            app.host.power_generation += 1;
        }
        assert!(work(&state).unwrap());
        assert!(work(&state).unwrap());
        assert!(!work(&state).unwrap());
        let app = state.lock().unwrap();
        let meta = metadata(&app.db, 1).unwrap().unwrap();
        assert_eq!(meta.status, "complete");
        assert_eq!(meta.cached_pages, 2);
        assert_eq!(meta.ocr_count, 1);
        let body: String = app
            .db
            .query_row("SELECT body FROM documents WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert!(body.find("ORCHID") < body.find("PEACH"));
        assert_eq!(fs::read(root.join("mixed.pdf")).unwrap(), original);
    }

    #[test]
    fn rebuild_generation_invalidates_ticket() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let mut app = super::super::open_app(&data).unwrap();
        let path = dir.path().join("source.txt");
        fs::write(&path, "hello").unwrap();
        let path = fs::canonicalize(path).unwrap();
        let hash = source_snapshot(&path).unwrap().unwrap().hash;
        app.db
            .execute(
                "INSERT INTO roots(id,path,status) VALUES(100,?,'ready')",
                [dir.path().to_str().unwrap()],
            )
            .unwrap();
        app.db.execute("INSERT INTO documents(id,path,title,source_hash,state) VALUES(100,?,'source.txt',?,'pending')",params![path.to_str().unwrap(),hash]).unwrap();
        app.db
            .execute("INSERT INTO root_documents VALUES(100,100)", [])
            .unwrap();
        let t = claim(&mut app).unwrap().unwrap();
        assert!(valid(&app, &t));
        app.db
            .execute(
                "UPDATE extraction_generation SET generation=generation+1",
                [],
            )
            .unwrap();
        assert!(!valid(&app, &t));
        app.db
            .execute(
                "UPDATE extraction_generation SET generation=generation-1",
                [],
            )
            .unwrap();
        app.paused = true;
        assert!(!valid(&app, &t));
    }
    #[test]
    fn invalid_srt_does_not_hide_valid_vtt_or_its_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.wav");
        fs::write(&path, "media bytes").unwrap();
        fs::write(path.with_extension("srt"), "invalid subtitle").unwrap();
        fs::write(
            path.with_extension("vtt"),
            "WEBVTT\n\n00:00.000 --> 00:01.000\nfirst valid cue\n",
        )
        .unwrap();
        let first = source_snapshot(&path).unwrap().unwrap();
        assert!(String::from_utf8(first.sidecar.unwrap())
            .unwrap()
            .contains("first valid cue"));
        fs::write(
            path.with_extension("vtt"),
            "WEBVTT\n\n00:00.000 --> 00:01.000\nchanged cue\n",
        )
        .unwrap();
        let changed = source_snapshot(&path).unwrap().unwrap();
        assert_ne!(first.hash, changed.hash);
    }

    #[test]
    fn mixed_pdf_recovers_cached_pages_and_preserves_order() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.audit/06-fixtures/mixed-scanned-native.pdf");
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let root = dir.path().join("source");
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        fs::copy(fixture, root.join("mixed.pdf")).unwrap();
        let mut app = super::super::open_app(&data).unwrap();
        app.db
            .execute(
                "INSERT INTO roots(id,path,status) VALUES(100,?,'ready')",
                [root.to_str().unwrap()],
            )
            .unwrap();
        app.scan().unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        assert!(work(&state).unwrap());
        {
            let app = state.lock().unwrap();
            let meta = metadata(&app.db, 1).unwrap().unwrap();
            assert_eq!(meta.cached_pages, 1);
            assert_eq!(meta.ocr_count, 1);
        }
        drop(state);
        let app = super::super::open_app(&data).unwrap();
        let state = std::sync::Arc::new(std::sync::Mutex::new(app));
        assert!(work(&state).unwrap());
        assert!(work(&state).unwrap());
        let app = state.lock().unwrap();
        let body: String = app
            .db
            .query_row("SELECT body FROM documents WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert!(body.contains("ORCHID"), "{body}");
        assert!(body.contains("PEACH"), "{body}");
        assert!(body.find("ORCHID") < body.find("PEACH"));
        let meta = metadata(&app.db, 1).unwrap().unwrap();
        assert_eq!(meta.status, "complete");
        assert_eq!(meta.page_count, Some(2));
        assert_eq!(meta.ocr_count, 1);
    }
    #[test]
    fn sidecar_changes_source_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sound.mp3");
        fs::write(&path, b"media").unwrap();
        let before = source_snapshot(&path).unwrap().unwrap().hash;
        fs::write(
            path.with_extension("srt"),
            b"1\n00:00:00,000 --> 00:00:01,000\nsubtitle\n",
        )
        .unwrap();
        let after = source_snapshot(&path).unwrap().unwrap().hash;
        assert_ne!(before, after);
    }
}
