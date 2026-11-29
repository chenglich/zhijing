use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn command(
    mut cmd: Command,
    cancelled: &impl Fn() -> bool,
) -> Result<String, &'static str> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "TOOL_MISSING"
            } else {
                "TOOL_START_FAILED"
            }
        })?;
    let out = child.stdout.take().ok_or("TOOL_START_FAILED")?;
    let reader = thread::spawn(move || {
        let mut v = Vec::new();
        out.take(MAX_OUTPUT + 1).read_to_end(&mut v).map(|_| v)
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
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
    let bytes = reader
        .join()
        .map_err(|_| "TOOL_OUTPUT_FAILED")?
        .map_err(|_| "TOOL_OUTPUT_FAILED")?;
    if cancelled() {
        return Err("CANCELLED");
    }
    let status = status.ok_or("TOOL_TIMEOUT")?;
    if !status.success() {
        return Err("TOOL_FAILED");
    }
    if bytes.len() as u64 > MAX_OUTPUT {
        return Err("OUTPUT_LIMIT");
    }
    String::from_utf8(bytes).map_err(|_| "INVALID_TEXT")
}
pub(crate) fn page_count(path: &Path, cancelled: &impl Fn() -> bool) -> Result<u32, &'static str> {
    let mut cmd = Command::new("pdfinfo");
    cmd.arg(path);
    let output = command(cmd, cancelled)?;
    let n = output
        .lines()
        .find_map(|l| {
            l.strip_prefix("Pages:")
                .and_then(|s| s.trim().parse::<u32>().ok())
        })
        .ok_or("PDF_INFO_FAILED")?;
    if n == 0 {
        Err("PDF_EMPTY")
    } else if n > 100 {
        Err("PAGE_LIMIT")
    } else {
        Ok(n)
    }
}
pub(crate) fn page(
    path: &Path,
    page: u32,
    ocr: bool,
    ocr_budget: bool,
    dir: &Path,
    cancelled: &impl Fn() -> bool,
    enhancement_cancelled: &impl Fn() -> bool,
) -> Result<(String, &'static str), &'static str> {
    let p = page.to_string();
    let mut cmd = Command::new("pdftotext");
    cmd.args(["-f", &p, "-l", &p, "-enc", "UTF-8"])
        .arg(path)
        .arg("-");
    let native = command(cmd, cancelled)?;
    if native
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{c}')
        .count()
        >= 16
    {
        return Ok((native.replace('\u{c}', ""), "text"));
    }
    if !ocr {
        return Ok((native.replace('\u{c}', ""), "waiting_ocr"));
    }
    if !ocr_budget {
        return Ok((native.replace('\u{c}', ""), "ocr_limit"));
    }
    if enhancement_cancelled() {
        return Ok((native.replace('\u{c}', ""), "waiting_power"));
    }
    let expensive_cancel = || cancelled() || enhancement_cancelled();
    let prefix = dir.join("page");
    let mut render = Command::new("pdftoppm");
    render
        .args([
            "-f",
            &p,
            "-l",
            &p,
            "-singlefile",
            "-scale-to",
            "2400",
            "-png",
        ])
        .arg(path)
        .arg(&prefix);
    let rendered = command(render, &expensive_cancel);
    if !cancelled() && enhancement_cancelled() {
        return Ok((native.replace('\u{c}', ""), "waiting_power"));
    }
    rendered.map_err(|e| {
        if e == "TOOL_FAILED" {
            "PDF_RENDER_FAILED"
        } else {
            e
        }
    })?;
    let image = prefix.with_extension("png");
    if std::fs::metadata(&image)
        .map_err(|_| "PDF_RENDER_FAILED")?
        .len()
        > 16 * 1024 * 1024
    {
        return Err("RENDER_LIMIT");
    }
    let mut tess = Command::new("tesseract");
    tess.arg(&image).args(["stdout", "-l", "chi_sim+eng"]);
    let result =
        command(tess, &expensive_cancel)
            .map_err(|e| if e == "TOOL_FAILED" { "OCR_FAILED" } else { e });
    let _ = std::fs::remove_file(image);
    if !cancelled() && enhancement_cancelled() {
        return Ok((native.replace('\u{c}', ""), "waiting_power"));
    }
    result.map(|text| {
        let native = native.replace('\u{c}', "");
        let body = if native.trim().is_empty() || text.contains(native.trim()) {
            text
        } else {
            format!("{}\n{}", native.trim_end(), text)
        };
        (body, "ocr")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_enforces_output_limit() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "head -c 4194305 /dev/zero"]);
        assert_eq!(command(cmd, &|| false), Err("OUTPUT_LIMIT"));
    }
    #[test]
    fn sparse_native_text_survives_ocr_substitution() {
        let dir = tempfile::tempdir().unwrap();
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../.audit/06-fixtures/short-native.pdf");
        let (body, _) = page(&path, 1, true, true, dir.path(), &|| false, &|| false).unwrap();
        assert!(body.contains("pdfindextoken"), "{body}");
    }

    #[test]
    fn absent_tool_has_explicit_reason() {
        assert_eq!(
            command(Command::new("linkly-no-such-ocr-tool"), &|| false),
            Err("TOOL_MISSING")
        );
    }
}
