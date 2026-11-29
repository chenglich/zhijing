import { execFileSync } from 'node:child_process'
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'

const relationships = 'http://schemas.openxmlformats.org/package/2006/relationships'
const documentRelationships = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const spreadsheet = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const word = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const typesNamespace = 'http://schemas.openxmlformats.org/package/2006/content-types'

function rels(...items) {
  return '<Relationships xmlns="' + relationships + '">' +
    items.map(([id, type, target]) => '<Relationship Id="' + id + '" Type="' + documentRelationships +
      '/' + type + '" Target="' + target + '"/>').join('') + '</Relationships>'
}

function types(...items) {
  return '<Types xmlns="' + typesNamespace + '">' +
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
    '<Default Extension="xml" ContentType="application/xml"/>' +
    items.map(([path, type]) => '<Override PartName="/' + path + '" ContentType="' + type + '"/>').join('') +
    '</Types>'
}

async function pack(directory, destination, entries) {
  for (const [name, contents] of Object.entries(entries)) {
    const path = join(directory, name)
    await mkdir(dirname(path), { recursive: true })
    await writeFile(path, '<?xml version="1.0" encoding="UTF-8"?>' + contents)
  }
  execFileSync('zip', ['-q', destination, ...Object.keys(entries)], { cwd: directory })
}

export async function officeFixtures(temp, root) {
  await pack(join(temp, 'word'), join(root, 'memo.docx'), {
    '[Content_Types].xml': types(['word/document.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml']),
    '_rels/.rels': rels(['rId1', 'officeDocument', 'word/document.xml']),
    'word/document.xml': '<w:document xmlns:w="' + word + '"><w:body><w:p><w:r><w:t>计划验收 wordindextoken</w:t></w:r></w:p></w:body></w:document>',
  })
  await pack(join(temp, 'spreadsheet'), join(root, 'ledger.xlsx'), {
    '[Content_Types].xml': types(
      ['xl/workbook.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml'],
      ['xl/worksheets/sheet1.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml'],
      ['xl/sharedStrings.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml'],
    ),
    '_rels/.rels': rels(['rId1', 'officeDocument', 'xl/workbook.xml']),
    'xl/workbook.xml': '<workbook xmlns="' + spreadsheet + '" xmlns:r="' + documentRelationships +
      '"><sheets><sheet name="收入表" sheetId="1" r:id="rId1"/></sheets></workbook>',
    'xl/_rels/workbook.xml.rels': rels(['rId1', 'worksheet', 'worksheets/sheet1.xml'], ['rId2', 'sharedStrings', 'sharedStrings.xml']),
    'xl/sharedStrings.xml': '<sst xmlns="' + spreadsheet + '"><si><t>sheetindextoken</t></si></sst>',
    'xl/worksheets/sheet1.xml': '<worksheet xmlns="' + spreadsheet +
      '"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>行内文本</t></is></c><c r="C1"><v>42</v></c></row></sheetData></worksheet>',
  })
  await writeFile(join(root, 'records.csv'), '\ufeff商品,备注\r\n样品,"csvindextoken, 含逗号"\r\n')
  await writeFile(join(root, 'broken.docx'), 'not an OOXML package')
}

export async function extraFormatFixtures(temp, root) {
  const presentation = 'http://schemas.openxmlformats.org/presentationml/2006/main'
  const drawing = 'http://schemas.openxmlformats.org/drawingml/2006/main'
  await pack(join(temp, 'slides'), join(root, 'slides.pptx'), {
    '[Content_Types].xml': types(
      ['ppt/presentation.xml', 'application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml'],
      ['ppt/slides/slide1.xml', 'application/vnd.openxmlformats-officedocument.presentationml.slide+xml'],
    ),
    '_rels/.rels': rels(['rId1', 'officeDocument', 'ppt/presentation.xml']),
    'ppt/presentation.xml': '<p:presentation xmlns:p="' + presentation + '" xmlns:r="' +
      documentRelationships + '"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>',
    'ppt/_rels/presentation.xml.rels': rels(['rId1', 'slide', 'slides/slide1.xml']),
    'ppt/slides/slide1.xml': '<p:sld xmlns:p="' + presentation + '" xmlns:a="' + drawing +
      '"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>slidesindextoken</a:t></a:r>' +
      '</a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>',
  })
  const epubFolder = join(temp, 'epub')
  await mkdir(epubFolder)
  await writeFile(join(epubFolder, 'mimetype'), 'application/epub+zip')
  const ebook = join(root, 'book.epub')
  execFileSync('zip', ['-q', '-0', ebook, 'mimetype'], { cwd: epubFolder })
  await pack(epubFolder, ebook, {
    'META-INF/container.xml': '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">' +
      '<rootfiles><rootfile full-path="OPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
    'OPS/content.opf': '<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="id">' +
      '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">book-example</dc:identifier>' +
      '<dc:title>样本电子书</dc:title><dc:language>zh</dc:language></metadata>' +
      '<manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/></manifest>' +
      '<spine><itemref idref="chapter"/></spine></package>',
    'OPS/chapter.xhtml': '<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>章节一</h1>' +
      '<p>epubindextoken</p></body></html>',
  })
  await writeFile(join(root, 'page.html'), '<!doctype html><meta charset="utf-8"><body><p>htmlindextoken &amp; 本机</p>' +
    '<script>unsearchablescriptmarker</script><style>.unsearchablestylemarker{display:none}</style></body>')
  if (process.platform === 'darwin') {
    const rich = join(root, 'notes.rtf')
    await writeFile(rich, '{\\rtf1\\ansi Rich text rtfindexmarker}')
    const text = join(temp, 'word97.txt')
    await writeFile(text, 'Legacy Word docindexmarker')
    execFileSync('/usr/bin/textutil', ['-convert', 'doc', '-output', join(root, 'legacy.doc'), text])
  }
}
