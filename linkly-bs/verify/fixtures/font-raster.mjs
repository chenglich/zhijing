import assert from 'node:assert/strict'
import { inflateSync } from 'node:zlib'

// 极小的 TrueType/OpenType 光栅器：只支持生成扫描页所需的部分（cmap 4/12、loca、glyf 简单与复合字形）。
// 之所以自己实现而不是引入渲染库：样本必须能在任何 Node 24 环境离线、逐字节重现，
// 且不依赖本机字体、Cairo/FreeType 或系统 API。

function tables(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const count = view.getUint16(4)
  const found = {}
  for (let index = 0; index < count; index += 1) {
    const at = 12 + index * 16
    const tag = bytes.subarray(at, at + 4).toString('latin1')
    found[tag] = { offset: view.getUint32(at + 8), length: view.getUint32(at + 12) }
  }
  return { view, found }
}

function woffToSfnt(woff) {
  const view = new DataView(woff.buffer, woff.byteOffset, woff.byteLength)
  const signature = view.getUint32(0)
  const flavor = view.getUint32(4)
  const entries = view.getUint16(12)
  const records = []
  for (let index = 0; index < entries; index += 1) {
    const at = 44 + index * 20
    records.push({ tag: woff.subarray(at, at + 4), offset: view.getUint32(at + 4), compLength: view.getUint32(at + 8), origLength: view.getUint32(at + 12) })
  }
  const dir = Buffer.alloc(12 + entries * 16)
  dir.writeUInt32BE(0x00010000, 0)
  dir.writeUInt16BE(entries, 4)
  // searchRange / entrySelector / rangeShift 只是提示值，部分解析器会校验范围；按 spec 计算并做上界保护。
  const p = Math.min(15, Math.floor(Math.log2(entries))); const searchRange = 2 ** p * 16
  dir.writeUInt16BE(Math.min(0xffff, searchRange), 6); dir.writeUInt16BE(p, 8); dir.writeUInt16BE(Math.max(0, entries * 16 - searchRange), 10)
  let cursor = dir.length; const bodies = []
  for (const [index, record] of records.entries()) {
    const raw = woff.subarray(record.offset, record.offset + record.compLength)
    const body = record.compLength === record.origLength ? raw : inflateSync(raw)
    assert.equal(body.length, record.origLength, `${record.tag} 长度不符`)
    record.tag.copy(dir, 12 + index * 16); dir.writeUInt32BE(cursor, 12 + index * 16 + 8); dir.writeUInt32BE(body.length, 12 + index * 16 + 12)
    bodies.push(body); cursor += body.length
    while (cursor % 4) { bodies.push(Buffer.alloc(4 - (cursor % 4))); cursor += 4 - (cursor % 4) }
  }
  void flavor
  return Buffer.concat([dir, ...bodies])
}

export function parseFont(input) {
  const woff = input.subarray(0, 4).toString('latin1') === 'wOFF'
  const bytes = woff ? woffToSfnt(input) : input
  const { view, found } = tables(bytes)
  for (const tag of ['head', 'loca', 'glyf', 'hhea', 'hmtx', 'cmap', 'maxp']) assert.ok(found[tag], `字体缺少 ${tag} 表`)
  const head = found.head.offset
  const longLoca = view.getInt16(head + 50) === 1
  const glyphCount = view.getUint16(found.maxp.offset + 4)
  const unitsPerEm = view.getUint16(found.head.offset + 18)
  const ascender = view.getInt16(found.hhea.offset + 4), descender = view.getInt16(found.hhea.offset + 6)
  const lines = view.getUint16(found.hhea.offset + 34)
  const advances = Array.from({ length: glyphCount }, (_, glyph) => view.getUint16(found.hmtx.offset + Math.min(glyph, lines - 1) * 4))
  const loca = index => longLoca ? view.getUint32(found.loca.offset + index * 4) : view.getUint16(found.loca.offset + index * 2) * 2
  const cmap = parseCmap(bytes, view, found.cmap.offset)
  return { bytes, view, glyf: found.glyf.offset, glyphCount, unitsPerEm, ascender, descender, advances, loca, cmap }
}

