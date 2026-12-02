import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { FONT_WOFF_BASE64, FONT_SHA256 } from './inter-font.mjs'
import { parseFont, rasterize } from './font-raster.mjs'

// 专项验收共用的可再生产品样本：只写入固定测试词，不含用户资料、语音或真实媒体，也不读取 .audit。
// 扫描页文字用内嵌的 Inter 字体（OFL）由本目录 font-raster.mjs 渲染，纯 JavaScript，不依赖本机字体或系统 API；
// PDF 结构、文本流与 LRU 缓存键的扫描页光栅在所有平台逐字节一致，因此已提交 PDF 可精确再生。
// 扫描页与媒体里的 JPEG 由 ffmpeg 编码，字节随 ffmpeg 版本变化，只固定可观察形状（流类型、时长、页面方法）。
export const TOKENS = {
  scanned: 'SCANNED ORCHID 73429',
  native: 'NATIVE TEXT PEACH 58273 SECTION',
  short: 'pdfindextoken',
}

// 生成 PDF、字幕和媒体所需的命令行工具；缺失时给出明确前提而不是读取私人样本。
export function requirePdfTools() {
  for (const name of ['ffmpeg', 'pdftotext', 'pdfinfo', 'pdftoppm', 'tesseract']) {
    assert.equal(spawnSync(name, ['-version'], { stdio: 'ignore' }).error, undefined, `缺少必需命令行工具 ${name}；安装前提见 linkly-bs/verify/fixtures/README.md`)
  }
}

// 单输入走 stdin；第二输入写入本机临时目录（ffmpeg 不接受重复的 pipe 输入），用完立即删除。
export function ffmpeg(args, first) {
  const out = spawnSync('ffmpeg', args, { input: first, stdio: ['pipe', 'pipe', 'pipe', 'pipe'], maxBuffer: 64 * 1024 * 1024 })
  assert.equal(out.status, 0, `ffmpeg ${args.slice(0, 6).join(' ')} 失败：${out.stderr}`)
  return out.stdout
}
function withFiles(inputs, run) {
  const dir = mkdtempSync(join(tmpdir(), 'linkly-synthetic-'))
  try {
    const paths = inputs.map((bytes, index) => { const file = join(dir, `input-${index}`); writeFileSync(file, bytes); return file })
    return run(paths)
  } finally { rmSync(dir, { recursive: true, force: true }) }
}

// 单页未压缩 PDF：文本流不压缩，xref 与对象偏移由本模块计算，生成结果跨平台逐字节一致。
export function nativePdf(text, { title, createdAt } = {}) {
  const stream = `BT /F1 28 Tf 40 60 Td (${text}) Tj ET`
  const info = ['<<', ...(title === undefined ? [] : [`/Title (${title})`]), '/Producer (linkly-bs/verify/fixtures/synthetic-media.mjs)', ...(createdAt === undefined ? [] : [`/CreationDate (${createdAt})`]), '>>'].join(' ')
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 500 120] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    info,
  ]
  let pdf = '%PDF-1.4\n'; const offsets = []
  for (const object of objects) { offsets.push(pdf.length); pdf += `${offsets.length} 0 obj\n${object}\nendobj\n` }
  const xref = pdf.length
  pdf += 'xref\n0 7\n0000000000 65535 f \n' + offsets.map(offset => String(offset).padStart(10, '0') + ' 00000 n \n').join('')
  return pdf + `trailer\n<< /Size 7 /Root 1 0 R /Info ${objects.length} 0 R >>\nstartxref\n${xref}\n%%EOF\n`
}

const PAGE = { width: 772, height: 300 }
const RASTER = { width: 2400, height: 1200 }
const SCAN_PIXEL = { width: 1600, height: 800 }
const SCAN_TEXT = { size: 60, x: 84, baseline: 482 }

// 扫描页光栅：白底 + 一行黑色测试词，位置与历史样本对齐（字形约 rows 438–482，cols 87–823）。
function scannedPageRgb() {
  const font = parseFont(Buffer.from(FONT_WOFF_BASE64, 'base64'))
  return rasterize(font, TOKENS.scanned, { ...SCAN_TEXT, width: SCAN_PIXEL.width, height: SCAN_PIXEL.height })
}

