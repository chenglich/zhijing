use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, Instant, SystemTime},
};

const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
const MAX_SECONDS: f64 = 600.0;

pub(super) struct MediaText {
    pub text: String,
    pub method: &'static str,
}

fn command(
    mut cmd: Command,
    timeout: Duration,
    cancelled: &impl Fn() -> bool,
) -> Result<String, &'static str> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "ENGINE_MISSING"
            } else {
                "ENGINE_START_FAILED"
            }
        })?;
    let out = child.stdout.take().ok_or("ENGINE_START_FAILED")?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        out.take(MAX_OUTPUT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline && !cancelled() => {
                thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let output = reader
        .join()
        .map_err(|_| "OUTPUT_FAILED")?
        .map_err(|_| "OUTPUT_FAILED")?;
    if cancelled() {
        return Err("CANCELLED");
    }
    let status = status.ok_or("TIMEOUT")?;
    if !status.success() {
        return Err(match status.code() {
            Some(20) => "ENGINE_MISSING",
            Some(21) => "MODEL_LOAD_FAILED",
            _ => "PROCESS_FAILED",
        });
    }
    if output.len() as u64 > MAX_OUTPUT {
        return Err("OUTPUT_LIMIT");
    }
    String::from_utf8(output).map_err(|_| "INVALID_TEXT")
}

pub(super) fn subtitle(bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 > MAX_OUTPUT {
        return None;
    }
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines();
        let timing = lines.by_ref().find(|line| line.contains(" --> "));
        let Some(timing) = timing else { continue };
        let (start, end) = timing.split_once(" --> ")?;
        let valid_time = |s: &str| {
            let s = s.split_whitespace().next().unwrap_or("");
            let parts: Vec<_> = s.split(':').collect();
            (parts.len() == 2 || parts.len() == 3)
                && parts.iter().all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
                })
        };
        if !valid_time(start) || !valid_time(end) {
            continue;
        }
        let body = lines.collect::<Vec<_>>().join("\n");
        if !body.trim().is_empty() {
            out.push(body);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join("\n"))
    }
}

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}
fn model_dir() -> PathBuf {
    std::env::var_os("LINKLY_ASR_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/ai.linkly.desktop/data/models/asr/sense-voice")
        })
}

pub(super) fn extract(
    bytes: &[u8],
    extension: &str,
    sidecar: Option<&[u8]>,
    asr_enabled: bool,
    cancelled: &impl Fn() -> bool,
    enhancement_cancelled: &impl Fn() -> bool,
) -> Result<MediaText, &'static str> {
    if cancelled() {
        return Err("CANCELLED");
    }
    if bytes.len() as u64 > super::MAX_MEDIA_BYTES {
        return Err("INPUT_LIMIT");
    }
    if let Some(text) = sidecar.and_then(subtitle) {
        return Ok(MediaText {
            text,
            method: "subtitle",
        });
    }
    let ext = extension.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "mp4" | "mov" | "mkv" | "webm"
    ) {
        return Err("UNSUPPORTED_MEDIA");
    }
    let dir = tempfile::Builder::new()
        .prefix("linkly-media-")
        .tempdir_in(project_root().join("data"))
        .map_err(|_| "TEMP_FAILED")?;
    let source = dir.path().join(format!("input.{ext}"));
    std::fs::write(&source, bytes).map_err(|_| "TEMP_FAILED")?;
    let mut probe = Command::new("ffprobe");
    probe
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mp3,mov,wav,flac,aac,ogg,matroska,webm",
            "-show_entries",
            "format=duration:stream=codec_type",
            "-of",
            "json",
        ])
        .arg(&source);
    let json = command(probe, Duration::from_secs(15), cancelled).map_err(|e| {
        if e == "PROCESS_FAILED" {
            "MEDIA_DAMAGED"
        } else {
            e
        }
    })?;
    let info: serde_json::Value = serde_json::from_str(&json).map_err(|_| "MEDIA_DAMAGED")?;
    let streams = info["streams"].as_array().ok_or("MEDIA_DAMAGED")?;
    if streams.iter().any(|s| s["codec_type"] == "subtitle") {
        let mut sub = Command::new("ffmpeg");
        sub.args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mp3,mov,wav,flac,aac,ogg,matroska,webm",
            "-i",
        ])
        .arg(&source)
        .args(["-map", "0:s:0", "-f", "srt", "pipe:1"]);
        match command(sub, Duration::from_secs(30), cancelled) {
            Ok(raw) => {
                if let Some(text) = subtitle(raw.as_bytes()) {
                    return Ok(MediaText {
                        text,
                        method: "subtitle",
                    });
                }
            }
            Err(e @ ("CANCELLED" | "TIMEOUT" | "OUTPUT_LIMIT" | "ENGINE_MISSING")) => {
                return Err(e)
            }
            _ => {}
        }
    }
    if !streams.iter().any(|s| s["codec_type"] == "audio") {
        return Err("NO_AUDIO");
    }
    if !asr_enabled {
        return Err("ASR_DISABLED");
    }
    if enhancement_cancelled() {
        return Err("BATTERY_PAUSED");
    }
    let expensive_cancel = || cancelled() || enhancement_cancelled();
    let duration = info["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or("MEDIA_DAMAGED")?;
    if duration > MAX_SECONDS {
        return Err("DURATION_LIMIT");
    }
    let python = project_root().join("data/asr-runtime/bin/python");
    if !python.is_file() {
        return Err("ENGINE_MISSING");
    }
    let model = model_dir();
    if !model.join("model.int8.onnx").is_file() || !model.join("tokens.txt").is_file() {
        return Err("MODEL_MISSING");
    }
    let audio = dir.path().join("audio.wav");
    let mut convert = Command::new("ffmpeg");
    convert
        .args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mp3,mov,wav,flac,aac,ogg,matroska,webm",
            "-i",
        ])
        .arg(&source)
        .args([
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            "-fs",
            "20000000",
            "-y",
        ])
        .arg(&audio);
    command(convert, Duration::from_secs(90), &expensive_cancel).map_err(|e| {
        if e == "PROCESS_FAILED" {
            "MEDIA_DAMAGED"
        } else {
            e
        }
    })?;
    if std::fs::metadata(&audio)
        .map_err(|_| "MEDIA_DAMAGED")?
        .len()
        >= 20_000_000
    {
        return Err("OUTPUT_LIMIT");
    }
    let before = fingerprint().ok_or("MODEL_MISSING")?;
    let mut asr = Command::new(python);
    asr.arg(project_root().join("tools/sensevoice.py"))
        .arg("--model")
        .arg(model.join("model.int8.onnx"))
        .arg("--tokens")
        .arg(model.join("tokens.txt"))
        .arg("--audio")
        .arg(&audio);
    let output = command(asr, Duration::from_secs(180), &expensive_cancel).map_err(|e| {
        if e == "PROCESS_FAILED" {
            "ASR_FAILED"
        } else {
            e
        }
    })?;
    let result: serde_json::Value = serde_json::from_str(&output).map_err(|_| "ASR_FAILED")?;
    let text = result["text"].as_str().ok_or("ASR_FAILED")?.to_owned();
    if fingerprint().as_ref() != Some(&before) {
        return Err("MODEL_CHANGED");
    }
    remember("ready");
    Ok(MediaText {
        text,
        method: "asr",
    })
}

