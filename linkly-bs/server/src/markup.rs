use quick_xml::{events::Event, Reader};
use scraper::Html;
use std::{collections::HashMap, io::Cursor};
use zip::ZipArchive;

use crate::office::{append, xml_part, MAX_XML_BYTES};

pub(super) fn html(bytes: &[u8]) -> Option<String> {
    let source = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    let document = Html::parse_document(source);
    let mut output = String::new();
    let mut pending = vec![*document.root_element()];
    while let Some(node) = pending.pop() {
        if let Some(element) = node.value().as_element() {
            if matches!(
                element.name(),
                "head" | "script" | "style" | "template" | "noscript" | "iframe" | "object"
            ) || element.attr("hidden").is_some()
            {
                continue;
            }
            if matches!(
                element.name(),
                "p" | "div"
                    | "section"
                    | "article"
                    | "br"
                    | "li"
                    | "tr"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "pre"
            ) && !output.is_empty()
                && !output.ends_with('\n')
            {
                append(&mut output, "\n")?;
            }
        }
        if let Some(text) = node.value().as_text() {
            append(&mut output, text)?;
        }
        let mut child = node.last_child();
        while let Some(next) = child {
            pending.push(next);
            child = next.prev_sibling();
        }
    }
    let output = output.trim();
    (!output.is_empty()).then(|| output.to_owned())
}

fn package_path(base: &str, href: &str) -> Option<String> {
    let clean = href.split(['#', '?']).next()?;
    let encoded = clean.as_bytes();
    let mut decoded = Vec::with_capacity(encoded.len());
    let mut offset = 0;
    while offset < encoded.len() {
        if encoded[offset] == b'%' {
            let hex = std::str::from_utf8(encoded.get(offset + 1..offset + 3)?).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            offset += 3;
        } else {
            decoded.push(encoded[offset]);
            offset += 1;
        }
    }
    let href = std::str::from_utf8(&decoded).ok()?;
    if href.is_empty() || href.starts_with('/') || href.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut pieces: Vec<_> = base
        .rsplit_once('/')
        .map(|(dir, _)| dir.split('/').collect())
        .unwrap_or_default();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                pieces.pop()?;
            }
            _ => pieces.push(part),
        }
    }
    (!pieces.is_empty()).then(|| pieces.join("/"))
}

fn package_document(xml: &[u8]) -> Option<String> {
    let mut reader = Reader::from_reader(xml);
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) if tag.local_name().as_ref() == b"rootfile" => {
                return tag
                    .try_get_attribute("full-path")
                    .ok()?
                    .and_then(|attribute| {
                        attribute
                            .decode_and_unescape_value(reader.decoder())
                            .ok()
                            .map(|value| value.into_owned())
                    })
            }
            Event::DocType(_) | Event::Eof => return None,
            _ => {}
        }
    }
}

fn spine(xml: &[u8]) -> Option<Vec<String>> {
    let mut reader = Reader::from_reader(xml);
    let mut manifest = HashMap::new();
    let mut order = Vec::new();
    loop {
        let tag = match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => tag,
            Event::DocType(_) => return None,
            Event::Eof => break,
            _ => continue,
        };
        let attribute = |key| -> Option<String> {
            tag.try_get_attribute(key)
                .ok()??
                .decode_and_unescape_value(reader.decoder())
                .ok()
                .map(|value| value.into_owned())
        };
        match tag.local_name().as_ref() {
            b"item"
                if matches!(
                    attribute("media-type").as_deref(),
                    Some("application/xhtml+xml" | "text/html")
                ) =>
            {
                manifest.insert(attribute("id")?, attribute("href")?);
            }
            b"itemref" => order.push(attribute("idref")?),
            _ => {}
        }
    }
    Some(
        order
            .into_iter()
            .filter_map(|id| manifest.get(&id).cloned())
            .collect(),
    )
}

pub(super) fn epub(bytes: Vec<u8>) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut budget = MAX_XML_BYTES;
    let container = xml_part(&mut archive, "META-INF/container.xml", &mut budget)?;
    let package = package_path("", &package_document(&container)?)?;
    let opf = xml_part(&mut archive, &package, &mut budget)?;
    let mut output = String::new();
    for href in spine(&opf)? {
        let chapter = package_path(&package, &href)?;
        let markup = xml_part(&mut archive, &chapter, &mut budget)?;
        if let Some(text) = html(&markup) {
            append(&mut output, &text)?;
            append(&mut output, "\n\n")?;
        }
    }
    (!output.trim().is_empty()).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_extracts_visible_text_without_markup_or_script() {
        let body = html(
            "<!doctype html><title>Metadata</title><p>左 &amp; 右</p><script>secret</script><p hidden>hidden</p><p>下一段"
                .as_bytes(),
        );
        assert_eq!(body.as_deref(), Some("左 & 右\n下一段"));
    }

    #[test]
    fn epub_paths_stay_inside_package_and_decode_relative_references() {
        assert_eq!(
            package_path("Book/content.opf", "../chapters/%E4%B8%80.xhtml#x").as_deref(),
            Some("chapters/一.xhtml")
        );
        for path in ["../../outside", "%2foutside", "https://example.invalid/a"] {
            assert_eq!(package_path("Book/content.opf", path), None);
        }
    }
}
