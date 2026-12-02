import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { COMMITTED_PDFS, requirePdfTools } from './synthetic-media.mjs'

// 已提交的文本 PDF 必须与生成器输出逐字节一致：任何本地修改都会让新克隆的样本与来源脱节。
// 生成器只写未压缩的 PDF 与固定元数据，因此这里可以要求完全相等，而不只是“能解析”。
const generated = () => new Map(Object.entries(COMMITTED_PDFS))
const bytes = build => Buffer.from(build(), 'latin1')

for (const [name, build] of generated()) {
  test(`已提交样本 ${name} 可再生`, () => {
    requirePdfTools()
    const committed = readFileSync(fileURLToPath(new URL(name, import.meta.url)))
    const fresh = bytes(build)
    assert.equal(fresh.subarray(0, 5).toString('latin1'), '%PDF-', `${name} 不是 PDF`)
    assert.ok(committed.equals(fresh), `${name} 与 synthetic-media.mjs 生成结果不一致；请用 node -e "import('./synthetic-media.mjs').then(m => m.writeCommittedPdfs('.'))" 重新生成并复核`)
  })
}