function parseCmap(bytes, view, base) {
  const count = view.getUint16(base + 2); const subtables = []
  for (let index = 0; index < count; index += 1) {
    const platform = view.getUint16(base + 4 + index * 8), encoding = view.getUint16(base + 6 + index * 8)
    subtables.push({ platform, encoding, offset: base + view.getUint32(base + 8 + index * 8) })
  }
  const chosen = subtables.find(s => s.platform === 3 && s.encoding === 1) ?? subtables.find(s => s.platform === 0)
  assert.ok(chosen, '字体缺少 Unicode cmap')
  const at = chosen.offset, format = view.getUint16(at)
  if (format === 4) {
    const segments = view.getUint16(at + 6) / 2
    const ends = at + 14, starts = ends + segments * 2 + 2, deltas = starts + segments * 2, ranges = deltas + segments * 2
    return code => {
      for (let index = 0; index < segments; index += 1) {
        if (code > view.getUint16(ends + index * 2)) continue
        const start = view.getUint16(starts + index * 2)
        if (code < start) return 0
        const delta = view.getInt16(deltas + index * 2), range = view.getUint16(ranges + index * 2)
        if (range === 0) return (code + delta) & 0xffff
        const glyph = view.getUint16(ranges + index * 2 + range + (code - start) * 2)
        return glyph === 0 ? 0 : (glyph + delta) & 0xffff
      }
      return 0
    }
  }
  if (format === 12) {
    const groups = view.getUint32(at + 12)
    return code => {
      for (let index = 0; index < groups; index += 1) {
        const start = view.getUint32(at + 16 + index * 12), end = view.getUint32(at + 20 + index * 12)
        if (code >= start && code <= end) return view.getUint32(at + 24 + index * 12) + (code - start)
      }
      return 0
    }
  }
  throw new Error(`不支持的 cmap 格式 ${format}`)
}

// 取字形轮廓为绝对坐标的折线点（y 向上，字体单位）。
export function outline(font, glyph, depth = 0) {
  assert.ok(depth < 8, '复合字形嵌套过深')
  if (glyph === 0 || glyph >= font.glyphCount) return []
  const start = font.glyf + font.loca(glyph), end = font.glyf + font.loca(glyph + 1)
  if (end <= start) return []
  const view = font.view, contours = view.getInt16(start)
  if (contours >= 0) return simple(font, start, contours)
  return compound(font, start, depth)
}

function simple(font, start, contours) {
  const view = font.view
  let at = start + 10
  const endPoints = Array.from({ length: contours }, (_, index) => { const point = view.getUint16(at + index * 2); return point })
  at += contours * 2
  const instructions = view.getUint16(at); at += 2 + instructions
  const total = endPoints.at(-1) + 1
  const flags = []
  while (flags.length < total) {
    const flag = view.getUint8(at); at += 1
    flags.push(flag)
    if (flag & 8) { const repeat = view.getUint8(at); at += 1; for (let index = 0; index < repeat; index += 1) flags.push(flag) }
  }
  // TrueType 规定全部 x 增量先连续存放，再存全部 y 增量；两者不能交错读取。
  let x = 0, y = 0
  const xs = flags.map(flag => { if (flag & 2) { const value = view.getUint8(at); at += 1; x += flag & 16 ? value : -value } else if (!(flag & 16)) { x += view.getInt16(at); at += 2 } return x })
  const points = xs.map((value, index) => { const flag = flags[index]; if (flag & 4) { const step = view.getUint8(at); at += 1; y += flag & 32 ? step : -step } else if (!(flag & 32)) { y += view.getInt16(at); at += 2 } return { x: value, y, onCurve: (flag & 1) === 1 } })
  const paths = []; let from = 0
  for (const last of endPoints) { paths.push(points.slice(from, last + 1)); from = last + 1 }
  return paths
}

function compound(font, start, depth) {
  const view = font.view; let at = start + 10
  const paths = []
  for (;;) {
    const flags = view.getUint16(at); at += 2
    const glyph = view.getUint16(at); at += 2
    let dx, dy
    if (flags & 1) { dx = view.getInt16(at); dy = view.getInt16(at + 2); at += 4 }
    else { dx = view.getInt8(at); dy = view.getInt8(at + 1); at += 2 }
    let a = 1, b = 0, c = 0, d = 1
    if (flags & 8) { a = d = view.getInt16(at) / 16384; at += 2 }
    else if (flags & 64) { a = view.getInt16(at) / 16384; d = view.getInt16(at + 2) / 16384; at += 4 }
    else if (flags & 128) { a = view.getInt16(at) / 16384; b = view.getInt16(at + 2) / 16384; c = view.getInt16(at + 4) / 16384; d = view.getInt16(at + 6) / 16384; at += 8 }
    for (const path of outline(font, glyph, depth + 1)) {
      paths.push(path.map(point => ({ x: a * point.x + c * point.y + dx, y: b * point.x + d * point.y + dy, onCurve: point.onCurve })))
    }
    if (!(flags & 32)) break
  }
  return paths
}