// 两页混合 PDF：第 1 页整页只有图像（需要 OCR），第 2 页是原生文字。
// 扫描页图像与历史样本同词同位置，便于与既有证据对照；不含任何真实扫描件片段。
export function mixedScannedNativePdf() {
  const rgb = scannedPageRgb()
  const ppm = Buffer.concat([Buffer.from(`P6\n${SCAN_PIXEL.width} ${SCAN_PIXEL.height}\n255\n`, 'latin1'), rgb])
  const raster = ffmpeg(['-v', 'error', '-f', 'image2pipe', '-i', 'pipe:0', '-vf', `scale=${RASTER.width}:${RASTER.height}:flags=neighbor`, '-q:v', '3', '-pix_fmt', 'yuv420p', '-f', 'image2pipe', '-vcodec', 'mjpeg', 'pipe:1'], ppm)
  const usage = `q ${PAGE.width} 0 0 ${PAGE.height} 0 0 cm /Im1 Do Q`
  const text = `BT /F1 30 Tf 0.0134 Tc 60 206 Td (${TOKENS.native}) Tj 0 Tc ET`
  const entries = [
    ['<< /Type /Catalog /Pages 2 0 R >>'],
    ['<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>'],
    [`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${PAGE.width} ${PAGE.height}] /Resources << /XObject << /Im1 6 0 R >> >> /Contents 8 0 R >>`],
    [`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${PAGE.width} ${PAGE.height}] /Resources << /Font << /F1 5 0 R >> >> /Contents 9 0 R >>`],
    ['<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>'],
    [`<< /Type /XObject /Subtype /Image /Width ${RASTER.width} /Height ${RASTER.height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${raster.length} >>`, Buffer.from('\nstream\n', 'latin1'), raster, Buffer.from('\nendstream', 'latin1')],
    ['<< /Title (mixed scanned and native synthetic page) /Producer (linkly-bs/verify/fixtures/synthetic-media.mjs) /CreationDate (D:20260101000000Z) /Font (Inter OFL, ' + FONT_SHA256.slice(0, 16) + ') >>'],
    [`<< /Length ${usage.length} >>`, Buffer.from(`\nstream\n${usage}\nendstream`, 'latin1')],
    [`<< /Length ${text.length} >>`, Buffer.from(`\nstream\n${text}\nendstream`, 'latin1')],
  ]
  const parts = [Buffer.from('%PDF-1.4\n', 'latin1')]; const offsets = []; let cursor = parts[0].length
  for (const [index, entry] of entries.entries()) {
    const head = Buffer.from(`${index + 1} 0 obj\n`, 'latin1'), dict = Buffer.from(`${entry[0]}\n`, 'latin1'), tail = Buffer.from('\nendobj\n', 'latin1')
    offsets.push(cursor); parts.push(head, dict, ...entry.slice(1), tail)
    cursor += head.length + dict.length + entry.slice(1).reduce((sum, chunk) => sum + chunk.length, 0) + tail.length
  }
  const xref = cursor
  parts.push(Buffer.from(`xref\n0 ${entries.length + 1}\n0000000000 65535 f \n${offsets.map(offset => `${String(offset).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size ${entries.length + 1} /Root 1 0 R /Info 7 0 R >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1'))
  return Buffer.concat(parts)
}

// 静音、无音轨 MP4：字幕、无音轨和电源暂停场景使用，不含任何用户媒体。
export function silentVideo(duration = 2) {
  return ffmpeg(['-v', 'error', '-f', 'lavfi', '-i', `color=c=0x101010:s=320x240:d=${duration}:r=10`, '-t', `${duration}`, '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-preset', 'ultrafast', '-movflags', 'frag_keyframe+empty_moov', '-f', 'mp4', 'pipe:1'])
}

// 单声道正弦音轨：用于“有音轨但未开启 ASR”的分支，不含语音，因此不会被误认为真实识别结果。
export function syntheticWav(seconds = 2) {
  return ffmpeg(['-v', 'error', '-f', 'lavfi', '-i', `sine=frequency=440:sample_rate=16000:duration=${seconds}`, '-ac', '1', '-c:a', 'pcm_s16le', '-f', 'wav', 'pipe:1'])
}

export function speechVideo(video, wav) {
  return withFiles([video, wav], ([first, second]) => ffmpeg(['-v', 'error', '-i', first, '-i', second, '-map', '0:v:0', '-map', '1:a:0', '-c:v', 'copy', '-c:a', 'aac', '-movflags', 'frag_keyframe+empty_moov', '-f', 'mp4', 'pipe:1']))
}

export function embedSubtitles(video, srt) {
  return withFiles([video, Buffer.from(srt, 'utf8')], ([first, second]) => ffmpeg(['-v', 'error', '-i', first, '-f', 'srt', '-i', second, '-map', '0:v:0', '-map', '1:s:0', '-c:v', 'copy', '-c:s', 'mov_text', '-movflags', 'frag_keyframe+empty_moov', '-f', 'mp4', 'pipe:1']))
}

export function padMedia(video, bytes) {
  const box = Buffer.alloc(bytes + 8); box.writeUInt32BE(box.length); box.write('free', 4, 'latin1')
  return Buffer.concat([video, box])
}

export function srt(...lines) {
  return lines.map((line, index) => `${index + 1}\n00:00:0${index},000 --> 00:00:0${index + 1},000\n${line}\n`).join('\n')
}
// 文本 PDF 合成文件：字节固定，用于核对跨平台样本一致与设置/版本回读。
export const COMMITTED_PDFS = {
  'short-native.pdf': () => nativePdf(TOKENS.short, { title: 'short native synthetic page', createdAt: 'D:20260101000000Z' }),
  'mixed-scanned-native.pdf': () => mixedScannedNativePdf(),
}

export async function writeCommittedPdfs(directory) {
  const { mkdir, writeFile } = await import('node:fs/promises')
  await mkdir(directory, { recursive: true })
  for (const [name, build] of Object.entries(COMMITTED_PDFS)) await writeFile(join(directory, name), build())
  return Object.fromEntries(Object.entries(COMMITTED_PDFS).map(([name]) => [name, join(directory, name)]))
}