import { chooseOption } from './ui-controls.mjs'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { access, copyFile, mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { extname, join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { DatabaseSync } from 'node:sqlite'

const project = fileURLToPath(new URL('../', import.meta.url))
const require = createRequire(resolve(process.env.LINKLY_VERIFY_DEPS ?? fileURLToPath(new URL('../../', import.meta.url)), 'package.json'))
const { chromium } = require('playwright')
const binary = process.env.LINKLY_VERIFY_BINARY ?? join(project, 'server/target/debug/linkly-server')
const port = process.env.LINKLY_STRATEGY_PORT ?? '17865', base = `http://127.0.0.1:${port}`
const endpoint = process.env.LINKLY_EMBEDDING_ENDPOINT ?? 'http://127.0.0.1:11439'
const model = process.env.LINKLY_EMBEDDING_MODEL ?? 'linkly-qwen3-embedding:q8'
const evidence = join(project, '.audit/06-strategy-evidence')
const temp = await realpath(await mkdtemp(join(tmpdir(), 'linkly-strategy-')))
const fixture = join(temp, 'sources'), data = join(temp, 'data'), hostFile = join(temp, 'host.json')
const cases = [], screenshots = [], errors = []
const result = { verified: false, started_at: new Date().toISOString(), port, cases, screenshots, browser_errors: errors, limitations: ['电池与空闲边界转换来自显式 fixture，未进行物理电源切换。', '验证调度决策和可观察工作，不将工作单元间隔解释为吞吐性能。', '在途陈旧结果的提交门控由后端专项测试补证，本脚本不声称制造了确定性推理竞争。'] }
let service, browser, page, token, peopleId, mixedId, audioId, nativeId, textId, subtitleId
let successfulBrowserSearches = 0
const originalHashes = {}
await Promise.all([mkdir(fixture), mkdir(evidence, { recursive: true }), access(binary)])
assert.equal(await fetch(base).then(() => true, () => false), false, '验收端口已被占用')

const hash = bytes => createHash('sha256').update(bytes).digest('hex')
async function persist() { await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2)) }
async function until(fn, label, timeout = 45000, interval = 100) {
  const deadline = Date.now() + timeout; let error
  do { try { return await fn() } catch (cause) { error = cause; await delay(interval) } } while (Date.now() < deadline)
  throw new Error(label, { cause: error })
}
async function shot(name) {
  if (!page) return null
  const file = `${name}.png`; await page.screenshot({ path: join(evidence, file), fullPage: true })
  const item = { file, sha256: hash(await readFile(join(evidence, file))) }; screenshots.push(item); return item
}
async function check(id, name, run) {
  const entry = { id, name, status: 'running', started_at: new Date().toISOString() }; cases.push(entry)
  console.log(`验收 ${id} ${name}`)
  try { entry.evidence = await run(); entry.screenshot = await shot(id); entry.status = 'passed' }
  catch (error) { entry.status = 'failed'; entry.error = error.stack; if (error.cause) entry.cause = error.cause.stack; await shot(`${id}-failure`); throw error }
  finally {
    entry.finished_at = new Date().toISOString()
    const body = JSON.stringify(entry, null, 2); await writeFile(join(evidence, `${id}.json`), body)
    entry.evidence_file = `${id}.json`; entry.evidence_sha256 = hash(body); await persist()
  }
}
async function start(native = false) {
  const env = { ...process.env, LINKLY_PORT: port, LINKLY_DATA_DIR: data, LINKLY_PUBLIC_DIR: join(project, 'web/.output/public'), LINKLY_WATCH_FIXTURE_DIR: join(temp, 'watch') }
  delete env.LINKLY_SYSTEM_STATE_FIXTURE
  if (!native) env.LINKLY_SYSTEM_STATE_FIXTURE = hostFile
  const child = spawn(binary, [], { env, stdio: ['ignore', 'pipe', 'pipe'] })
  service = { child, exited: new Promise(done => child.once('close', done)) }
  child.stderr.on('data', bytes => process.stderr.write(bytes)); child.on('error', error => console.error(error))
  await until(async () => { assert.equal(child.exitCode, null); assert.equal((await fetch(base + '/api/v1/index/status')).status, 200) }, '服务启动')
}
async function stop() {
  if (!service) return
  const active = service; service = undefined; active.child.kill('SIGTERM')
  const timer = setTimeout(() => active.child.kill('SIGKILL'), 3000)
  try { await active.exited } finally { clearTimeout(timer) }
}
async function raw(path, body, method = body === undefined ? 'GET' : 'POST', headers = {}) {
  return fetch(base + path, { method, headers: { Origin: base, 'content-type': 'application/json', ...headers }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })
}
async function request(path, body, method, headers) {
  const response = await raw(path, body, method, headers), value = await response.json()
  assert.ok(response.ok, `${response.status} ${path} ${JSON.stringify(value)}`); return value
}
const strategy = () => request('/api/v1/index/strategy')
async function setStrategy(patch) { return request('/api/v1/index/strategy', { ...(await strategy()).settings, ...patch }, 'PUT') }
async function enhancements(patch) { return request('/api/v1/index/enhancements', { ...await request('/api/v1/index/enhancements'), ...patch }, 'PUT') }
async function host(power, idle_seconds) {
  await writeFile(hostFile, JSON.stringify({ power, idle_seconds }))
  return until(async () => { const v = await strategy(); assert.equal(v.runtime.source, 'fixture'); assert.equal(v.runtime.power, power); assert.equal(v.runtime.idle_seconds, idle_seconds); return v }, '合成主机状态生效')
}
const search = query => request('/api/v1/search', { query })
const read = id => request(`/api/v1/documents/${id}/read`)
function dbRows(query, ...args) { const db = new DatabaseSync(join(data, 'linkly.sqlite3'), { readOnly: true }); try { return db.prepare(query).all(...args) } finally { db.close() } }
async function idFor(query) { return until(async () => { const hit = (await search(query)).hits.find(hit => hit.kind === 'filename' && hit.title.toLowerCase().includes(query.toLowerCase())); assert.ok(hit, query); return hit.id }, `文件名可搜 ${query}`) }
async function bodyReady(id, expected) { return until(async () => { const doc = await read(id); assert.match(doc.body, expected); assert.equal(doc.processing.status, 'complete'); return doc }, `正文完成 ${id}`, 180000) }
async function openIndex() {
  await page.getByTestId('shell-footer').getByRole('button', { name: '索引管理', exact: true }).click()
  await page.getByRole('navigation', { name: '索引管理页签' }).getByRole('button', { name: '索引', exact: true }).click()
  await page.getByTestId('strategy-runtime').waitFor()
}
async function uiSearch(query) {
  await page.getByTestId('shell-primary').getByRole('button', { name: '找资料', exact: true }).click()
  await page.getByTestId('search-input').fill(query)
  const [response] = await Promise.all([page.waitForResponse(r => r.url().endsWith('/api/v1/search') && r.request().postDataJSON()?.query === query && r.status() === 200), page.getByTestId('search-submit').click()])
  await response.json(); await until(async () => assert.equal(await page.getByTestId('search-submit').isEnabled(), true), '当前搜索完成')
  await page.getByText(`“${query}” 的结果`, { exact: true }).waitFor(); await page.getByTestId('search-result').first().waitFor()
}
function nativePdf(text) {
  const stream = `BT /F1 14 Tf 12 76 Td (${text}) Tj ET`
  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 500 120] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>', `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`]
  let pdf = '%PDF-1.4\n'; const offsets = []
  for (const object of objects) { offsets.push(pdf.length); pdf += `${offsets.length} 0 obj\n${object}\nendobj\n` }
  const xref = pdf.length; pdf += 'xref\n0 6\n0000000000 65535 f \n' + offsets.map(offset => String(offset).padStart(10, '0') + ' 00000 n \n').join('')
  return pdf + `trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
}
async function modelPs() { const r = await fetch(endpoint + '/api/ps'); assert.equal(r.status, 200); return r.json() }
function cli(args, input) {
  return new Promise((done, reject) => {
    const child = spawn(process.execPath, [join(project, 'tools/linkly.mjs'), ...args], { env: { ...process.env, LINKLY_PORT: port, LINKLY_AGENT_TOKEN: token }, stdio: ['pipe', 'pipe', 'pipe'] })
    let stdout = '', stderr = ''; child.stdout.on('data', b => stdout += b); child.stderr.on('data', b => stderr += b)
    const timer = setTimeout(() => { child.kill(); reject(new Error('CLI/MCP 超时')) }, 30000)
    child.on('close', status => { clearTimeout(timer); try { assert.equal(status, 0, stderr); done(stdout) } catch (error) { reject(error) } })
    child.stdin.end(input)
  })
}
try {
  result.environment = { node: process.version, binary, binary_sha256: hash(await readFile(binary)), frontend_sha256: hash(await readFile(join(project, 'web/.output/public/index.html'))) }
  for (const relative of ['.audit/06-fixtures/mixed-scanned-native.pdf', '.audit/06-asr-evidence/synthetic.wav', '.audit/06-asr-evidence/silent-video.mp4']) originalHashes[relative] = hash(await readFile(join(project, relative)))
  result.environment.source_fixture_hashes = originalHashes
  await start(true)
  browser = await chromium.launch({ channel: process.env.LINKLY_VERIFY_CHANNEL || undefined, headless: true })
  page = await browser.newPage({ viewport: { width: 1400, height: 1100 } }); page.on('pageerror', error => errors.push(error.message)); page.on('response', response => { if (response.status() === 200 && response.request().method() === 'POST' && response.url().endsWith('/api/v1/search')) successfulBrowserSearches += 1 }); await page.goto(base)
  await check('01-native', '实际 macOS 主机状态与默认策略', async () => {
    const actual = await until(async () => { const v = await strategy(); assert.equal(v.runtime.source, 'native'); assert.equal(v.runtime.power, 'ac'); assert.equal(typeof v.runtime.idle_seconds, 'number'); return v }, '原生 AC 与 idle')
    assert.equal(actual.settings.performance, 'auto'); assert.equal(actual.settings.battery_saver, false); assert.equal(actual.settings.model_idle_sleep, true)
    const pmset = spawnSync('/usr/bin/pmset', ['-g', 'batt'], { encoding: 'utf8' }); assert.equal(pmset.status, 0)
    const ioreg = spawnSync('/usr/sbin/ioreg', ['-r', '-c', 'IOHIDSystem', '-d1'], { encoding: 'utf8' }); assert.equal(ioreg.status, 0)
    await openIndex(); return { actual, pmset: pmset.stdout, hid_idle: ioreg.stdout.match(/"HIDIdleTime" = \d+/)?.[0], physical_battery_switch: false }
  })
  await stop(); await writeFile(hostFile, JSON.stringify({ power: 'ac', idle_seconds: 0 })); await start(); await page.reload(); await openIndex()
  await request('/api/v1/models/embedding', { enabled: false }, 'PUT')
  const source = await request('/api/v1/roots', { path: fixture })
  const library = await request('/api/v1/libraries', { name: '策略验收副本', slug: 'strategy-fixture', root_ids: [source.id] })
  await request('/api/v1/agent/settings', { enabled: true, library_ids: [library.id], notes_write_enabled: false }, 'PUT'); token = (await request('/api/v1/agent/token', {})).token
  await check('02-policy-matrix', '自动 120 秒边界、显式模式和未知状态', async () => {
    const observations = []
    for (const row of [
      { mode: 'auto', power: 'ac', idle: 0, effective: 'balanced' }, { mode: 'auto', power: 'ac', idle: 120, effective: 'balanced' },
      { mode: 'auto', power: 'ac', idle: 121, effective: 'high' }, { mode: 'auto', power: 'unknown', idle: null, effective: 'balanced' },
      { mode: 'balanced', power: 'ac', idle: 999, effective: 'balanced' }, { mode: 'high', power: 'battery', idle: 0, effective: 'high' },
    ]) {
      await host(row.power, row.idle); await setStrategy({ performance: row.mode, battery_saver: false })
      const v = await strategy(); assert.equal(v.runtime.effective_mode, row.effective); assert.equal(v.runtime.enhancements_paused, false)
      assert.equal(v.runtime.extraction_delay_ms, row.effective === 'high' ? 50 : 250); assert.equal(v.runtime.semantic_delay_ms, row.effective === 'high' ? 50 : 500); observations.push({ input: row, observed: v })
    }
    await host('ac', 0); await setStrategy({ performance: 'auto' }); return { observations, assertion_scope: '实际API决策与配置间隔，无吞吐量推断' }
  })
  await check('03-api-ownership', 'CAS、未知字段、Owner Origin 与 Bearer 权限', async () => {
    const before = await strategy(), body = { ...before.settings, battery_saver: true }
    const noStore = await raw('/api/v1/index/strategy'); assert.match(noStore.headers.get('cache-control'), /no-store/)
    const first = await request('/api/v1/index/strategy', body, 'PUT'); assert.equal(first.settings.revision, before.settings.revision + 1)
    const stale = await raw('/api/v1/index/strategy', body, 'PUT'); assert.equal(stale.status, 409)
    const unknown = await raw('/api/v1/index/strategy', { ...first.settings, ignored_typo: true }, 'PUT'); assert.ok([400, 422].includes(unknown.status))
    const foreign = await raw('/api/v1/index/strategy', first.settings, 'PUT', { Origin: 'https://foreign.example' }); assert.equal(foreign.status, 403)
    const bearer = await raw('/api/v1/index/strategy', first.settings, 'PUT', { authorization: `Bearer ${token}` }); assert.equal(bearer.status, 403)
    const absentOrigin = await fetch(base + '/api/v1/index/strategy', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(first.settings) }); assert.equal(absentOrigin.status, 403)
    assert.deepEqual((await strategy()).settings, first.settings)
    return { statuses: { stale: stale.status, unknown: unknown.status, foreign: foreign.status, bearer: bearer.status, absent_origin: absentOrigin.status }, settings: first.settings, cache_control: noStore.headers.get('cache-control') }
  })
  await check('04-retention-unloaded', '模型未加载时开关不唤醒模型', async () => {
    await request('/api/v1/models/embedding', { enabled: false, endpoint, model }, 'PUT')
    const initial = await modelPs()
    const unloaded = await fetch(endpoint + '/api/embed', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model, input: [], keep_alive: 0 }) })
    assert.equal(unloaded.status, 200)
    const before = await until(async () => { const ps = await modelPs(); assert.ok(!ps.models.some(m => m.name === model || m.model === model)); return ps }, '本工程隔离模型已卸载')
    const snapshots = []
    for (const idle of [false, true]) {
      await setStrategy({ model_idle_sleep: idle })
      const value = await until(async () => { const v = await strategy(); assert.equal(v.retention.status, 'not_loaded'); return v }, '已注册但未加载模型不被唤醒')
      const ps = await modelPs(); assert.ok(!ps.models.some(m => m.name === model || m.model === model)); snapshots.push({ strategy: value, ps })
    }
    return { model, initial, before, snapshots, engine_scope: '本工程隔离11439引擎，仅操作指定模型' }
  })
  await check('05-real-semantic-retention', '实际向量索引与模型 5m、常驻、5m 保留同步', async () => {
    await setStrategy({ battery_saver: false, model_idle_sleep: true }); await host('ac', 0)
    await writeFile(join(fixture, 'strategypeople.md'), '# 人员安排\n对持续未达到岗位要求的同事，先约定具体交付及复核期限，再评估辅导或调岗。')
    peopleId = await idFor('strategypeople'); await bodyReady(peopleId, /复核期限/)
    await request('/api/v1/models/embedding', { enabled: true, endpoint, model }, 'PUT')
    const checked = await request('/api/v1/models/embedding/check', {}); assert.equal(checked.embedding.status, 'ready')
    const coverage = await until(async () => { const v = await request('/api/v1/models'); assert.equal(v.embedding.indexed, v.embedding.eligible); assert.ok(v.embedding.indexed > 0); return v.embedding }, '实际向量完成', 180000)
    const observations = []
    for (const idle of [true, false, true]) {
      await setStrategy({ model_idle_sleep: idle })
      const synced = await until(async () => { const s = await strategy(); assert.equal(s.retention.desired, idle ? '5m' : '-1'); assert.equal(s.retention.status, 'applied'); return s }, '保留同步', 60000)
      const ps = await modelPs(), loaded = ps.models.find(m => m.name === model || m.model === model); assert.ok(loaded, JSON.stringify(ps))
      const remaining = Date.parse(loaded.expires_at) - Date.now(); if (idle) assert.ok(remaining > 0 && remaining < 360000, JSON.stringify(loaded)); else assert.ok(remaining > 86400000, JSON.stringify(loaded))
      observations.push({ requested_idle_sleep: idle, strategy: synced, loaded, remaining_ms_at_observation: remaining })
    }
    const query = '如何应对员工表现不达标', hit = await search(query); assert.equal(hit.search_mode, 'hybrid'); assert.ok(hit.hits.some(h => h.id === peopleId && h.kind === 'semantic'))
    return { checked, coverage, observations, query, hits: hit.hits }
  })
  await check('06-battery-basic', '合成电池暂停 OCR、ASR、后台语义且基础链路不停', async () => {
    await setStrategy({ battery_saver: true }); const power = await host('battery', 121); assert.equal(power.runtime.enhancements_paused, true); assert.equal(power.runtime.pause_reason, 'battery')
    await request('/api/v1/index/enhancements', { ...await request('/api/v1/index/enhancements'), ocr_enabled: true, audio_transcription: true, video_transcription: true }, 'PUT')
    await copyFile(join(project, '.audit/06-fixtures/mixed-scanned-native.pdf'), join(fixture, 'aaa_strategy_scanned.pdf'))
    await copyFile(join(project, '.audit/06-asr-evidence/synthetic.wav'), join(fixture, 'aab_strategy_audio.wav'))
    await writeFile(join(fixture, 'zzz_strategy_text.txt'), 'batterytextdurian57391\n')
    const nativeToken = 'batterynativepapaya46287 '.repeat(15); await writeFile(join(fixture, 'zzz_strategy_native.pdf'), nativePdf(nativeToken))
    await copyFile(join(project, '.audit/06-asr-evidence/silent-video.mp4'), join(fixture, 'zzz_strategy_subtitle.mp4'))
    await writeFile(join(fixture, 'zzz_strategy_subtitle.srt'), '1\n00:00:00,000 --> 00:00:01,000\nbatterysubtitlequince46218\n')
    mixedId = await idFor('aaa_strategy_scanned'); audioId = await idFor('aab_strategy_audio'); textId = await idFor('zzz_strategy_text'); nativeId = await idFor('zzz_strategy_native'); subtitleId = await idFor('zzz_strategy_subtitle')
    const text = await bodyReady(textId, /batterytextdurian57391/), native = await bodyReady(nativeId, /batterynativepapaya46287/), subtitle = await bodyReady(subtitleId, /batterysubtitlequince46218/)
    const paused = await until(() => { const rows = dbRows('SELECT document_id,status,error_code,cached_pages FROM extraction_meta WHERE document_id IN (?,?) ORDER BY document_id', mixedId, audioId); assert.equal(rows.length, 2); assert.ok(rows.every(r => r.error_code === 'BATTERY_PAUSED')); return rows }, '增强暂停明确记录')
    const partial = await read(mixedId); assert.match(partial.body, /PEACH/); assert.ok(!partial.body.includes('ORCHID'))
    assert.ok((await search('batterytextdurian57391')).hits.some(h => h.id === textId)); assert.ok((await search('batterynativepapaya46287')).hits.some(h => h.id === nativeId)); assert.ok((await search('batterysubtitlequince46218')).hits.some(h => h.id === subtitleId))
    assert.equal(dbRows('SELECT count(*) AS n FROM semantic_chunks WHERE document_id=?', textId)[0].n, 0)
    const query = '如何应对员工表现不达标', existing = await search(query); assert.equal(existing.search_mode, 'hybrid'); assert.ok(existing.hits.some(h => h.id === peopleId && h.kind === 'semantic'))
    await uiSearch('batterytextdurian57391'); await openIndex()
    await until(async () => assert.equal(await page.getByTestId('enhancement-ocr-status').innerText(), '已暂停'), 'OCR 能力行显示策略暂停')
    assert.equal(await page.getByTestId('enhancement-audio-status').innerText(), '已暂停')
    return { power, ids: { mixedId, audioId, textId, nativeId, subtitleId }, paused, partial_processing: partial.processing, basic_processing: { text: text.processing, native: native.processing, subtitle: subtitle.processing }, semantic_existing_hits: existing.hits, semantic_new_document_rows: 0 }
  })
  await check('07-unknown-recovery', '未知电源保守暂停且 AC 恢复自动补齐', async () => {
    const unknown = await host('unknown', null); assert.equal(unknown.runtime.pause_reason, 'power_unknown'); assert.equal(unknown.runtime.enhancements_paused, true)
    await writeFile(join(fixture, 'zzz_strategy_unknown.txt'), 'unknowntextmulberry89261'); const unknownId = await idFor('zzz_strategy_unknown'); await bodyReady(unknownId, /unknowntextmulberry89261/)
    const resumed = await host('ac', 0); assert.equal(resumed.runtime.enhancements_paused, false)
    const mixed = await bodyReady(mixedId, /ORCHID/), audio = await bodyReady(audioId, /[\p{L}]/u)
    assert.equal(mixed.processing.ocr_count, 1)
    const vectors = await until(async () => { const v = await request('/api/v1/models'); assert.ok(v.embedding.indexed > 1); assert.equal(v.embedding.indexed, v.embedding.eligible); return v.embedding }, '恢复语义补齐', 240000)
    assert.ok(dbRows('SELECT count(*) AS n FROM semantic_chunks WHERE document_id=?', textId)[0].n > 0)
    return { unknown, resumed, unknown_basic_id: unknownId, mixed: mixed.processing, audio: { processing: audio.processing, body: audio.body }, vectors }
  })
  await check('07b-ocr-vector-revision', '已建向量的部分 PDF 回填后使旧向量失效并重建', async () => {
    await enhancements({ ocr_enabled: false })
    await copyFile(join(project, '.audit/06-fixtures/mixed-scanned-native.pdf'), join(fixture, 'strategy-vector-backfill.pdf'))
    const id = await idFor('strategy-vector-backfill')
    const partial = await until(async () => { const doc = await read(id); assert.equal(doc.processing.status, 'partial'); assert.equal(doc.processing.error_code, 'OCR_DISABLED'); return doc }, '先形成可索引部分正文')
    const before = await until(() => { const rows = dbRows('SELECT d.revision,s.revision AS indexed_revision,s.body_hash FROM documents d JOIN semantic_documents s ON s.document_id=d.id WHERE d.id=?', id); assert.equal(rows.length, 1); assert.equal(rows[0].revision, rows[0].indexed_revision); return rows[0] }, '部分正文真实向量已建立', 120000)
    assert.equal(before.body_hash, hash(Buffer.from(partial.body)))
    await enhancements({ ocr_enabled: true })
    const complete = await bodyReady(id, /ORCHID/)
    const currentHash = hash(Buffer.from(complete.body))
    assert.notEqual(currentHash, before.body_hash)
    const after = await until(() => { const rows = dbRows('SELECT d.revision,s.revision AS indexed_revision,s.body_hash FROM documents d JOIN semantic_documents s ON s.document_id=d.id WHERE d.id=?', id); assert.equal(rows.length, 1); assert.ok(rows[0].revision > before.revision); assert.equal(rows[0].revision, rows[0].indexed_revision); assert.equal(rows[0].body_hash, currentHash); return rows[0] }, '新正文版本真实向量重建', 120000)
    return { id, before, after, partial_processing: partial.processing, complete_processing: complete.processing }
  })
  await check('08-ui-metrics-drafts', 'Chrome 四页签、真实统计、策略草稿与显式保存', async () => {
    await openIndex()
    const nav = page.getByRole('navigation', { name: '索引管理页签' }), tabs = await nav.getByRole('button').allTextContents(); assert.equal(tabs.length, 4)
    for (const id of ['index-metrics', 'index-format-bar', 'index-parse-ring', 'index-coverage']) assert.ok(await page.getByTestId(id).isVisible(), id)
    const metrics = await request('/api/v1/index/metrics'), grouped = new Map()
    assert.ok(metrics.updated_at && Number.isFinite(Date.parse(metrics.updated_at)))
    assert.match(await page.getByTestId('index-last-update').innerText(), /^最后更新/)
    await until(async () => assert.equal(await page.getByTestId('enhancement-ocr-status').innerText(), '已开启'), '恢复后能力状态同步')
    for (const row of dbRows('SELECT path FROM documents')) { const extension = extname(row.path).slice(1).toUpperCase() || '其他'; grouped.set(extension, (grouped.get(extension) ?? 0) + 1) }
    const rows = [...grouped].map(([extension, count]) => ({ extension, count }))
    const counts = rows.reduce((sum, r) => sum + r.count, 0); assert.equal(metrics.discovered, counts)
    for (const row of rows) assert.equal(metrics.formats.find(f => f.extension === row.extension)?.count, row.count)
    assert.equal(metrics.processed + metrics.pending + metrics.failed, metrics.discovered)
    for (const value of Object.values(metrics.coverage)) assert.ok(value >= 0 && value <= metrics.discovered)
    const outlineBefore = metrics.coverage.outline
    await writeFile(join(fixture, 'strategy-outline.md'), '# Outline title\noutlinefreshcitrus73429')
    const outlineId = await idFor('strategy-outline')
    await bodyReady(outlineId, /outlinefreshcitrus73429/)
    await until(async () => assert.equal((await request('/api/v1/index/metrics')).coverage.outline, outlineBefore + 1), '新大纲计数')
    await writeFile(join(fixture, 'strategy-outline.md'), 'plainoutlineupdatedguava57312')
    await bodyReady(outlineId, /plainoutlineupdatedguava57312/)
    await until(async () => assert.equal((await request('/api/v1/index/metrics')).coverage.outline, outlineBefore), '大纲修改使缓存失效')
    const saved = (await strategy()).settings, performance = page.getByTestId('strategy-performance'), battery = page.getByTestId('strategy-battery-saver'), sleep = page.getByTestId('strategy-model-idle-sleep')
    await chooseOption(page, performance, '高性能'); await battery.setChecked(!saved.battery_saver); await sleep.setChecked(!saved.model_idle_sleep)
    await page.waitForResponse(r => r.url().endsWith('/api/v1/index/strategy') && r.request().method() === 'GET' && r.status() === 200); assert.equal((await performance.innerText()).trim(), '高性能'); assert.equal(await battery.isChecked(), !saved.battery_saver); assert.equal(await sleep.isChecked(), !saved.model_idle_sleep); assert.deepEqual((await strategy()).settings, saved)
    await page.getByTestId('strategy-save').click(); await until(async () => { const v = await strategy(); assert.equal(v.settings.performance, 'high'); assert.equal(v.settings.battery_saver, !saved.battery_saver); assert.equal(v.settings.model_idle_sleep, !saved.model_idle_sleep); return v }, '界面策略已保存')
    const after = await strategy(); await page.reload(); await openIndex(); assert.equal((await performance.innerText()).trim(), '高性能'); assert.equal(await battery.isChecked(), !saved.battery_saver)
    return { tabs, metrics, direct_sql_format_counts: rows, draft_preserved_over_polling: true, saved: after }
  })
  await check('09-restart-cli-mcp', '策略跨进程重启保存且 CLI、MCP 语义继续', async () => {
    const saved = (await strategy()).settings; await stop(); await start(); assert.deepEqual((await strategy()).settings, saved)
    const checked = await request('/api/v1/models/embedding/check', {}); assert.equal(checked.embedding.status, 'ready')
    const query = '如何应对员工表现不达标', output = JSON.parse(await cli(['search', query, '--json'])); assert.equal(output.search_mode, 'hybrid'); assert.ok(output.hits.some(hit => hit.doc_id === peopleId && hit.matched_in.includes('semantic')))
    const messages = [{ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'strategy-acceptance', version: '1' } } }, { jsonrpc: '2.0', method: 'notifications/initialized' }, { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'search', arguments: { query } } }]
    const mcp = (await cli(['mcp'], messages.map(m => JSON.stringify(m)).join('\n') + '\n')).trim().split('\n').map(line => JSON.parse(line)), answer = mcp.find(m => m.id === 2)
    assert.ok(answer?.result && !answer.result.isError, JSON.stringify(mcp)); assert.equal(answer.result.structuredContent.search_mode, 'hybrid'); assert.ok(answer.result.structuredContent.hits.some(hit => hit.doc_id === peopleId && hit.matched_in.includes('semantic')))
    await page.reload(); await uiSearch('batterytextdurian57391')
    return { saved, after_restart: await strategy(), cli: output, mcp: answer }
  })
  await check('10-source-integrity', '原始 PDF、媒体与临时副本内容校验', async () => {
    const after = {}; for (const relative of Object.keys(originalHashes)) after[relative] = hash(await readFile(join(project, relative)))
    assert.deepEqual(after, originalHashes)
    const copies = {}; for (const name of ['aaa_strategy_scanned.pdf', 'aab_strategy_audio.wav', 'zzz_strategy_subtitle.mp4']) copies[name] = hash(await readFile(join(fixture, name)))
    assert.equal(copies['aaa_strategy_scanned.pdf'], after['.audit/06-fixtures/mixed-scanned-native.pdf']); assert.equal(copies['aab_strategy_audio.wav'], after['.audit/06-asr-evidence/synthetic.wav']); assert.equal(copies['zzz_strategy_subtitle.mp4'], after['.audit/06-asr-evidence/silent-video.mp4'])
    return { originals_before: originalHashes, originals_after: after, copies }
  })
  await check('11-idle-expiry', '实际五分钟空闲后卸载，下一次语义查询可重新加载', async () => {
    await until(async () => { const value = await request('/api/v1/models'); assert.equal(value.embedding.indexed, value.embedding.eligible) }, '空闲前后台索引全部完成', 180000)
    await setStrategy({ model_idle_sleep: true })
    await request('/api/v1/models/embedding/check', {})
    const initial = await modelPs(), active = initial.models.find(value => value.name === model || value.model === model)
    assert.ok(active, JSON.stringify(initial))
    const started = Date.now(), expectedExpiry = Date.parse(active.expires_at), refreshStart = successfulBrowserSearches
    const visibleQuery = await page.getByTestId('search-input').inputValue()
    assert.ok(expectedExpiry - started > 240000 && expectedExpiry - started < 360000)
    let progressMinute = -1
    const expired = await until(async () => {
      const ps = await modelPs()
      const minute = Math.floor((Date.now() - started) / 60000)
      if (minute !== progressMinute) { progressMinute = minute; console.log(`空闲休眠观察 ${minute} 分钟`); }
      assert.ok(!ps.models.some(value => value.name === model || value.model === model))
      return ps
    }, '实际空闲保留时间到期后模型退出运行列表', 390000, 2000)
    assert.equal(await page.getByTestId('search-input').inputValue(), visibleQuery)
    const automaticRefreshes = successfulBrowserSearches - refreshStart
    assert.ok(automaticRefreshes >= 80, `搜索页须持续真实刷新，当前 ${automaticRefreshes} 次`)
    const cached = await search('如何应对员工表现不达标')
    assert.equal(cached.search_mode, 'hybrid'); assert.ok(cached.hits.some(hit => hit.id === peopleId && hit.kind === 'semantic'))
    const stillAsleep = await modelPs(); assert.ok(!stillAsleep.models.some(value => value.name === model || value.model === model))
    const newQuery = '工作表现一直达不到标准，应该怎么处理'
    await uiSearch(newQuery)
    await page.getByTestId('search-result').filter({ hasText: 'strategypeople.md' }).waitFor()
    assert.match(await page.getByTestId('search-result').filter({ hasText: 'strategypeople.md' }).innerText(), /语义/)
    const reloaded = await modelPs(); assert.ok(reloaded.models.some(value => value.name === model || value.model === model))
    return { initial, expected_expiry: active.expires_at, observation_duration_ms: Date.now() - started, automatic_refreshes: automaticRefreshes, visible_query_during_idle: visibleQuery, expired, cached_query_without_reload: true, still_asleep: stillAsleep, reloaded, new_query: newQuery, wake_query_matched: peopleId, evidence_scope: '运行列表消失与重载，不将它等同于操作系统已回收所有共享页内存' }
  })
  assert.deepEqual(errors, []); result.verified = true; console.log('通过策略、模型保留、基础索引和 Chrome 专项验收')
} catch (error) {
  result.error = error.stack; if (error.cause) result.cause = error.cause.stack
  result.failure_temp = temp
  try {
    result.failure_documents = dbRows('SELECT id,path,title,source_hash,revision,state FROM documents')
    result.failure_extraction = dbRows('SELECT * FROM extraction_meta')
    result.failure_pages = dbRows('SELECT * FROM extraction_pages')
  } catch (diagnosticError) { result.diagnostic_error = String(diagnosticError) }
  throw error
} finally {
  result.finished_at = new Date().toISOString(); await persist(); await browser?.close(); await stop(); if (result.verified) await rm(temp, { recursive: true, force: true })
}