// 二次贝塞尔按固定步数采样，保证同一输入的采样点完全一致。
function flatten(path, steps = 8) {
  const points = path.map(point => point)
  const first = points[0], last = points.at(-1)
  // 轮廓是闭合回路：起点若为曲线点，起点取首末控制点的中点，并把首点追加到末尾，
  // 否则最后一个控制点到起点的闭合段会丢失，字形底部会被切平（"D"/"O" 的字腔也就填不回来了）。
  const startPoint = first.onCurve ? first : last.onCurve ? last : { x: (first.x + last.x) / 2, y: (first.y + last.y) / 2 }
  const ordered = first.onCurve ? [...points.slice(1), first] : [...points.slice(1), first]
  const polyline = [{ x: startPoint.x, y: startPoint.y }]
  let control = null
  for (const point of ordered) {
    if (point.onCurve) {
      if (control) { for (let step = 1; step <= steps; step += 1) { const t = step / steps; const u = 1 - t; polyline.push({ x: u * u * polyline.at(-1).x + 2 * u * t * control.x + t * t * point.x, y: u * u * polyline.at(-1).y + 2 * u * t * control.y + t * t * point.y }) } control = null }
      else polyline.push({ x: point.x, y: point.y })
    } else if (control) {
      const mid = { x: (control.x + point.x) / 2, y: (control.y + point.y) / 2 }
      for (let step = 1; step <= steps; step += 1) { const t = step / steps; const u = 1 - t; polyline.push({ x: u * u * polyline.at(-1).x + 2 * u * t * control.x + t * t * mid.x, y: u * u * polyline.at(-1).y + 2 * u * t * control.y + t * t * mid.y }) }
      control = point
    } else control = point
  }
  return polyline
}

// 水平扫描线填充（非零环绕），按 3x 超采样做灰度抗锯齿。
export function rasterize(font, text, { size, x, baseline, width, height, scale = 3, color = 0, background = 255 }) {
  const canvas = new Uint8Array(width * height * scale * scale).fill(background)
  // size 为字号（相对 em）；PDF 的 Tf 字号与字体 em 一一对应，不能拿 hhea 的 ascender−descender 当分母。
  const unit = size / font.unitsPerEm
  let pen = x * scale
  for (const character of text) {
    const glyph = font.cmap(character.codePointAt(0))
    // 同一字形的全部轮廓一起填充，非零环绕才能把字腔（如 O、D、R 的孔）正确挖空。
    const contours = outline(font, glyph).map(path => flatten(path).map(point => ({ x: pen + point.x * unit * scale, y: (baseline * scale) - point.y * unit * scale })))
    fill(canvas, contours, width * scale, height * scale, color)
    pen += font.advances[glyph] * unit * scale
  }
  const output = Buffer.alloc(width * height * 3)
  for (let row = 0; row < height; row += 1) for (let column = 0; column < width; column += 1) {
    let sum = 0
    for (let dy = 0; dy < scale; dy += 1) for (let dx = 0; dx < scale; dx += 1) sum += canvas[(row * scale + dy) * width * scale + column * scale + dx]
    const value = Math.round(sum / (scale * scale))
    const at = (row * width + column) * 3
    output[at] = value; output[at + 1] = value; output[at + 2] = value
  }
  return output
}

// 扫描线覆盖区间用超采样像素中心判定（x+0.5 落在 [from,to) 内），保证半开区间一致。
function span(canvas, y, from, to, width, color) {
  const start = Math.max(0, Math.ceil(from - 0.5)), end = Math.min(width - 1, Math.ceil(to - 0.5) - 1)
  for (let x = start; x <= end; x += 1) canvas[y * width + x] = color
}

function fill(canvas, contours, width, height, color) {
  const ys = contours.flatMap(polyline => polyline.map(point => point.y))
  const top = Math.max(0, Math.floor(Math.min(...ys))), bottom = Math.min(height - 1, Math.ceil(Math.max(...ys)))
  for (let y = top; y <= bottom; y += 1) {
    // 非零环绕：记录每个交点的方向，累加后仅填充 winding≠0 的区间，字形内部的“孔”才不会被填实。
    const crossings = []
    for (const polyline of contours) for (let index = 0; index < polyline.length; index += 1) {
      const a = polyline[index], b = polyline[(index + 1) % polyline.length]
      if (a.y === b.y) continue
      if ((a.y <= y && b.y > y) || (b.y <= y && a.y > y)) crossings.push({ x: a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x), direction: b.y < a.y ? 1 : -1 })
    }
    crossings.sort((left, right) => left.x - right.x)
    // 所有轮廓合并后按 x 排序；从 winding 由 0 变非零处开区间，回到 0 时闭合。
    // 不能按“相邻两个交点”成对填充，否则外轮廓在字腔内侧的区间会被当成填充区。
    let winding = 0, open = null
    for (const crossing of crossings) {
      const before = winding
      winding += crossing.direction
      if (before === 0 && winding !== 0) open = crossing.x
      else if (before !== 0 && winding === 0) { span(canvas, y, open, crossing.x, width, color); open = null }
    }
  }
}