import assert from 'node:assert/strict'
import { createHash, randomUUID } from 'node:crypto'
import { spawn } from 'node:child_process'
import { createRequire } from 'node:module'
import { mkdtemp, mkdir, readFile, realpath, writeFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { DatabaseSync } from 'node:sqlite'

const project = fileURLToPath(new URL('../', import.meta.url))
const require = createRequire(resolve(process.env.LINKLY_VERIFY_DEPS ?? fileURLToPath(new URL('../../', import.meta.url)), 'package.json'))
const { chromium } = require('playwright')
const binary = join(project, 'server/target/debug/linkly-server')
const port = process.env.LINKLY_HOME_PORT ?? '17866', base = `http://127.0.0.1:${port}`
const evidence = join(project, '.audit/01-completion/evidence')
const temp = await realpath(await mkdtemp(join(tmpdir(), 'linkly-home-')))
let data = join(temp, 'empty-data'), service, browser, page
const errors = [], cases = [], screenshots = [], network = []
const result = { verified: false, started_at: new Date().toISOString(), cases, screenshots, browser_errors: errors, limitations: ['原版首页没有归档的原始截图，依据截图观察文档核对布局要素，未进行像素差异测量。', '剪藏模块仍未启用，问答引导已随07接入，本项不代替07和08专项。'] }
const hash = bytes => createHash('sha256').update(bytes).digest('hex')
await mkdir(evidence, { recursive: true })
assert.equal(await fetch(base).then(() => true, () => false), false, '验收端口应空闲')
async function until(fn, label, timeout = 25000) {
  let cause; const end = Date.now() + timeout
  do { try { return await fn() } catch (error) { cause = error; await delay(150) } } while (Date.now() < end)
  throw new Error(label, { cause })
}
async function start() {
  const env = { ...process.env, LINKLY_PORT: port, LINKLY_DATA_DIR: data, LINKLY_PUBLIC_DIR: join(project, 'web/.output/public'), LINKLY_WATCH_FIXTURE_DIR: join(temp, 'watch') }
  delete env.LINKLY_SYSTEM_STATE_FIXTURE
  const child = spawn(binary, [], { env, stdio: ['ignore', 'pipe', 'pipe'] })
  service = { child, done: new Promise(done => child.once('close', done)) }
  child.stderr.on('data', b => process.stderr.write(b))
  await until(async () => { assert.equal(child.exitCode, null); assert.equal((await fetch(base + '/api/v1/index/status')).status, 200) }, '首页测试服务启动')
}
async function stop() {
  if (!service) return
  const active = service; service = undefined; active.child.kill('SIGTERM')
  const timer = setTimeout(() => active.child.kill('SIGKILL'), 3000)
  try { await active.done } finally { clearTimeout(timer) }
}
async function raw(path, body, method = body === undefined ? 'GET' : 'POST', headers = {}) {
  return fetch(base + path, { method, headers: { Origin: base, 'content-type': 'application/json', ...headers }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })
}
async function api(path, body, method, headers) {
  const response = await raw(path, body, method, headers), text = await response.text()
  assert.ok(response.ok, `${path} ${response.status} ${text}`); return text ? JSON.parse(text) : null
}
function dbQuery(sql, ...params) {
  const db = new DatabaseSync(join(data, 'linkly.sqlite3'))
  try { return db.prepare(sql).all(...params) } finally { db.close() }
}
function dbExec(sql) { const db = new DatabaseSync(join(data, 'linkly.sqlite3')); try { db.exec(sql) } finally { db.close() } }
async function check(id, name, run) {
  const entry = { id, name, status: 'running', started_at: new Date().toISOString() }; cases.push(entry)
  console.log(`验收 ${id} ${name}`)
  try { entry.evidence = await run(); entry.status = 'passed' }
  catch (error) { entry.status = 'failed'; entry.error = error.stack; entry.cause = error.cause?.stack; throw error }
  finally {
    if (page) { for (const section of ['home-guide', 'home-assets', 'home-usage']) { if (await page.getByTestId(section).count()) await until(async () => assert.equal(await page.getByTestId(section).getAttribute('aria-busy'), 'false'), '截图前等待当前区块加载', 10000) } const file = id + '.png'; await page.screenshot({ path: join(evidence, file), fullPage: true }); const shot = { file, sha256: hash(await readFile(join(evidence, file))) }; screenshots.push(shot); entry.screenshot = shot }
    entry.finished_at = new Date().toISOString(); await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2))
  }
}
async function home() {
  const toggle = page.getByRole('button', { name: '展开侧栏', exact: true })
  if (await toggle.count()) await toggle.click()
  await page.getByRole('navigation', { name: '主导航' }).getByRole('button', { name: '首页', exact: true }).click()
  await page.getByTestId('home-assets').waitFor()
}
async function newPage() {
  page = await browser.newPage({ viewport: { width: 1400, height: 1100 } })
  page.on('pageerror', e => errors.push(e.message))
  page.on('request', r => { if (r.url().includes('/api/')) network.push({ at: Date.now(), path: new URL(r.url()).pathname, method: r.method() }) })
  await page.goto(base)
}
try {
  await start(); browser = await chromium.launch({ channel: process.env.LINKLY_VERIFY_CHANNEL || undefined, headless: true }); await newPage()
  await check('01-empty-shell', '空库真实零值、五项引导与全局布局', async () => {
    const [assets, usage, guide] = await Promise.all([api('/api/v1/home/assets'), api('/api/v1/home/usage'), api('/api/v1/home/guide')])
    assert.equal(assets.roots, 0); assert.equal(assets.notes, 0); assert.equal(assets.documents.total, 0)
    assert.equal(assets.clips.state, 'unavailable'); assert.equal(usage.calls, 0)
    assert.deepEqual(guide.steps.map(s => s.id), ['sources', 'agent', 'clips', 'search', 'chat'])
    assert.equal(guide.steps.filter(s => s.status === 'complete').length, 0)
    assert.equal(guide.steps.filter(s => s.status === 'unsupported').length, 1)
    const nav = page.getByRole('navigation', { name: '主导航' })
    assert.deepEqual((await nav.getByRole('button').allTextContents()).map(s => s.trim()), ['问答', '找资料', '首页', '笔记', '剪藏', '作品', '资料库'])
    assert.deepEqual(await page.getByTestId('shell-footer').getByRole('button').evaluateAll(items => items.map(x => x.getAttribute('aria-label'))), ['人员菜单', '索引管理', 'Agent 使用', '隐私数据防护', '模型配额'])
    const boxes = await Promise.all(['home-guide', 'home-assets', 'home-usage'].map(id => page.getByTestId(id).boundingBox()))
    assert.ok(boxes[0].y < boxes[1].y && boxes[1].y < boxes[2].y)
    await until(async () => assert.doesNotMatch(await page.getByTestId('home-usage').innerText(), /待接入|正在读取/), '首页使用统计加载完成')
    return { assets, usage, guide }
  })
  await stop(); await page.close()
  data = join(temp, 'legacy-data'); const source = join(temp, 'sources'), nested = join(source, 'nested')
  await mkdir(data); await mkdir(nested, { recursive: true })
  const legacyBody = 'legacyhomecobalt17379\n'
  await writeFile(join(source, 'legacy.txt'), legacyBody)
  const old = new DatabaseSync(join(data, 'linkly.sqlite3'))
  old.exec('CREATE TABLE roots(id INTEGER PRIMARY KEY,path TEXT NOT NULL UNIQUE,status TEXT NOT NULL DEFAULT \'ready\'); CREATE TABLE documents(id INTEGER PRIMARY KEY,path TEXT NOT NULL UNIQUE,title TEXT NOT NULL,source_hash TEXT NOT NULL,body TEXT,revision INTEGER NOT NULL DEFAULT 1,state TEXT NOT NULL DEFAULT \'pending\'); CREATE TABLE root_documents(root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,PRIMARY KEY(root_id,document_id));')
  old.prepare('INSERT INTO roots(id,path) VALUES(1,?)').run(source)
  old.prepare('INSERT INTO documents(id,path,title,source_hash,body,state) VALUES(1,?,?,?,? ,\'ready\')').run(join(source, 'legacy.txt'), 'legacy.txt', hash(legacyBody), legacyBody)
  old.exec('INSERT INTO root_documents VALUES(1,1)'); old.close()
  await start(); await newPage()
  await check('02-legacy-migration', '升级旧库不伪造发现日期，重复迁移与重启保持', async () => {
    const before = await api('/api/v1/home/assets')
    assert.equal(before.documents.total, 1); assert.equal(before.documents.unknownDiscoveryDates, 1)
    assert.equal(before.documents.thisWeek, 0); assert.equal(before.documents.daily.length, 0)
    assert.equal(dbQuery('SELECT first_seen FROM home_discoveries')[0].first_seen, null)
    await stop(); await start(); const after = await api('/api/v1/home/assets')
    assert.deepEqual(after.documents, before.documents)
    await page.reload()
    return { before, after }
  })
  let root2, note, library, token, target
  await check('03-assets-discovery', '真实笔记、库、格式及重叠目录发现去重', async () => {
    await writeFile(join(source, 'new.md'), '# Home fixture\nhomejuniper61402\n')
    await writeFile(join(nested, 'table.csv'), 'name,value\nfern,42\n')
    await until(async () => assert.equal((await api('/api/v1/home/assets')).documents.total, 3), '新资料扫描')
    root2 = await api('/api/v1/roots', { path: nested })
    note = await api('/api/v1/notes', { body: '# 首页验收笔记\n#homefixture\n真实笔记计数。' })
    library = await api('/api/v1/libraries', { name: '首页验收库', slug: 'home-fixture', root_ids: [1, root2.id] })
    const assets = await until(async () => { const value = await api('/api/v1/home/assets'); assert.equal(value.documents.total, 4); assert.equal(value.notes, 1); assert.equal(value.index.pending, 0); return value }, '有效笔记及索引计数')
    assert.equal(assets.roots, 2); assert.equal(assets.libraries, 1)
    assert.equal(assets.documents.thisWeek, 3); assert.equal(assets.documents.daily.reduce((a, x) => a + x.count, 0), 3)
    assert.equal(assets.documents.formats.reduce((a, x) => a + x.count, 0), assets.documents.total)
    assert.equal(assets.documents.unknownDiscoveryDates, 1)
    const indexTime = assets.index.updatedAt
    for (let n = 0; n < 3; n++) await api('/api/v1/home/assets')
    assert.equal((await api('/api/v1/home/assets')).index.updatedAt, indexTime)
    await home(); await page.reload()
    return { assets, library: { id: library.id, name: library.name }, notes: note.id }
  })
  await check('04-discovery-lifecycle', '修改、重建及同路径重加不增加首次发现', async () => {
    const before = await api('/api/v1/home/assets')
    await writeFile(join(source, 'new.md'), '# Home fixture\nhomewillow81297\n')
    await until(async () => { const value = await api('/api/v1/search', { query: 'homewillow81297' }); assert.ok(value.hits.some(h => h.kind === 'body')); target = value.hits[0].id }, '修改正文完成')
    assert.equal((await api('/api/v1/home/assets')).documents.thisWeek, before.documents.thisWeek)
    await until(async () => assert.equal((await raw('/api/v1/index/maintenance', { action: 'rebuild' })).status, 202), '排入真实索引重建')
    const maintenance = await until(async () => { const value = await api('/api/v1/index/maintenance'); assert.equal(value.status, 'completed'); return value }, '真实索引重建完成')
    assert.equal(maintenance.action, 'rebuild')
    assert.equal((await api('/api/v1/home/assets')).documents.thisWeek, before.documents.thisWeek)
    await api('/api/v1/roots/1', undefined, 'DELETE')
    await until(async () => assert.equal((await api('/api/v1/home/assets')).documents.total, 2), '父目录移除，保留重叠来源和笔记')
    const restored = await api('/api/v1/roots', { path: source })
    await until(async () => assert.equal((await api('/api/v1/home/assets')).documents.total, 4), '同路径重新纳入')
    const after = await api('/api/v1/home/assets')
    assert.equal(after.documents.thisWeek, before.documents.thisWeek)
    assert.equal(after.documents.unknownDiscoveryDates, 1)
    library = await api(`/api/v1/libraries/${library.id}`, { ...library, root_ids: [restored.id, root2.id] }, 'PUT')
    return { before: before.documents, after: after.documents, restored: restored.id }
  })
  const workspaceCount = value => value.searches.reduce((a, x) => a + x.workspace, 0)
  await check('05-user-search-events', '主动搜索一次、自动刷新不记账和请求重试去重', async () => {
    const before = await api('/api/v1/home/usage')
    await page.getByRole('navigation', { name: '主导航' }).getByRole('button', { name: '找资料', exact: true }).click()
    await page.getByTestId('search-input').fill('homewillow81297')
    await page.getByTestId('search-submit').click()
    await page.getByTestId('search-result').filter({ hasText: 'new.md' }).waitFor()
    await until(async () => assert.equal(workspaceCount(await api('/api/v1/home/usage')), workspaceCount(before) + 1), '一次用户搜索统计')
    const start = network.length; await delay(10000)
    assert.ok(network.slice(start).filter(x => x.path === '/api/v1/search' && x.method === 'POST').length >= 2, '实际观察自动搜索刷新')
    assert.equal(workspaceCount(await api('/api/v1/home/usage')), workspaceCount(before) + 1)
    const id = randomUUID()
    for (let n = 0; n < 2; n++) await api('/api/v1/search', { query: 'homewillow81297' }, 'POST', { 'x-linkly-operation-id': id })
    await api('/api/v1/search', { query: '  ' }, 'POST', { 'x-linkly-operation-id': randomUUID() })
    assert.equal(workspaceCount(await api('/api/v1/home/usage')), workspaceCount(before) + 2)
    assert.equal((await raw('/api/v1/search', { query: 'invalidid' }, 'POST', { 'x-linkly-operation-id': 'invalid' })).status, 400)
    assert.equal(dbQuery('SELECT * FROM home_searches').length, workspaceCount(before) + 2)
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'search').status, 'complete')
    return { before: workspaceCount(before), after: workspaceCount(await api('/api/v1/home/usage')), automaticRefreshes: network.slice(start).filter(x => x.path === '/api/v1/search').length }
  })
  await check('06-agent-usage', '真实Agent调用、成功读取去重及接入引导', async () => {
    const before = await api('/api/v1/home/usage')
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'agent').status, 'pending')
    assert.equal((await raw('/api/v1/agent/search', { query: 'homewillow81297' }, 'POST', { authorization: 'Bearer invalid' })).status, 403)
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'agent').status, 'pending')
    await api('/api/v1/agent/settings', { enabled: true, library_ids: [library.id], notes_write_enabled: false }, 'PUT')
    token = (await api('/api/v1/agent/token', {})).token
    const headers = { authorization: `Bearer ${token}`, 'x-linkly-client': 'Home-QA' }
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'agent').status, 'pending')
    await api('/api/v1/agent/libraries', undefined, 'GET', headers)
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'agent').status, 'pending')
    const hits = await api('/api/v1/agent/search', { query: 'homewillow81297', output_format: 'json' }, 'POST', headers)
    const found = hits.hits.find(x => x.title === 'new.md'); assert.ok(found); target = found.doc_id
    for (let n = 0; n < 2; n++) await api(`/api/v1/agent/read/${target}`, undefined, 'GET', headers)
    const after = await api('/api/v1/home/usage')
    assert.equal(after.calls - before.calls, 5)
    assert.equal(after.readDocuments, 1); assert.equal(after.agents7d.identified, 1)
    assert.equal(after.searches.reduce((a, x) => a + x.agent, 0), 1)
    assert.equal(after.mcp.agentEnabled, true); assert.ok(after.mcp.lastSuccessfulCall)
    assert.equal((await api('/api/v1/home/guide')).steps.find(s => s.id === 'agent').status, 'complete')
    await home(); await page.reload()
    return { before, after, accessedDocument: target }
  })
  await check('07-history-ranges-recording', '7与30天真实筛选、未来时间排除和日志关闭缺口', async () => {
    const before = await api('/api/v1/home/usage')
    dbExec("INSERT INTO activity_calls(at,client,operation,status,duration_ms,document_id) VALUES(strftime('%Y-%m-%dT%H:%M:%SZ','now','-15 days'),'Dated-fixture','read',200,1,777),(strftime('%Y-%m-%dT%H:%M:%SZ','now','-45 days'),'Expired-fixture','read',200,1,778),(strftime('%Y-%m-%dT%H:%M:%SZ','now','+2 days'),'Future-fixture','read',200,1,779);")
    const seven = await api('/api/v1/home/usage?days=7'), thirty = await api('/api/v1/home/usage?days=30')
    assert.equal(seven.calls, before.calls); assert.equal(thirty.calls, before.calls + 1)
    assert.equal(thirty.readDocuments, before.readDocuments + 1)
    assert.equal(seven.searches.length, 8); assert.equal(thirty.searches.length, 31)
    await api('/api/v1/agent/activity/settings', { record_logs: false, auto_update: false }, 'PUT')
    const beforeOff = workspaceCount(await api('/api/v1/home/usage'))
    await api('/api/v1/search', { query: 'homewillow81297' }, 'POST', { 'x-linkly-operation-id': randomUUID() })
    const disabled = await api('/api/v1/home/usage')
    assert.equal(workspaceCount(disabled), beforeOff); assert.equal(disabled.coverage.recordingEnabled, false); assert.equal(disabled.coverage.hasKnownGaps, true)
    await api('/api/v1/agent/activity/settings', { record_logs: true, auto_update: false }, 'PUT')
    await page.reload()
    await page.getByTestId('home-usage-30').click()
    await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /滚动 30 天/), '30天范围UI')
    await page.getByTestId('home-usage-7').click()
    await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /滚动 7 天/), '7天范围UI')
    return { seven, thirty, disabled, syntheticDates: ['-15 days', '-45 days', '+2 days'] }
  })
  await check('08-guide-restart-owner', '引导隐藏恢复、跨浏览器与重启持久化及配置权限', async () => {
    const current = await api('/api/v1/home/guide')
    assert.equal(current.steps.filter(s => s.status === 'complete').length, 3)
    await api('/api/v1/home/guide', { hidden: true }, 'PUT')
    await page.reload(); await page.getByTestId('home-guide-restore').waitFor()
    const other = await browser.newPage(); await other.goto(base); await other.getByTestId('home-guide-restore').waitFor(); await other.close()
    await stop(); await start(); assert.equal((await api('/api/v1/home/guide')).hidden, true)
    await page.reload(); await page.getByTestId('home-guide-restore').click()
    await until(async () => assert.equal((await api('/api/v1/home/guide')).hidden, false), '恢复引导')
    assert.equal((await raw('/api/v1/home/guide', { hidden: true }, 'PUT', { origin: 'https://example.org' })).status, 403)
    assert.equal((await raw('/api/v1/home/guide', { hidden: true, search: true }, 'PUT')).status, 422)
    for (const path of ['/api/v1/home/assets', '/api/v1/home/usage', '/api/v1/home/guide']) {
      assert.equal((await raw(path, undefined, 'GET', { authorization: `Bearer ${token}` })).status, 403)
      assert.equal((await raw(path)).headers.get('cache-control'), 'no-store')
    }
    assert.equal((await raw('/api/v1/home/usage?days=99')).status, 400)
    return { before: current, after: await api('/api/v1/home/guide'), acrossBrowsers: true }
  })
  await check('09-failure-race', '资产失败独立重试及范围旧响应不覆盖新选择', async () => {
    await page.route('**/api/v1/home/assets', route => route.fulfill({ status: 503, contentType: 'application/json', body: JSON.stringify({ message: 'synthetic asset failure' }) }))
    await page.reload(); await page.getByTestId('home-assets-retry').waitFor()
    await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /Agent 调用/), '资产失败不阻塞统计')
    await page.unroute('**/api/v1/home/assets'); await page.getByTestId('home-assets-retry').click()
    await until(async () => assert.match(await page.getByTestId('home-assets').innerText(), /文件总量 4/), '资产重试成功')
    await page.route('**/api/v1/home/usage*', route => route.fulfill({ status: 503, contentType: 'application/json', body: JSON.stringify({ message: 'synthetic usage failure' }) }))
    await page.getByTestId('home-usage-30').click(); await page.getByTestId('home-usage-retry').waitFor()
    assert.match(await page.getByTestId('home-assets').innerText(), /文件总量 4/)
    await page.unroute('**/api/v1/home/usage*'); await page.getByTestId('home-usage-retry').click()
    await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /滚动 30 天/), '统计重试成功')
    let release, enteredResolve
    const entered = new Promise(done => { enteredResolve = done })
    const held = new Promise(done => { release = done })
    await page.route('**/api/v1/home/usage?days=30', async route => { const response = await route.fetch(); enteredResolve(); await held; await route.fulfill({ response }) })
    await page.getByTestId('home-usage-30').click(); await entered
    await page.getByTestId('home-usage-7').click()
    await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /滚动 7 天/), '最新选择7天完成')
    release(); await delay(500); assert.doesNotMatch(await page.getByTestId('home-usage').innerText(), /滚动 30 天/)
    await page.unroute('**/api/v1/home/usage?days=30')
    return { independentRetries: true, staleThirtyDayResponseIgnored: true }
  })
  await check('10-shortcuts-layout-idle', '导航快捷键、侧栏偏好、窄窗与首页只读轮询', async () => {
    await home(); await page.getByTestId('home-assets').getByRole('button', { name: /已创建库/ }).click()
    assert.equal(await page.getByRole('group', { name: '资料库页签' }).getByRole('button', { name: '库', exact: true }).getAttribute('aria-pressed'), 'true')
    await home(); await page.getByTestId('home-assets').getByRole('button', { name: /监控目录/ }).click()
    assert.equal(await page.getByRole('group', { name: '资料库页签' }).getByRole('button', { name: '资料', exact: true }).getAttribute('aria-pressed'), 'true')
    await home()
    await page.keyboard.press('Meta+b'); await page.getByTestId('workspace-sidebar').waitFor({ state: 'hidden' })
    await page.reload(); await page.getByTestId('workspace-sidebar').waitFor({ state: 'hidden' })
    await page.keyboard.press('Meta+b'); await page.getByTestId('workspace-sidebar').waitFor()
    await page.keyboard.press('Meta+l'); await page.getByTestId('search-input').waitFor()
    await page.keyboard.press('Meta+0'); await page.getByTestId('home-assets').waitFor()
    await page.keyboard.press('Meta+Shift+n'); await page.getByLabel('笔记时间线').waitFor()
    await home(); await page.getByTestId('home-usage').getByRole('button', { name: '更多', exact: true }).click()
    await page.getByTestId('workspace-back').click(); await page.getByTestId('home-assets').waitFor()
    await page.setViewportSize({ width: 390, height: 844 })
    await until(async () => assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)), '窄窗页面不横向溢出')
    await page.screenshot({ path: join(evidence, 'narrow.png'), fullPage: true })
    await page.getByTestId('home-usage').scrollIntoViewIfNeeded()
    assert.equal(await page.locator('.main').evaluate(element => element.scrollWidth <= element.clientWidth), true, '主工作区窄窗不横向溢出')
    await page.screenshot({ path: join(evidence, 'narrow-usage.png'), fullPage: true })
    await page.setViewportSize({ width: 1400, height: 1100 })
    await page.reload(); await until(async () => assert.match(await page.getByTestId('home-usage').innerText(), /Agent 调用/), '首页读完')
    const before = await api('/api/v1/home/usage'), from = network.length
    await delay(16500)
    const requests = network.slice(from)
    assert.ok(requests.some(x => x.path === '/api/v1/home/assets'))
    assert.ok(!requests.some(x => x.path === '/api/v1/search' || x.path.startsWith('/api/v1/models/')))
    const after = await api('/api/v1/home/usage')
    assert.equal(after.calls, before.calls); assert.equal(workspaceCount(after), workspaceCount(before))
    const homeText = await page.getByTestId('home-assets').innerText(); assert.doesNotMatch(homeText, /待接入|热力图待/)
    return { windowWidth: 390, pollRequests: requests, statisticsUnchanged: true }
  })
  await check('11-guide-mutation-race', '引导保存期间禁止重复操作和轮询覆盖', async () => {
    await home(); await until(async () => assert.equal(await page.getByTestId('home-guide').getAttribute('aria-busy'), 'false'), '引导已加载')
    let release, enteredResolve
    const held = new Promise(done => { release = done }), entered = new Promise(done => { enteredResolve = done })
    let getsDuringSave = 0
    await page.route('**/api/v1/home/guide', async route => {
      if (route.request().method() !== 'PUT') { getsDuringSave++; return route.continue() }
      const response = await route.fetch(); enteredResolve(); await held; await route.fulfill({ response })
    })
    await page.getByTestId('home-guide').getByRole('button', { name: '跳过', exact: true }).click(); await entered
    assert.equal(await page.getByTestId('home-guide').getByRole('button', { name: '跳过', exact: true }).isDisabled(), true)
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); await delay(300)
    assert.equal(getsDuringSave, 0)
    release(); await page.getByTestId('home-guide-restore').waitFor()
    await page.unroute('**/api/v1/home/guide'); await page.getByTestId('home-guide-restore').click()
    await until(async () => assert.equal((await api('/api/v1/home/guide')).hidden, false), '引导恢复持久值')
    return { getsDuringSave, duplicateMutationDisabled: true }
  })
  assert.deepEqual(errors, [])
  result.environment = { node: process.version, binary_sha256: hash(await readFile(binary)), frontend_entry_sha256: hash(await readFile(join(project, 'web/.output/public/index.html'))), test_data: '临时合成目录，无用户原件写入' }
  result.verified = true; result.finished_at = new Date().toISOString()
  await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2)); console.log('第01项真实 Chrome、旧库迁移、统计与导航专项全部通过')
} finally { if (browser) await browser.close(); await stop(); await rm(temp, { recursive: true, force: true }) }
