#[path = "markup.rs"]
mod markup;
pub(super) mod pdf;

use super::MAX_FILE_BYTES;
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Format {
    Pdf,
    Text,
    Word,
    Spreadsheet,
    Csv,
    Doc,
    Rtf,
    Slides,
    Html,
    Epub,
    Image,
    Audio,
    Video,
}

impl Format {
    pub(super) fn detect(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "md" | "mdx" | "txt" => Some(Self::Text),
            "docx" => Some(Self::Word),
            "xlsx" => Some(Self::Spreadsheet),
            "csv" => Some(Self::Csv),
            "doc" => Some(Self::Doc),
            "rtf" => Some(Self::Rtf),
            "pptx" => Some(Self::Slides),
            "html" | "htm" => Some(Self::Html),
            "epub" => Some(Self::Epub),
            "mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" => Some(Self::Audio),
            "mp4" | "mov" | "mkv" | "webm" => Some(Self::Video),
            "png" | "jpg" | "jpeg" | "bmp" | "webp" => Some(Self::Image),
            _ => None,
        }
    }

    pub(super) const TYPE_KEYS: [&'static str; 10] = [
        "pdf",
        "text",
        "word",
        "spreadsheet",
        "slides",
        "html",
        "epub",
        "image",
        "audio",
        "video",
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Text => "text",
            Self::Word | Self::Doc | Self::Rtf => "word",
            Self::Spreadsheet | Self::Csv => "spreadsheet",
            Self::Slides => "slides",
            Self::Html => "html",
            Self::Epub => "epub",
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }

    pub(super) fn failure_reason(self) -> &'static str {
        match self {
            Self::Pdf => "未能提取 PDF 文本",
            Self::Word => "未能提取 DOCX 文本",
            Self::Spreadsheet => "未能提取 XLSX 文本",
            Self::Text | Self::Csv => "无法解码为 UTF-8",
            Self::Doc => "未能提取 DOC 文本（需 macOS textutil）",
            Self::Rtf => "未能提取 RTF 文本（需 macOS textutil）",
            Self::Slides => "未能提取 PPTX 文本",
            Self::Html => "未能提取 UTF-8 网页文本",
            Self::Epub => "未能提取 EPUB 文本",
            Self::Image => "未能识别图片文字（需安装 Tesseract 中英文模型）",
            Self::Audio | Self::Video => "未能提取媒体文字",
        }
    }
}

pub(super) fn text(path: &Path, bytes: Vec<u8>) -> Option<String> {
    match Format::detect(path)? {
        Format::Pdf => pdf(bytes),
        Format::Audio | Format::Video => None,
        Format::Text | Format::Csv => String::from_utf8(bytes).ok(),
        Format::Word => super::office::word(bytes),
        Format::Spreadsheet => super::office::spreadsheet(bytes),
        Format::Doc => legacy_word("doc", bytes),
        Format::Rtf => legacy_word("rtf", bytes),
        Format::Slides => super::office::presentation(bytes),
        Format::Html => markup::html(&bytes),
        Format::Epub => markup::epub(bytes),
        Format::Image => image_ocr(bytes),
    }
}

fn image_ocr(bytes: Vec<u8>) -> Option<String> {
    image_ocr_cancellable(bytes, &|| false)
}

pub(super) fn image_ocr_cancellable(
    bytes: Vec<u8>,
    cancelled: &impl Fn() -> bool,
) -> Option<String> {
    let png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let jpeg = bytes.starts_with(b"\xff\xd8\xff");
    let bmp = bytes.starts_with(b"BM");
    let webp = bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    if !(png || jpeg || bmp || webp) {
        return None;
    }
    let mut command = Command::new("tesseract");
    command.args(["stdin", "stdout", "-l", "chi_sim+eng"]);
    convert_cancellable(command, bytes, cancelled)
}

fn pdf(bytes: Vec<u8>) -> Option<String> {
    let mut command = Command::new("pdftotext");
    command.args(["-enc", "UTF-8", "-", "-"]);
    convert(command, bytes).filter(|text| !text.trim().is_empty())
}

fn legacy_word(format: &str, bytes: Vec<u8>) -> Option<String> {
    if (format == "doc" && !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"))
        || (format == "rtf" && !bytes.starts_with(b"{\\rtf"))
    {
        return None;
    }
    let mut command = Command::new("/usr/bin/textutil");
    command.args([
        "-convert", "txt", "-stdin", "-stdout", "-format", format, "-noload", "-nostore",
    ]);
    convert(command, bytes).filter(|text| !text.trim().is_empty())
}

fn convert(command: Command, bytes: Vec<u8>) -> Option<String> {
    convert_cancellable(command, bytes, &|| false)
}

fn convert_cancellable(
    mut command: Command,
    bytes: Vec<u8>,
    cancelled: &impl Fn() -> bool,
) -> Option<String> {
    if cancelled() {
        return None;
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let input = thread::spawn(move || stdin.write_all(&bytes));
    let output = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline && !cancelled() => {
                thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let wrote = input.join().ok()?.is_ok();
    let bytes = output.join().ok()?.ok()?;
    if cancelled() || !success || !wrote || bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    Some(String::from_utf8(bytes).ok()?.replace('\u{c}', "\n"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn conversion_distinguishes_empty_success_from_failure() {
        let mut success = Command::new("sh");
        success.args(["-c", "cat >/dev/null"]);
        assert_eq!(convert(success, b"input".to_vec()), Some(String::new()));

        let mut failure = Command::new("sh");
        failure.args(["-c", "cat >/dev/null; exit 1"]);
        assert_eq!(convert(failure, b"input".to_vec()), None);
    }
}