type Fingerprint = Vec<(PathBuf, u64, Option<SystemTime>)>;
static VERIFIED: OnceLock<Mutex<Option<(Fingerprint, &'static str)>>> = OnceLock::new();
fn fingerprint() -> Option<Fingerprint> {
    let model = model_dir();
    [
        project_root().join("data/asr-runtime/bin/python"),
        project_root().join("tools/sensevoice.py"),
        model.join("model.int8.onnx"),
        model.join("tokens.txt"),
    ]
    .into_iter()
    .map(|p| {
        let m = std::fs::metadata(&p).ok()?;
        if !m.is_file() {
            return None;
        }
        Some((p, m.len(), m.modified().ok()))
    })
    .collect()
}
fn remember(status: &'static str) {
    if let Some(fp) = fingerprint() {
        *VERIFIED.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some((fp, status));
    }
}
pub(super) fn status() -> &'static str {
    if !project_root().join("data/asr-runtime/bin/python").is_file() {
        return "engine_missing";
    }
    let model = model_dir();
    if !model.join("model.int8.onnx").is_file() || !model.join("tokens.txt").is_file() {
        return "model_missing";
    }
    let current = fingerprint();
    let guard = VERIFIED.get_or_init(|| Mutex::new(None)).lock().unwrap();
    match (&*guard, current) {
        (Some((previous, result)), Some(current)) if previous == &current => result,
        _ => "not_checked",
    }
}
pub(super) fn check(cancelled: &impl Fn() -> bool) -> Result<(), &'static str> {
    match status() {
        "engine_missing" => return Err("ENGINE_MISSING"),
        "model_missing" => return Err("MODEL_MISSING"),
        _ => {}
    }
    let before = fingerprint().ok_or("MODEL_MISSING")?;
    let model = model_dir();
    let mut cmd = Command::new(project_root().join("data/asr-runtime/bin/python"));
    cmd.arg(project_root().join("tools/sensevoice.py"))
        .arg("--model")
        .arg(model.join("model.int8.onnx"))
        .arg("--tokens")
        .arg(model.join("tokens.txt"))
        .arg("--check");
    let result = command(cmd, Duration::from_secs(90), cancelled).and_then(|s| {
        let json: serde_json::Value = serde_json::from_str(&s).map_err(|_| "INVALID_OUTPUT")?;
        if json["status"] == "ready" {
            Ok(())
        } else {
            Err("INVALID_OUTPUT")
        }
    });
    if fingerprint().as_ref() != Some(&before) {
        return Err("MODEL_CHANGED");
    }
    match result {
        Ok(()) => {
            remember("ready");
            Ok(())
        }
        Err(e) => {
            if e != "CANCELLED" {
                remember(match e {
                    "ENGINE_MISSING" => "engine_missing",
                    "MODEL_LOAD_FAILED" | "PROCESS_FAILED" => "model_load_failed",
                    "TIMEOUT" => "timeout",
                    _ => "error",
                });
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_above_text_limit_can_use_subtitles() {
        let bytes = vec![0; super::super::MAX_FILE_BYTES as usize + 1];
        let text = extract(
            &bytes,
            "mp4",
            Some(b"1\n00:00:00,000 --> 00:00:01,000\nlarge media subtitle\n"),
            false,
            &|| false,
            &|| false,
        )
        .unwrap();
        assert_eq!(text.text, "large media subtitle");
    }

    #[test]
    fn sidecar_requires_timed_text() {
        assert_eq!(
            subtitle(b"WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nhello\n"),
            Some("hello".into())
        );
        assert_eq!(subtitle(b"hello\n"), None);
        assert_eq!(subtitle(b"1\nnot a timestamp --> no\nhello\n"), None);
    }

    #[test]
    fn sidecar_wins_without_invoking_tools() {
        let result = extract(
            b"not media",
            "mp4",
            Some(b"1\n00:00:01,000 --> 00:00:02,000\nsubtitle\n"),
            false,
            &|| false,
            &|| false,
        )
        .unwrap();
        assert_eq!(result.text, "subtitle");
        assert_eq!(result.method, "subtitle");
    }
}
