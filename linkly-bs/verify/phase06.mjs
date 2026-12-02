import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { access, copyFile, mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { COMMITTED_PDFS, embedSubtitles, mixedScannedNativePdf, nativePdf, padMedia, requirePdfTools, silentVideo, SPEECH, speechVideo, speechWav, srt, TOKENS } from './fixtures/synthetic-media.mjs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { DatabaseSync } from 'node:sqlite'

const project = fileURLToPath(new URL('../', import.meta.url))
const require = createRequire(resolve(process.env.LINKLY_VERIFY_DEPS ?? fileURLToPath(new URL('../../', import.meta.url)), 'package.json'))
const { chromium } = require('playwright')
const binary = process.env.LINKLY_VERIFY_BINARY ?? join(project, 'server/target/debug/linkly-server')
const port = process.env.LINKLY_PHASE06_PORT ?? '17864', base = `http://127.0.0.1:${port}`
const evidence = join(project, '.audit/06-evidence')
const temp = await realpath(await mkdtemp(join(tmpdir(), 'linkly-phase06-')))
const fixture = join(temp, 'sources'), data = join(temp, 'data')
const cases = [], screenshots = [], errors = []
// 样本由 fixtures/synthetic-media.mjs 在本机合成，不读取任何 .audit 私人样本。
requirePdfTools()
const fixtures = {}
const sample = name => join(temp, 'fixtures', name)
const generatedAt = new Date().toISOString()
const result = { verified: false, started_at: new Date().toISOString(), port, cases, screenshots, browser_errors: errors }
let service, browser, token, page
await Promise.all([mkdir(fixture), mkdir(evidence, { recursive: true }), access(binary)])
assert.equal(await fetch(base).then(() => true, () => false), false, '验收端口已被占用')
await rm(join(evidence, 'failure.png'), { force: true })

async function until(fn, label, timeout = 45000, interval = 100) {
  const deadline = Date.now() + timeout; let error
  do { try { return await fn() } catch (cause) { error = cause; await delay(interval) } } while (Date.now() < deadline)
  throw new Error(label, { cause: error })
}
async function check(name, run) {
  const entry = { name, status: 'running' }; cases.push(entry)
  console.log(`验收 ${name}`)
  try { entry.evidence = await run(); entry.status = 'passed' }
  catch (error) { entry.status = 'failed'; entry.error = error.stack; if (error.cause) entry.cause = error.cause.stack; throw error }
  finally { await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2)) }
}
async function start(overrides = {}) {
  const child = spawn(binary, [], { env: { ...process.env, LINKLY_PORT: port, LINKLY_DATA_DIR: data, LINKLY_PUBLIC_DIR: join(project, 'web/.output/public'), LINKLY_WATCH_FIXTURE_DIR: join(temp, 'watch'), ...overrides }, stdio: ['ignore', 'pipe', 'pipe'] })
  service = { child, exited: new Promise(done => child.once('close', done)) }
  child.stderr.on('data', bytes => process.stderr.write(bytes))
  child.on('error', error => console.error(error))
  await until(async () => { assert.equal(child.exitCode, null); assert.equal((await fetch(base + '/api/v1/index/status')).status, 200) }, '服务启动')
}
async function stop() {
  if (!service) return
  const active = service; service = undefined
  active.child.kill('SIGTERM')
  const timer = setTimeout(() => active.child.kill('SIGKILL'), 3000)
  try { await active.exited } finally { clearTimeout(timer) }
}
async function request(path, body, method = body === undefined ? 'GET' : 'POST', agent = false) {
  const response = await fetch(base + path, { method, headers: { Origin: base, 'content-type': 'application/json', ...(agent ? { authorization: `Bearer ${token}` } : {}) }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })
  const value = await response.json(); assert.ok(response.ok, `${response.status} ${path} ${JSON.stringify(value)}`); return value
}
const search = query => request('/api/v1/search', { query })
const agentSearch = query => request('/api/v1/agent/search', { query }, 'POST', true)
const read = id => request(`/api/v1/documents/${id}/read`)
async function settings(patch) { return request('/api/v1/index/enhancements', { ...await request('/api/v1/index/enhancements'), ...patch }, 'PUT') }
function dbRows(query, ...args) { const db = new DatabaseSync(join(data, 'linkly.sqlite3'), { readOnly: true }); try { return db.prepare(query).all(...args) } finally { db.close() } }
async function idFor(query) { return until(async () => { const hit = (await search(query)).hits.find(hit => hit.kind === 'filename' && hit.title.toLowerCase().includes(query.toLowerCase())); assert.ok(hit, query); return hit.id }, `文件名可搜 ${query}`) }
async function bodyReady(id, expected) { return until(async () => { const doc = await read(id); assert.match(doc.body, expected); assert.equal(doc.processing.status, 'complete'); return doc }, `正文完成 ${id}`, 120000) }
// 在系统临时目录内合成本次运行的样本，结束后随临时目录一起删除；不写 .audit，也不读取任何私人媒体。
async function buildFixtures() {
  const dir = join(temp, 'fixtures'); await mkdir(dir, { recursive: true })
  const silent = silentVideo(2), embedded = embedSubtitles(silent, srt('embeddedapricot76391')), voice = speechWav(), speech = speechVideo(silent, voice), large = padMedia(embedded, 4 * 1024 * 1024)
  for (const [name, bytes] of Object.entries({ 'mixed-scanned-native.pdf': mixedScannedNativePdf(), 'short-native.pdf': COMMITTED_PDFS['short-native.pdf'](), 'synthetic-speech.wav': voice, 'silent-video.mp4': silent, 'embedded-subtitle.mp4': embedded, 'speech.mp4': speech, 'large-video.mp4': large })) {
    await writeFile(join(dir, name), bytes)
    fixtures[name] = { bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex'), shape: name.endsWith('.pdf') ? 'pdf' : 'media' }
  }
  return fixtures
}
async function shot(name) { await page.screenshot({ path: join(evidence, name), fullPage: true }); screenshots.push(name) }
async function openModels() { await page.getByTestId('shell-footer').getByRole('button', { name: '索引管理', exact: true }).click(); await page.getByRole('navigation', { name: '索引管理页签' }).getByRole('button', { name: '索引', exact: true }).click(); await page.getByTestId('enhancement-ocr').waitFor() }
async function uiSearch(query) {
  await page.getByTestId('shell-primary').getByRole('button', { name: '找资料', exact: true }).click()
  await page.getByTestId('search-input').fill(query)
  const [response] = await Promise.all([
    page.waitForResponse(response => response.url().endsWith('/api/v1/search') && response.request().postDataJSON()?.query === query && response.status() === 200),
    page.getByTestId('search-submit').click(),
  ])
  await response.json()
  await until(async () => assert.equal(await page.getByTestId('search-submit').isEnabled(), true), '当前搜索完成')
  await page.getByText(`“${query}” 的结果`, { exact: true }).waitFor()
  await page.getByTestId('search-result').first().waitFor()
}
let mixedId, backfillId, audioId, videoId, silentId, subtitleId, sidecarId
try {
  await buildFixtures()
  result.environment = { node: process.version, binary, binary_sha256: createHash('sha256').update(await readFile(binary)).digest('hex'), generated_at: generatedAt, generator: 'linkly-bs/verify/fixtures/synthetic-media.mjs', fixtures }
  await start()
  await request('/api/v1/models/embedding', { enabled: false }, 'PUT')
  const source = await request('/api/v1/roots', { path: fixture })
  const library = await request('/api/v1/libraries', { name: 'Phase six', slug: 'phase-six', root_ids: [source.id] })
  await request('/api/v1/agent/settings', { enabled: true, library_ids: [library.id], notes_write_enabled: false }, 'PUT')
  token = (await request('/api/v1/agent/token', {})).token
  await check('PDF 文件名先于正文可搜，暂停后无正文', async () => {
    await request('/api/v1/index/actions', { action: 'pause' })
    await copyFile(sample('mixed-scanned-native.pdf'), join(fixture, 'phase06mixed.pdf'))
    mixedId = await idFor('phase06mixed')
    assert.equal((await search('ORCHID')).hits.length, 0)
    assert.equal((await agentSearch('phase06mixed')).hits[0].char_count, 0)
    const response = await fetch(base + `/api/v1/documents/${mixedId}/read`); assert.equal(response.status, 409)
    return { id: mixedId, filename_search: true, body_status: response.status }
  })
  await check('混合 PDF 逐页缓存后重启恢复并保持页序', async () => {
    await request('/api/v1/index/actions', { action: 'resume' })
    const cached = await until(() => { const rows = dbRows('SELECT page,method,body,source_hash FROM extraction_pages WHERE document_id=? ORDER BY page', mixedId); assert.equal(rows.length, 1); return rows }, '首个页面缓存', 45000, 10)
    await stop(); await start()
    const doc = await bodyReady(mixedId, /ORCHID/)
    assert.match(doc.body, /PEACH/); assert.match(doc.body, /58273/)
    assert.ok(doc.body.indexOf('ORCHID') < doc.body.indexOf('PEACH'))
    assert.equal(doc.processing.page_count, 2); assert.equal(doc.processing.ocr_count, 1)
    assert.deepEqual(dbRows('SELECT page,method,body,source_hash FROM extraction_pages WHERE document_id=? AND page=?', mixedId, cached[0].page), cached)
    await until(async () => assert.equal((await search('ORCHID')).hits[0]?.id, mixedId), 'PDF 提交检索索引')
    const agent = await request(`/api/v1/agent/read/${mixedId}`, undefined, 'GET', true)
    assert.match(agent.body, /ORCHID/); assert.equal(agent.processing.status, 'complete')
    return { cached_before_restart: cached.map(({ body, ...row }) => row), processing: doc.processing, body: doc.body }
  })
  await check('短原生 PDF 正文补充 OCR 时仍保留原始文字', async () => {
    await copyFile(sample('short-native.pdf'), join(fixture, 'phase06shortnative.pdf'))
    const id = await idFor('phase06shortnative')
    const doc = await bodyReady(id, /pdfindextoken/)
    await until(async () => assert.ok((await search('pdfindextoken')).hits.some(hit => hit.id === id)), '短原生 PDF 原始正文可搜')
    return { id, body: doc.body, processing: doc.processing }
  })
  await check('PDF 解析期间 Chrome 可切换页面且状态 API 响应', async () => {
    const mixed = sample('mixed-scanned-native.pdf')
    const out = spawnSync('pdfunite', [...Array(8).fill(mixed), join(fixture, 'phase06ongoing.pdf')], { encoding: 'utf8', timeout: 30000 })
    assert.equal(out.status, 0, out.stderr)
    const ongoingId = await idFor('phase06ongoing')
    await until(() => { const rows = dbRows('SELECT status,cached_pages FROM extraction_meta WHERE document_id=?', ongoingId); assert.equal(rows[0]?.status, 'processing'); assert.ok(rows[0].cached_pages < 16); return rows }, '多页 PDF 正在真实处理')
    browser = await chromium.launch({ channel: process.env.LINKLY_VERIFY_CHANNEL || undefined, headless: true })
    page = await browser.newPage({ viewport: { width: 1400, height: 950 } })
    page.on('pageerror', error => errors.push(error.message))
    await page.goto(base); await openModels()
    assert.ok(await page.getByTestId('enhancement-ocr').isVisible())
    const response = await fetch(base + '/api/v1/index/status', { signal: AbortSignal.timeout(5000) })
    assert.equal(response.status, 200); const status = await response.json(); assert.ok(status.pending > 0)
    await shot('responsive-during-pdf.png')
    const complete = await bodyReady(ongoingId, /ORCHID/)
    assert.equal(complete.processing.page_count, 16); assert.equal(complete.processing.ocr_count, 8)
    return { status_during_browser_navigation: status, completed: complete.processing }
  })
  await check('PDF 超过 100 页明确记录 PAGE_LIMIT', async () => {
    const mixed = sample('mixed-scanned-native.pdf')
    const out = spawnSync('pdfunite', [...Array(51).fill(mixed), join(fixture, 'phase06overlimit.pdf')], { encoding: 'utf8', timeout: 30000 })
    assert.equal(out.status, 0, out.stderr)
    const id = await idFor('phase06overlimit')
    const rows = await until(() => { const value = dbRows('SELECT status,error_code,truncated FROM extraction_meta WHERE document_id=?', id); assert.equal(value[0]?.error_code, 'PAGE_LIMIT'); assert.equal(value[0].truncated, 1); return value }, '页数上限明确失败')
    const response = await fetch(base + `/api/v1/documents/${id}/read`); assert.equal(response.status, 409)
    const failure = (await request('/api/v1/index/failures')).find(item => item.id === id); assert.equal(failure.error_code, 'PAGE_LIMIT')
    return { id, processing: rows[0], body_status: response.status, failure }
  })
  await check('缺失 PDF 工具明确失败，恢复工具后可重试', async () => {
    await stop(); await start({ PATH: '/usr/bin:/bin' })
    await writeFile(join(fixture, 'phase06missingtool.pdf'), nativePdf('missingtoolrecovered82467'))
    const id = await idFor('phase06missingtool')
    const failure = await until(async () => { const item = (await request('/api/v1/index/failures')).find(item => item.id === id); assert.equal(item?.error_code, 'TOOL_MISSING'); assert.match(item.reason, /缺少/); return item }, '缺失工具明确错误')
    await stop(); await start()
    const retry = await fetch(base + `/api/v1/index/failures/${id}/retry`, { method: 'POST', headers: { Origin: base } }); assert.equal(retry.status, 204)
    const doc = await bodyReady(id, /missingtoolrecovered82467/)
    return { failure, recovered: doc.processing }
  })
  await check('关闭 OCR 保留原生页，重启后开启自动补齐扫描页', async () => {
    await settings({ ocr_enabled: false })
    await copyFile(sample('mixed-scanned-native.pdf'), join(fixture, 'phase06backfill.pdf'))
    backfillId = await idFor('phase06backfill')
    const partial = await until(async () => { const doc = await read(backfillId); assert.equal(doc.processing.error_code, 'OCR_DISABLED'); assert.match(doc.body, /PEACH/); assert.ok(!doc.body.includes('ORCHID')); return doc }, 'OCR 关闭产生部分正文')
    await stop(); await start(); assert.equal((await request('/api/v1/index/enhancements')).ocr_enabled, false)
    await settings({ ocr_enabled: true })
    const completed = await bodyReady(backfillId, /ORCHID/)
    assert.equal(completed.processing.ocr_count, 1)
    return { partial: partial.processing, completed: completed.processing }
  })
  await check('修改 PDF 后立即淘汰旧正文，恢复后只出现新词', async () => {
    await request('/api/v1/index/actions', { action: 'pause' })
    await writeFile(join(fixture, 'phase06mixed.pdf'), nativePdf('replacementcobalt94731'))
    await until(async () => { const hits = (await search('ORCHID')).hits; assert.ok(!hits.some(hit => hit.id === mixedId)); assert.ok(hits.some(hit => hit.id === backfillId)) }, '旧源正文从检索剔除')
    assert.equal((await search('replacementcobalt94731')).hits.length, 0)
    await request('/api/v1/index/actions', { action: 'resume' })
    const doc = await bodyReady(mixedId, /replacementcobalt94731/)
    assert.ok(!doc.body.includes('ORCHID')); await until(async () => assert.equal((await search('replacementcobalt94731')).hits[0]?.id, mixedId), '替换 PDF 提交检索索引')
    return { revision: doc.revision, processing: doc.processing, body: doc.body }
  })
  await check('合成媒体，关闭 ASR 仍读取字幕并明确标记无音轨', async () => {
    await settings({ audio_transcription: false, video_transcription: false })
    await copyFile(sample('synthetic-speech.wav'), join(fixture, 'phase06audio.wav'))
    await copyFile(sample('silent-video.mp4'), join(fixture, 'phase06silent.mp4'))
    await copyFile(sample('embedded-subtitle.mp4'), join(fixture, 'phase06embedded.mp4'))
    await copyFile(sample('speech.mp4'), join(fixture, 'phase06speech.mp4'))
    await copyFile(sample('silent-video.mp4'), join(fixture, 'phase06sidecar.mp4'))
    await writeFile(join(fixture, 'phase06sidecar.srt'), srt('sidecaroldplum86273'))
    await copyFile(sample('large-video.mp4'), join(fixture, 'phase06large.mp4'))
    const mediaBytes = await readFile(sample('large-video.mp4'))
    // 4 MiB 以上的媒体仍应完整读取字幕（不触发媒体体积上限），而不是被裁断或整条失败。
    const largeId = await idFor('phase06large')
    const large = await bodyReady(largeId, /embeddedapricot76391/)
    assert.equal(large.processing.status, 'complete')
    audioId = await idFor('phase06audio'); videoId = await idFor('phase06speech'); silentId = await idFor('phase06silent'); subtitleId = await idFor('phase06embedded'); sidecarId = await idFor('phase06sidecar')
    await until(() => { const rows = dbRows('SELECT document_id,error_code FROM extraction_meta WHERE document_id IN (?,?,?) ORDER BY document_id', audioId, videoId, silentId); assert.ok(rows.some(row => row.document_id === audioId && row.error_code === 'ASR_DISABLED')); assert.ok(rows.some(row => row.document_id === videoId && row.error_code === 'ASR_DISABLED')); assert.ok(rows.some(row => row.document_id === silentId && row.error_code === 'NO_AUDIO')); return rows }, 'ASR_DISABLED 与 NO_AUDIO')
    const embedded = await bodyReady(subtitleId, /embeddedapricot76391/)
    const sidecar = await bodyReady(sidecarId, /sidecaroldplum86273/)
    return { embedded: embedded.body, sidecar: sidecar.body, large_media_bytes: mediaBytes.length, large_media_id: largeId, large_media_processing: large.processing, failures: dbRows('SELECT document_id,status,error_code FROM extraction_meta WHERE document_id IN (?,?,?)', audioId, videoId, silentId) }
  })
  await check('无效 SRT 不挡有效 VTT，VTT 修改使旧词失效', async () => {
    await copyFile(sample('silent-video.mp4'), join(fixture, 'phase06vttfallback.mp4'))
    await writeFile(join(fixture, 'phase06vttfallback.srt'), 'invalid synthetic subtitle')
    const vtt = join(fixture, 'phase06vttfallback.vtt')
    await writeFile(vtt, 'WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nvttoldnectarine98431\n')
    const id = await idFor('phase06vttfallback')
    await bodyReady(id, /vttoldnectarine98431/)
    await until(async () => assert.ok((await search('vttoldnectarine98431')).hits.some(hit => hit.id === id)), '有效 VTT 初始索引')
    await writeFile(vtt, 'WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nvttnewlychee31975\n')
    await until(async () => assert.equal((await search('vttoldnectarine98431')).hits.length, 0), 'VTT 修改剔除旧词')
    const doc = await bodyReady(id, /vttnewlychee31975/)
    await until(async () => assert.ok((await search('vttnewlychee31975')).hits.some(hit => hit.id === id)), 'VTT 新版本提交索引')
    return { id, body: doc.body, processing: doc.processing }
  })
  await check('开启 ASR 自动重试并完成真实 SenseVoice 转写', async () => {
    const checked = await request('/api/v1/models/asr/check', {})
    assert.equal(checked.asr.status, 'ready', JSON.stringify(checked.asr))
    await settings({ audio_transcription: true, video_transcription: true })
    // 断言固定句子里的两段词，不依赖正弦波的识别幻觉；标点与空白允许差异。
    const doc = await bodyReady(audioId, /人工智能/)
    assert.match(doc.body, /天气/); await until(async () => assert.ok((await search('人工智能')).hits.some(hit => hit.id === audioId)), '音频提交检索索引')
    const agent = await request(`/api/v1/agent/read/${audioId}`, undefined, 'GET', true); assert.match(agent.body, /人工智能/)
    for (const phrase of SPEECH.phrases) assert.ok(doc.body.includes(phrase), `音频转写缺少「${phrase}」：${doc.body}`)
    const video = await bodyReady(videoId, /人工智能/)
    for (const phrase of SPEECH.phrases) assert.ok(video.body.includes(phrase), `视频转写缺少「${phrase}」：${video.body}`)
    await until(async () => assert.ok((await search('人工智能')).hits.some(hit => hit.id === videoId)), '视频提交检索索引')
    return { audio_body: doc.body, video_body: video.body, processing: doc.processing, model: checked.asr, sentence: SPEECH.sentence }
  })
  await check('字幕编辑使旧词失效并收录新词，重启后仍可读', async () => {
    await writeFile(join(fixture, 'phase06sidecar.srt'), '1\n00:00:00,000 --> 00:00:01,000\nsidecarnewmango21987\n')
    await until(async () => assert.equal((await search('sidecaroldplum86273')).hits.length, 0), '旧字幕检索失效')
    await bodyReady(sidecarId, /sidecarnewmango21987/)
    await stop(); await start()
    assert.match((await read(sidecarId)).body, /sidecarnewmango21987/)
    const persisted = (await read(audioId)).body
    for (const phrase of SPEECH.phrases) assert.ok(persisted.includes(phrase), `重启后转写缺少「${phrase}」：${persisted}`)
    return { subtitle: (await read(sidecarId)).body, persisted_settings: await request('/api/v1/index/enhancements') }
  })
  await page.goto(base)
  await check('Chrome 设置持久化与真实 PDF 阅读元数据', async () => {
    await openModels()
    assert.deepEqual(await page.getByRole('navigation', { name: '索引管理页签' }).getByRole('button').evaluateAll(nodes => nodes.map(node => node.getAttribute('aria-label') ?? node.textContent.trim())), ['索引', '规则', '无法解析', '高级'])
    assert.equal(await page.getByTestId('enhancement-ocr').isChecked(), true)
    assert.equal(await page.getByTestId('enhancement-audio').isChecked(), true)
    await page.getByTestId('enhancement-video').uncheck(); await page.getByTestId('enhancements-save').click()
    await until(async () => assert.equal((await request('/api/v1/index/enhancements')).video_transcription, false), '界面设置提交')
    await page.reload(); await openModels(); assert.equal(await page.getByTestId('enhancement-video').isChecked(), false)
    await page.getByTestId('enhancement-video').check(); await page.getByTestId('enhancements-save').click()
    await until(async () => assert.equal((await request('/api/v1/index/enhancements')).video_transcription, true), '界面设置恢复')
    await page.getByTestId('asr-check').click()
    await until(async () => assert.match(await page.getByTestId('asr-status').innerText(), /可用/), 'Chrome 真实语音模型检查', 120000)
    const modelName = page.getByLabel('模型名称', { exact: true })
    const savedName = await modelName.inputValue()
    const draftName = savedName + '-unsaved-draft'
    await modelName.fill(draftName)
    await Promise.all([page.waitForResponse(response => response.url().endsWith('/api/v1/models/asr/check') && response.status() === 200), page.getByTestId('asr-check').click()])
    await until(async () => assert.equal(await page.getByTestId('asr-check').isEnabled(), true), '语音模型检查完成')
    assert.equal(await modelName.inputValue(), draftName, '模型检查保留未保存草稿')
    await page.getByTestId('enhancements-save').click()
    await until(async () => assert.equal(await page.getByTestId('enhancements-save').isEnabled(), true), '解析设置保存完成')
    assert.equal(await modelName.inputValue(), draftName, '保存解析设置保留模型草稿')
    await modelName.fill(savedName)
    await shot('models-and-parsing.png')
    await uiSearch('ORCHID'); await page.getByTestId('search-result').filter({ hasText: 'phase06backfill.pdf' }).click()
    await page.getByTestId('reader-processing').waitFor(); assert.match(await page.getByTestId('reader-body').innerText(), /ORCHID/)
    await shot('mixed-pdf-reader.png')
    await page.getByRole('button', { name: '关闭阅读', exact: true }).click()
    return { settings_saved_by_browser: true }
  })
  await check('真实 Embedding 非字面召回、范围过滤、失联降级', async () => {
    await writeFile(join(fixture, 'phase06people.md'), '# 人员安排\n对持续未达到岗位要求的同事，先约定具体交付及复核期限，再评估辅导或调岗。')
    const peopleId = await idFor('phase06people')
    await until(async () => assert.match((await read(peopleId)).body, /复核期限/), '语义固定样本正文')
    const query = '如何应对员工表现不达标'
    const keyword = await search(query)
    assert.equal(keyword.search_mode, 'keyword_only'); assert.ok(!keyword.hits.some(hit => hit.id === peopleId))
    await request('/api/v1/models/embedding', { enabled: true, endpoint: process.env.LINKLY_EMBEDDING_ENDPOINT ?? 'http://127.0.0.1:11439', model: process.env.LINKLY_EMBEDDING_MODEL ?? 'linkly-qwen3-embedding:q8' }, 'PUT')
    const checked = await request('/api/v1/models/embedding/check', {})
    assert.equal(checked.embedding.status, 'ready', JSON.stringify(checked.embedding))
    const coverage = await until(async () => { const value = await request('/api/v1/models'); assert.equal(value.embedding.status, 'ready'); assert.ok(value.embedding.indexed > 0); assert.equal(value.embedding.indexed, value.embedding.eligible); return value.embedding }, '真实语义索引完成', 180000)
    const hybrid = await search(query)
    assert.equal(hybrid.search_mode, 'hybrid'); assert.ok(hybrid.hits.some(hit => hit.id === peopleId && hit.kind === 'semantic'), JSON.stringify(hybrid))
    const agent = await agentSearch(query)
    assert.equal(agent.search_mode, 'hybrid'); assert.ok(agent.hits.some(hit => hit.doc_id === peopleId && hit.matched_in.includes('semantic')), JSON.stringify(agent))
    const filtered = await request('/api/v1/search', { query, format: 'pdf' })
    assert.ok(!filtered.hits.some(hit => hit.id === peopleId))
    const outside = join(temp, 'outside'); await mkdir(outside); await writeFile(join(outside, 'privatepersonnel.md'), '如何应对员工表现不达标，保密范围专用内容。')
    await request('/api/v1/roots', { path: outside })
    const privateId = await idFor('privatepersonnel')
    await until(async () => assert.match((await read(privateId)).body, /保密范围/), '隐藏范围样本正文')
    assert.ok(!(await agentSearch(query)).hits.some(hit => hit.doc_id === privateId), 'Agent 不得越过配置库范围')
    await openModels(); await page.getByTestId('embedding-check').click()
    await until(async () => assert.match(await page.getByTestId('embedding-status').innerText(), /可用/), 'Chrome 真实模型可用状态', 60000)
    await shot('embedding-ready.png')
    await uiSearch(query); await page.getByTestId('search-metadata').waitFor()
    await page.getByTestId('search-result').filter({ hasText: 'phase06people.md' }).waitFor()
    assert.match(await page.getByTestId('search-result').filter({ hasText: 'phase06people.md' }).innerText(), /语义/)
    assert.match(await page.getByTestId('search-metadata').innerText(), /语义|混合/)
    await shot('semantic-search.png')
    await request('/api/v1/models/embedding', { enabled: true, endpoint: 'http://127.0.0.1:1' }, 'PUT')
    const unavailable = await request('/api/v1/models/embedding/check', {})
    assert.equal(unavailable.embedding.status, 'engine_unavailable')
    const fallback = await search('replacementcobalt94731')
    assert.equal(fallback.search_mode, 'keyword_fallback'); assert.ok(fallback.hits.some(hit => hit.id === mixedId))
    await request('/api/v1/models/embedding', { enabled: false }, 'PUT')
    const disabled = await agentSearch('replacementcobalt94731')
    assert.equal(disabled.search_mode, 'keyword_only'); assert.ok(disabled.hits.some(hit => hit.doc_id === mixedId))
    return { model: checked.embedding, coverage, semantic_ids: hybrid.hits.map(hit => hit.id), agent_scope_excluded: privateId, fallback: { mode: fallback.search_mode, status: fallback.semantic_status } }
  })
  assert.deepEqual(errors, [])
  result.verified = true
  console.log('通过第 06 阶段 PDF、OCR、媒体和 Chrome 实际验收')
} catch (error) {
  result.error = error.stack; if (error.cause) result.cause = error.cause.stack
  if (page) { try { await shot('failure.png') } catch {} }
  throw error
} finally {
  result.finished_at = new Date().toISOString()
  // 成功时删除本次合成样本；失败时保留现场供复核，路径写入 result.json（与 pdf-timeout 一致）。
  result.sample_directory = result.verified ? null : temp
  await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2))
  await browser?.close(); await stop()
  if (result.verified) await rm(temp, { recursive: true, force: true })
  else console.log(`失败现场已保留：${temp}（复核后由执行者删除）`)
}
