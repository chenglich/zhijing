use super::{ApiError, ApiResult, Shared};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Serialize;
use std::path::Path as FilePath;

#[derive(Serialize)]
pub(super) struct Failure {
    id: i64,
    title: String,
    path: String,
    reason: String,
    error_code: String,
}
fn reason(code: &str) -> &'static str {
    match code {
        "OCR_DISABLED" => "文字识别已关闭，等待启用",
        "OCR_FAILED" => "文字识别失败，请检查 Tesseract 及中英文语言包",
        "PDF_RENDER_FAILED" => "PDF 页面渲染失败",
        "PDF_INFO_FAILED" | "PDF_EMPTY" => "无法读取 PDF 页数",
        "TOOL_MISSING" => "缺少 PDF 或 OCR 命令行组件",
        "TOOL_START_FAILED" => "无法启动提取组件",
        "TOOL_FAILED" => "文档解析命令失败，请检查文件和工具",
        "TOOL_TIMEOUT" => "提取组件执行超时",
        "OCR_PAGE_LIMIT" => "扫描页面超过 20 页 OCR 上限",
        "ASR_DISABLED" => "媒体转写已关闭",
        "NO_AUDIO" => "媒体没有音轨",
        "ENGINE_MISSING" => "缺少媒体处理组件",
        "MODEL_MISSING" => "缺少语音识别模型",
        "MEDIA_DAMAGED" => "媒体文件无法解析",
        "DURATION_LIMIT" => "媒体时长超过 10 分钟",
        "ASR_FAILED" => "语音识别失败",
        "TIMEOUT" => "媒体处理超时",
        "PAGE_LIMIT" => "PDF 超过 100 页处理上限",
        "OUTPUT_LIMIT" => "提取正文超过 4 MiB 上限",
        "RENDER_LIMIT" => "页面渲染结果超过 16 MiB 上限",
        "INVALID_TEXT" => "提取结果不是有效 UTF-8",
        _ => "未能提取文本",
    }
}
pub(super) async fn failures(State(state): State<Shared>) -> ApiResult<Vec<Failure>> {
    let app = state.lock().unwrap();
    let mut query=app.db.prepare("SELECT d.id,d.title,d.path,d.source_hash,m.error_code FROM documents d LEFT JOIN extraction_meta m ON m.document_id=d.id WHERE d.state='failed' ORDER BY d.title,d.id LIMIT 200").map_err(ApiError::internal)?;
    let failures = query
        .query_map([], |row| {
            let hash: String = row.get(3)?;
            let path: String = row.get(2)?;
            let code: Option<String> = row.get(4)?;
            let (error_code, description) = if hash.starts_with("oversized:") {
                (
                    "INPUT_LIMIT".to_owned(),
                    if matches!(
                        super::extraction::Format::detect(FilePath::new(&path)),
                        Some(super::extraction::Format::Audio | super::extraction::Format::Video)
                    ) {
                        "媒体或字幕超过大小上限（媒体 64 MiB，字幕 4 MiB）".to_owned()
                    } else {
                        "正文超过 4 MiB".to_owned()
                    },
                )
            } else if let Some(code) = code {
                let description = if code == "EXTRACTION_FAILED" {
                    super::extraction::Format::detect(FilePath::new(&path))
                        .map_or("未能提取文本", |f| f.failure_reason())
                } else {
                    reason(&code)
                }
                .to_owned();
                (code, description)
            } else {
                (
                    "EXTRACTION_FAILED".to_owned(),
                    super::extraction::Format::detect(FilePath::new(&path))
                        .map_or("未能提取文本", |f| f.failure_reason())
                        .to_owned(),
                )
            };
            Ok(Failure {
                id: row.get(0)?,
                title: row.get(1)?,
                path,
                reason: description,
                error_code,
            })
        })
        .map_err(ApiError::internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::internal)?;
    Ok(Json(failures))
}
pub(super) async fn retry(
    State(state): State<Shared>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let app = state.lock().unwrap();
    app.db
        .execute(
            "UPDATE documents SET state='pending' WHERE id=? AND state='failed'",
            [id],
        )
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}
