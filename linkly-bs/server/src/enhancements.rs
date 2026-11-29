use super::{ApiError, ApiResult, Shared};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Settings {
    pub revision: i64,
    pub ocr_enabled: bool,
    pub audio_transcription: bool,
    pub video_transcription: bool,
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS enhancement_settings(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL,ocr_enabled INTEGER NOT NULL,audio_transcription INTEGER NOT NULL,video_transcription INTEGER NOT NULL); INSERT OR IGNORE INTO enhancement_settings VALUES(1,0,1,0,0);")
}
pub(super) fn load(db: &Connection) -> rusqlite::Result<Settings> {
    db.query_row("SELECT revision,ocr_enabled,audio_transcription,video_transcription FROM enhancement_settings WHERE id=1", [], |r| Ok(Settings { revision:r.get(0)?, ocr_enabled:r.get(1)?, audio_transcription:r.get(2)?, video_transcription:r.get(3)? }))
}
pub(super) async fn get(State(state): State<Shared>) -> ApiResult<Settings> {
    Ok(Json(
        load(&state.lock().unwrap().db).map_err(ApiError::internal)?,
    ))
}
pub(super) async fn put(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Settings>,
) -> ApiResult<Settings> {
    super::agent::require_owner_origin(&headers)?;
    let mut app = state.lock().unwrap();
    let old = load(&app.db).map_err(ApiError::internal)?;
    if input.revision != old.revision {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "SETTINGS_VERSION_CONFLICT".into(),
            "设置已变更，请重新载入".into(),
        ));
    }
    if old.ocr_enabled == input.ocr_enabled
        && old.audio_transcription == input.audio_transcription
        && old.video_transcription == input.video_transcription
    {
        return Ok(Json(old));
    }
    let tx = app.db.transaction().map_err(ApiError::internal)?;
    tx.execute("UPDATE enhancement_settings SET revision=revision+1,ocr_enabled=?,audio_transcription=?,video_transcription=? WHERE id=1", rusqlite::params![input.ocr_enabled,input.audio_transcription,input.video_transcription]).map_err(ApiError::internal)?;
    if !old.ocr_enabled && input.ocr_enabled {
        tx.execute("UPDATE documents SET state='pending' WHERE id IN (SELECT p.document_id FROM extraction_pages p JOIN documents d ON d.id=p.document_id WHERE p.method='waiting_ocr' AND p.source_hash=d.source_hash AND p.generation=(SELECT generation FROM extraction_generation WHERE id=1)) OR (lower(path) GLOB '*.png' OR lower(path) GLOB '*.jpg' OR lower(path) GLOB '*.jpeg' OR lower(path) GLOB '*.bmp' OR lower(path) GLOB '*.webp') AND id IN (SELECT document_id FROM extraction_meta WHERE error_code='OCR_DISABLED')", []).map_err(ApiError::internal)?;
        tx.execute(
            "DELETE FROM extraction_pages WHERE method='waiting_ocr'",
            [],
        )
        .map_err(ApiError::internal)?;
    }
    if !old.audio_transcription && input.audio_transcription {
        tx.execute("UPDATE documents SET state='pending' WHERE id IN (SELECT document_id FROM extraction_meta WHERE error_code='ASR_DISABLED') AND (lower(path) GLOB '*.mp3' OR lower(path) GLOB '*.m4a' OR lower(path) GLOB '*.wav' OR lower(path) GLOB '*.flac' OR lower(path) GLOB '*.aac' OR lower(path) GLOB '*.ogg')", []).map_err(ApiError::internal)?;
    }
    if !old.video_transcription && input.video_transcription {
        tx.execute("UPDATE documents SET state='pending' WHERE id IN (SELECT document_id FROM extraction_meta WHERE error_code='ASR_DISABLED') AND (lower(path) GLOB '*.mp4' OR lower(path) GLOB '*.mov' OR lower(path) GLOB '*.mkv' OR lower(path) GLOB '*.webm')", []).map_err(ApiError::internal)?;
    }
    tx.commit().map_err(ApiError::internal)?;
    Ok(Json(load(&app.db).map_err(ApiError::internal)?))
}
