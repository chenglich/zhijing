use quick_xml::{events::Event, Reader};
use std::io::{Cursor, Read};
use zip::ZipArchive;

use super::MAX_FILE_BYTES;

pub(super) const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn xml_part(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    name: &str,
    budget: &mut u64,
) -> Option<Vec<u8>> {
    let file = archive.by_name(name).ok()?;
    if file.size() > *budget {
        return None;
    }
    let mut xml = Vec::new();
    file.take(*budget + 1).read_to_end(&mut xml).ok()?;
    *budget = budget.checked_sub(xml.len() as u64)?;
    Some(xml)
}

pub(super) fn append(output: &mut String, text: &str) -> Option<()> {
    if output.len() as u64 + text.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    output.push_str(text);
    Some(())
}

fn character(reference: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    if let Some(value) = reference.resolve_char_ref().ok()? {
        return Some(value.to_string());
    }
    let entity = reference.decode().ok()?;
    Some(quick_xml::escape::resolve_predefined_entity(&entity)?.to_owned())
}

pub(super) fn word(bytes: Vec<u8>) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut budget = MAX_XML_BYTES;
    let xml = xml_part(&mut archive, "word/document.xml", &mut budget)?;
    let text = paragraph_text(&xml)?;
    (!text.trim().is_empty()).then_some(text)
}

fn paragraph_text(xml: &[u8]) -> Option<String> {
    let mut reader = Reader::from_reader(xml);
    let mut output = String::new();
    let mut text = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) if tag.local_name().as_ref() == b"t" => text = true,
            Event::End(tag) if tag.local_name().as_ref() == b"t" => text = false,
            Event::End(tag) if tag.local_name().as_ref() == b"p" => append(&mut output, "\n")?,
            Event::Empty(tag) if tag.local_name().as_ref() == b"tab" => append(&mut output, "\t")?,
            Event::Empty(tag) if tag.local_name().as_ref() == b"br" => append(&mut output, "\n")?,
            Event::Text(value) if text => append(&mut output, &value.xml_content().ok()?)?,
            Event::GeneralRef(value) if text => append(&mut output, &character(&value)?)?,
            Event::DocType(_) => return None,
            Event::Eof => break,
            _ => {}
        }
    }
    Some(output)
}

pub(super) fn presentation(bytes: Vec<u8>) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut budget = MAX_XML_BYTES;
    let mut slides: Vec<_> = archive
        .file_names()
        .filter_map(|name| {
            let index = name
                .strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse::<usize>()
                .ok()?;
            Some((index, name.to_owned()))
        })
        .collect();
    slides.sort_unstable();
    let mut output = String::new();
    for (_, name) in slides {
        let xml = xml_part(&mut archive, &name, &mut budget)?;
        let text = paragraph_text(&xml)?;
        if !text.trim().is_empty() {
            append(&mut output, &text)?;
            append(&mut output, "\n")?;
        }
    }
    (!output.trim().is_empty()).then_some(output)
}

fn shared_strings(xml: &[u8]) -> Option<Vec<String>> {
    let mut reader = Reader::from_reader(xml);
    let mut strings = Vec::new();
    let mut value = String::new();
    let mut text = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) if tag.local_name().as_ref() == b"t" => text = true,
            Event::End(tag) if tag.local_name().as_ref() == b"t" => text = false,
            Event::Text(content) if text => append(&mut value, &content.xml_content().ok()?)?,
            Event::GeneralRef(content) if text => append(&mut value, &character(&content)?)?,
            Event::End(tag) if tag.local_name().as_ref() == b"si" => {
                strings.push(std::mem::take(&mut value))
            }
            Event::Empty(tag) if tag.local_name().as_ref() == b"si" => strings.push(String::new()),
            Event::DocType(_) => return None,
            Event::Eof => return Some(strings),
            _ => {}
        }
    }
}

fn sheet(xml: &[u8], strings: &[String], output: &mut String) -> Option<()> {
    let mut reader = Reader::from_reader(xml);
    let mut value = String::new();
    let mut shared = false;
    let mut in_cell = false;
    let mut text = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) if tag.local_name().as_ref() == b"c" => {
                value.clear();
                in_cell = true;
                shared = tag
                    .try_get_attribute("t")
                    .ok()?
                    .is_some_and(|kind| kind.value.as_ref() == b"s");
            }
            Event::Start(tag) if in_cell && matches!(tag.local_name().as_ref(), b"v" | b"t") => {
                text = true
            }
            Event::End(tag) if matches!(tag.local_name().as_ref(), b"v" | b"t") => text = false,
            Event::Text(content) if text => append(&mut value, &content.xml_content().ok()?)?,
            Event::GeneralRef(content) if text => append(&mut value, &character(&content)?)?,
            Event::End(tag) if tag.local_name().as_ref() == b"c" => {
                in_cell = false;
                let cell = if shared {
                    strings.get(value.trim().parse::<usize>().ok()?)?
                } else {
                    &value
                };
                append(output, cell)?;
                append(output, "\t")?;
            }
            Event::End(tag) if tag.local_name().as_ref() == b"row" => append(output, "\n")?,
            Event::DocType(_) => return None,
            Event::Eof => return Some(()),
            _ => {}
        }
    }
}

pub(super) fn spreadsheet(bytes: Vec<u8>) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut budget = MAX_XML_BYTES;
    let strings = if archive
        .file_names()
        .any(|name| name == "xl/sharedStrings.xml")
    {
        shared_strings(&xml_part(
            &mut archive,
            "xl/sharedStrings.xml",
            &mut budget,
        )?)?
    } else {
        Vec::new()
    };
    let mut worksheets: Vec<_> = archive
        .file_names()
        .filter_map(|name| {
            let index = name
                .strip_prefix("xl/worksheets/sheet")?
                .strip_suffix(".xml")?
                .parse::<usize>()
                .ok()?;
            Some((index, name.to_owned()))
        })
        .collect();
    worksheets.sort_unstable();
    let mut output = String::new();
    for (_, name) in worksheets {
        sheet(
            &xml_part(&mut archive, &name, &mut budget)?,
            &strings,
            &mut output,
        )?;
    }
    (!output.trim().is_empty()).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn package(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, xml) in parts {
            archive
                .start_file(*path, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(xml.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn word_keeps_paragraphs_and_decodes_entities() {
        let bytes = package(&[(
            "word/document.xml",
            "<w:document xmlns:w='urn:word'><w:p><w:r><w:t>左 &amp; 右</w:t></w:r></w:p></w:document>",
        )]);
        assert_eq!(word(bytes).as_deref(), Some("左 & 右\n"));
    }

    #[test]
    fn spreadsheet_resolves_shared_and_inline_cell_values() {
        let bytes = package(&[
            ("xl/sharedStrings.xml", "<sst><si><t>Shared</t></si></sst>"),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData><row><c t='s'><v>0</v></c><c t='inlineStr'><is><t>Inline</t></is></c></row></sheetData></worksheet>",
            ),
        ]);
        assert_eq!(spreadsheet(bytes).as_deref(), Some("Shared\tInline\t\n"));
    }

    #[test]
    fn rejects_non_packages_and_xml_document_types() {
        assert!(word(b"broken".to_vec()).is_none());
        assert!(word(package(&[(
            "word/document.xml",
            "<!DOCTYPE document SYSTEM 'file:///etc/passwd'><document><t>Invalid</t></document>",
        )]))
        .is_none());
    }
}
