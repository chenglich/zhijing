import assert from 'node:assert/strict'
import { createHash, randomUUID } from 'node:crypto'
import { spawn } from 'node:child_process'
import { createRequire } from 'node:module'
import { access, mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { createChatProvider } from './fixtures/chat-provider.mjs'

const project = fileURLToPath(new URL('../', import.meta.url))
const require = createRequire(resolve(process.env.LINKLY_VERIFY_DEPS ?? fileURLToPath(new URL('../../', import.meta.url)), 'package.json'))
const { chromium } = require('playwright')
const binary = process.env.LINKLY_VERIFY_BINARY ?? join(project, 'server/target/debug/linkly-server')
const port = String(process.env.LINKLY_PHASE07_PORT ?? 17870)
const providerPort = Number(process.env.LINKLY_PHASE07_PROVIDER_PORT ?? 17871)
const base = `http://127.0.0.1:${port}`, chat = '/api/v1/chat'
const realMode = process.env.LINKLY_PHASE07_REAL ?? 'auto'
assert.ok(['required', 'auto', 'off'].includes(realMode), 'LINKLY_PHASE07_REAL=required|auto|off')
assert.notEqual(port, '17861', '不得占用既有验收端口')
assert.notEqual(port, String(providerPort), '应用与协议服务端口必须独立')
const evidence = join(project, '.audit/07-chat/evidence')
const temp = await realpath(await mkdtemp(join(tmpdir(), 'linkly-phase07-')))
const fixture = join(temp, 'sources'), data = join(temp, 'data')
const query = 'phase07orchid', secret = 'phase07_synthetic_secret_73916'
const original = '# 兰花证据\n\n兰花校验数字为 582736。\n此数字仅来自这份合成资料。\npassword = "' + secret + '"\n'
const cases = [], screenshots = [], browserErrors = [], expectedBrowserEvents = [], networkViolations = [], requests = [], logs = []
let browserOffline = false
const result = { verified: false, protocol_verified: false, real_llm: { status: 'not-run', endpoint: process.env.LINKLY_CHAT_ENDPOINT ?? 'http://127.0.0.1:11440' }, started_at: new Date().toISOString(), temp, cases, screenshots, browser_errors: browserErrors, expected_browser_events: expectedBrowserEvents, network_violations: networkViolations }
let service, provider, browser, page, context, source, library, documentId, cited, citedSession, initialPolicy
await Promise.all([mkdir(fixture), mkdir(evidence, { recursive: true }), access(binary)])

async function until(fn, label, timeout = 45000, interval = 100) {
  const deadline = Date.now() + timeout; let error
  do { try { return await fn() } catch (cause) { error = cause; await delay(interval) } } while (Date.now() < deadline)
  throw new Error(label, { cause: error })
}
async function save() {
  await Promise.all([
    writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2)),
    writeFile(join(evidence, 'requests.json'), JSON.stringify(requests, null, 2)),
    writeFile(join(evidence, 'provider.json'), JSON.stringify({ calls: provider?.calls ?? [], faults: provider?.faults ?? [] }, null, 2)),
    writeFile(join(evidence, 'server.log'), logs.join('')),
  ])
}
async function check(name, run, layer = 'protocol') {
  const entry = { name, layer, status: 'running', started_at: new Date().toISOString() }; cases.push(entry)
  console.log(`验收 ${name}`)
  try { entry.evidence = await run(); entry.status = 'passed' }
  catch (error) { entry.status = 'failed'; entry.error = error.stack; if (error.cause) entry.cause = error.cause.stack; throw error }
  finally { entry.finished_at = new Date().toISOString(); await save() }
}
async function raw(path, body, method = body === undefined ? 'GET' : 'POST', headers = { Origin: base }, timeout = 45000) {
  const response = await fetch(base + path, { method, headers: { ...headers, ...(body === undefined ? {} : { 'content-type': 'application/json' }) }, ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(timeout) })
  const text = await response.text(); let value
  try { value = JSON.parse(text) } catch { value = text }
  requests.push({ path, method, status: response.status, body, value, headers: { cache_control: response.headers.get('cache-control') } })
  return { response, value }
}
async function api(path, body, method) {
  const out = await raw(path, body, method)
  assert.ok(out.response.ok, `${out.response.status} ${path} ${JSON.stringify(out.value)}`)
  return out.value
}
async function configure(endpoint = provider.endpoint, model = 'phase07-protocol:fixture') {
  const current = await api(chat + '/models')
  const value = await api(chat + '/models', { revision: current.revision, enabled: true, endpoint, model }, 'PUT')
  assert.equal(value.status, 'unchecked', '配置修改清除过期能力检查')
  const checked = await api(chat + '/models/check', {})
  assert.equal(checked.status, 'ready', JSON.stringify(checked)); assert.ok(checked.capabilities.includes('tools'))
  return checked
}
async function start() {
  const child = spawn(binary, [], { env: { ...process.env, LINKLY_PORT: port, LINKLY_DATA_DIR: data, LINKLY_PUBLIC_DIR: join(project, 'web/.output/public'), LINKLY_WATCH_FIXTURE_DIR: join(temp, 'watch') }, stdio: ['ignore', 'pipe', 'pipe'] })
  service = { child, exited: new Promise(done => child.once('close', done)) }
  child.stdout.on('data', bytes => logs.push(String(bytes)))
  child.stderr.on('data', bytes => logs.push(String(bytes)))
  child.on('error', error => logs.push(error.stack))
  await until(async () => { assert.equal(child.exitCode, null); assert.equal((await fetch(base + '/api/v1/index/status', { signal: AbortSignal.timeout(2000) })).status, 200) }, '服务启动')
}
async function stop() {
  if (!service) return
  const active = service; service = undefined; active.child.kill('SIGTERM')
  const timer = setTimeout(() => active.child.kill('SIGKILL'), 3000)
  try { await active.exited } finally { clearTimeout(timer) }
}
async function session() { return api(chat + '/sessions', { request_id: randomUUID() }) }
async function snapshot(id) { return api(chat + '/sessions/' + id) }
async function submit(id, message, mentions = [], extra = {}) {
  const current = await snapshot(id)
  return api(chat + `/sessions/${id}/runs`, { request_id: randomUUID(), expected_session_revision: current.session.revision, message, mentions, ...extra })
}
async function terminal(id, runId, timeout = 45000) {
  return until(async () => { const value = await snapshot(id); const run = value.runs.find(run => run.id === runId); assert.ok(run); assert.ok(['completed', 'cancelled', 'failed', 'interrupted'].includes(run.state)); return value }, `运行终态 ${runId}`, timeout)
}
async function partial(id, runId) {
  return until(async () => { const value = await snapshot(id); const run = value.runs.find(run => run.id === runId); assert.ok(run); assert.equal(run.state, 'running'); const message = value.messages.find(message => message.id === run.assistant_message_id); assert.ok(message?.body.length > 0); return value }, `部分答案已持久化 ${runId}`)
}
function answer(value, runId) {
  const run = value.runs.find(run => run.id === runId)
  assert.ok(run); return value.messages.find(message => message.id === run.assistant_message_id)
}
async function events(runId, after = 0) {
  const collected = []; let cursor = after, terminal = false
  do {
    const page = await api(chat + `/runs/${runId}/events?after=${cursor}&limit=2&wait_ms=0`)
    assert.ok(Array.isArray(page.events)); assert.ok(Number.isInteger(page.next_cursor)); assert.ok(page.next_cursor >= cursor)
    for (const event of page.events) { assert.ok(event.seq > cursor); assert.ok(typeof event.kind === 'string'); cursor = event.seq; collected.push(event) }
    assert.equal(page.next_cursor, cursor, '游标只推进实际返回事件')
    terminal = page.terminal
    if (!page.has_more) break
    assert.ok(page.events.length, 'has_more 不得制造空转')
  } while (collected.length < 10000)
  assert.ok(collected.length < 10000, '事件分页必须收敛')
  return { events: collected, cursor, terminal }
}
async function shot(name) { await page.screenshot({ path: join(evidence, name), fullPage: true }); screenshots.push(name) }
async function openChat() {
  await page.getByTestId('shell-primary').getByRole('button', { name: '问答', exact: true }).click()
  await page.getByTestId('chat-input').waitFor()
}
async function selectSession(id) {
  await openChat()
  await page.getByTestId(`chat-session-${id}`).click(); await page.getByTestId('chat-input').waitFor()
}
async function browserSubmit(text) {
  await page.getByTestId('chat-input').fill(text)
  const response = page.waitForResponse(response => /\/api\/v1\/chat\/sessions\/[^/]+\/runs$/.test(new URL(response.url()).pathname) && response.request().method() === 'POST' && response.ok())
  await page.getByTestId('chat-send').click()
  return (await response).json()
}
async function browserAnswer(run) {
  const value = await terminal(run.session_id, run.run_id)
  assert.equal(value.runs.find(item => item.id === run.run_id).state, 'completed')
  const message = answer(value, run.run_id); assert.ok(message.body)
  await until(async () => assert.ok((await page.getByTestId('chat-message').allTextContents()).some(text => text.includes(message.body.replace(/\[\[cite:[^\]]+\]\]/g, '').trim()))), 'Chrome 显示当前答案')
  return value
}
async function readable() {
  return until(async () => {
    const hits = await api('/api/v1/search', { query })
    const found = hits.hits.find(hit => hit.title === 'phase07orchid.md')
    assert.ok(found); const doc = await api(`/api/v1/documents/${found.id}/read`); assert.match(doc.body, /582736/)
    return found.id
  }, '合成资料已可检索并读取')
}

try {
  assert.equal(await fetch(base).then(() => true, () => false), false, '应用验收端口已被占用')
  assert.equal(await fetch(`http://127.0.0.1:${providerPort}`).then(() => true, () => false), false, '协议验收端口已被占用')
  result.environment = { node: process.version, binary, binary_sha256: createHash('sha256').update(await readFile(binary)).digest('hex'), entry_sha256: createHash('sha256').update(await readFile(join(project, 'web/.output/public/index.html'))).digest('hex'), script_sha256: createHash('sha256').update(await readFile(fileURLToPath(import.meta.url))).digest('hex'), provider_sha256: createHash('sha256').update(await readFile(fileURLToPath(new URL('./fixtures/chat-provider.mjs', import.meta.url)))).digest('hex'), port, provider_port: providerPort }
  await writeFile(join(fixture, 'phase07orchid.md'), original)
  await mkdir(join(fixture, 'pathonlyneedle'), { recursive: true })
  for (let i = 0; i < 12; i++) await writeFile(join(fixture, `basenamehit-${String(i).padStart(2, '0')}.md`), `合成候选 ${i}`)
  await writeFile(join(fixture, 'pathonlyneedle/plain.md'), '路径关键词不应命中文件 basename')
  provider = await createChatProvider({ port: providerPort, query, filename: 'phase07orchid.md' })
  await start()
  await api('/api/v1/models/embedding', { enabled: false }, 'PUT')
  source = await api('/api/v1/roots', { path: fixture })
  library = await api('/api/v1/libraries', { name: 'Phase 07 合成资料', slug: 'phase07-synthetic', root_ids: [source.id] })
  documentId = await readable(); initialPolicy = await api('/api/v1/privacy/settings')

  await check('模型设置校验回环、版本冲突与真实 tools 能力', async () => {
    const initial = await api(chat + '/models'); assert.equal(initial.enabled, false)
    for (const endpoint of ['http://example.com:11440', 'http://127.0.0.1:17871/api', 'http://user@127.0.0.1:17871', 'http://127.0.0.1:17871?x=1']) {
      const response = await raw(chat + '/models', { revision: initial.revision, enabled: true, endpoint, model: 'fixture' }, 'PUT'); assert.equal(response.response.status, 400)
    }
    const checked = await configure()
    const stale = await raw(chat + '/models', { revision: initial.revision, enabled: true, endpoint: provider.endpoint, model: 'stale' }, 'PUT'); assert.equal(stale.response.status, 409)
    provider.capabilities(['completion'])
    const unsupported = await api(chat + '/models/check', {}); assert.equal(unsupported.status, 'unsupported')
    provider.capabilities(['completion', 'tools']); await configure()
    return { initial, checked, unsupported, endpoint_rejections: 4 }
  })

  await check('全部聊天读取需同源并 no-store，Bearer 与跨站被拒绝', async () => {
    const current = await session()
    for (const path of [chat + '/models', chat + '/sessions', chat + `/sessions/${current.id}`, chat + '/mentions?q=']) {
      const accepted = await raw(path); assert.equal(accepted.response.status, 200); assert.match(accepted.response.headers.get('cache-control') ?? '', /no-store/)
      for (const headers of [{}, { Origin: 'http://evil.invalid' }, { Origin: base, authorization: 'Bearer invented' }, { 'Sec-Fetch-Site': 'cross-site' }]) assert.equal((await raw(path, undefined, 'GET', headers)).response.status, 403, `${path} 必须拒绝 ${JSON.stringify(headers)}`)
      assert.equal((await raw(path, undefined, 'GET', { 'Sec-Fetch-Site': 'same-origin' })).response.status, 200)
    }
    return { paths: 4, unauthorized_variants: 4 }
  })

  await check('@知识库全列、文件和目录最多八项且仅 basename 匹配', async () => {
    const empty = await api(chat + '/mentions?q='); assert.ok(empty.libraries.some(item => item.id === library.id)); assert.deepEqual(empty.files, []); assert.deepEqual(empty.folders, [])
    await until(async () => { const found = await api(chat + '/mentions?q=basenamehit'); assert.equal(found.files.length + found.folders.length, 8); return found }, '候选索引达到八项上限')
    const pathOnly = await api(chat + '/mentions?q=pathonlyneedle'); assert.ok(pathOnly.folders.some(item => item.relative_path === 'pathonlyneedle')); assert.deepEqual(pathOnly.files, [])
    const actual = await api(chat + `/mentions?q=${query}`); assert.ok(actual.files.some(item => item.id === documentId))
    return { library: library.id, document: documentId, basename_only: pathOnly }
  })

  await check('相同发送幂等、不同载荷冲突、并发独占与事件重放', async () => {
    provider.scenario('slow')
    const current = await session(), requestId = randomUUID()
    const payload = { request_id: requestId, expected_session_revision: current.revision, message: '检查幂等和并发', mentions: [] }
    const first = await api(chat + `/sessions/${current.id}/runs`, payload)
    const duplicate = await api(chat + `/sessions/${current.id}/runs`, payload); assert.deepEqual(duplicate, first)
    const conflict = await raw(chat + `/sessions/${current.id}/runs`, { ...payload, message: '不同载荷' }); assert.equal(conflict.response.status, 409)
    const state = await partial(current.id, first.run_id)
    const concurrent = await raw(chat + `/sessions/${current.id}/runs`, { ...payload, request_id: randomUUID(), expected_session_revision: state.session.revision }); assert.equal(concurrent.response.status, 409)
    assert.equal((await raw(chat + `/sessions/${current.id}`, undefined, 'DELETE')).response.status, 409)
    await api(chat + `/runs/${first.run_id}/cancel`, {})
    const done = await terminal(current.id, first.run_id); assert.equal(done.runs[0].state, 'cancelled'); assert.equal(done.messages.filter(item => item.role === 'user').length, 1)
    const replay = await events(first.run_id); assert.equal(replay.terminal, true); assert.ok(replay.events.length >= 2)
    assert.deepEqual((await events(first.run_id)).events, replay.events, '重复取事件不得增写或漂移')
    assert.deepEqual((await events(first.run_id, replay.cursor)).events, [])
    assert.equal((await api(chat + `/runs/${first.run_id}/cancel`, {})).state, 'cancelled')
    await delay(2500)
    const later = await snapshot(current.id); assert.equal(answer(later, first.run_id).body, answer(done, first.run_id).body, '取消后的晚到文本不得保存')
    provider.scenario('grounded')
    return { session_id: current.id, run_id: first.run_id, events: replay.events.map(event => ({ seq: event.seq, kind: event.kind })), partial: answer(done, first.run_id).body }
  })

  browser = await chromium.launch({ channel: process.env.LINKLY_VERIFY_CHANNEL || undefined, headless: true })
  context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, acceptDownloads: true })
  page = await context.newPage()
  page.on('pageerror', error => browserErrors.push(error.stack ?? error.message))
  page.on('console', message => { if (message.type() !== 'error') return; if (browserOffline && /ERR_INTERNET_DISCONNECTED|Failed to fetch|NetworkError/i.test(message.text())) expectedBrowserEvents.push({ case: 'controlled-browser-offline', message: message.text() }); else browserErrors.push(message.text()) })
  page.on('request', request => { const url = new URL(request.url()); if (!['data:', 'blob:'].includes(url.protocol) && url.origin !== base) networkViolations.push({ url: request.url(), resource: request.resourceType() }) })
  await page.goto(base); await openChat()

  await check('Chrome 模型配置保存和实际能力检查', async () => {
    await page.getByTestId('chat-models-open').click()
    const dialog = page.getByRole('dialog'); await dialog.waitFor()
    await until(async () => assert.equal(await dialog.getByLabel('本地 Ollama 地址', { exact: true }).inputValue(), provider.endpoint), '配置已加载')
    await dialog.getByLabel('模型名称', { exact: true }).fill('phase07-protocol:fixture')
    await dialog.getByRole('button', { name: '保存', exact: true }).click()
    await until(async () => { const current = await api(chat + '/models'); assert.equal(current.status, 'unchecked'); return current }, 'Chrome 保存清除旧检查')
    await dialog.getByRole('button', { name: '检查模型', exact: true }).click()
    await until(async () => assert.equal((await api(chat + '/models')).status, 'ready'), 'Chrome 实际检查 tools 能力')
    await until(async () => assert.match(await dialog.innerText(), /ready/), 'Chrome 显示可用状态')
    await shot('model-config-ready.png'); await page.keyboard.press('Escape')
    return { endpoint: provider.endpoint, model: 'phase07-protocol:fixture', status: 'ready' }
  }, 'browser-protocol')

  await check('Chrome 真发送、分块流、search/read、真实引用和 @清空', async () => {
    provider.scenario('forged')
    await page.getByRole('button', { name: '添加资料', exact: true }).click()
    await page.getByTestId('chat-mention-input').fill('')
    await page.getByTestId('chat-mention-input').click()
    await page.getByTestId('chat-mention-option').filter({ hasText: library.name }).click()
    assert.equal(await page.getByTestId('chat-mention-chip').count(), 1)
    await page.getByRole('dialog').getByRole('button', { name: '完成', exact: true }).click()
    const run = await browserSubmit('请检索 phase07orchid 并读取正文，给出兰花校验数字与可点击引用。')
    await until(async () => assert.equal(await page.getByTestId('chat-mention-chip').count(), 0), '发送成功不继承上条 @')
    const value = await browserAnswer(run)
    assert.match(answer(value, run.run_id).body, /582736/)
    assert.ok(value.tools.some(item => /search$/.test(item.name) && item.status === 'completed'))
    assert.ok(value.tools.some(item => /read$/.test(item.name) && item.status === 'completed'))
    assert.ok(value.reads.some(item => item.document_id === documentId))
    assert.equal(value.citations.length, 1, '伪造标记不得生成可点击引用')
    cited = value.citations[0]; citedSession = run.session_id
    assert.equal(cited.document_id, documentId); assert.ok(value.reads.some(item => item.id === cited.read_id))
    await page.getByTestId('chat-tool').first().waitFor()
    assert.equal(await page.getByTestId('chat-citation').count(), 1)
    await page.getByTestId('chat-citation').first().click()
    await page.getByRole('dialog').waitFor(); assert.match(await page.getByRole('dialog').innerText(), /582736/)
    await shot('grounded-citation.png'); await page.keyboard.press('Escape')
    const assistant = answer(value, run.run_id)
    for (const path of [chat + `/runs/${run.run_id}/events?after=0&wait_ms=0`, chat + `/citations/${cited.id}`, chat + `/reads/${cited.read_id}`, chat + `/messages/${assistant.id}/export?format=markdown`]) {
      const accepted = await raw(path); assert.equal(accepted.response.status, 200); assert.match(accepted.response.headers.get('cache-control') ?? '', /no-store/)
      assert.equal((await raw(path, undefined, 'GET', {})).response.status, 403)
      assert.equal((await raw(path, undefined, 'GET', { Origin: 'http://evil.invalid' })).response.status, 403)
      assert.equal((await raw(path, undefined, 'GET', { Origin: base, authorization: 'Bearer invented' })).response.status, 403)
    }
    const messageRow = page.getByTestId('chat-message').filter({ has: page.getByTestId('chat-citation') }).last()
    const downloading = page.waitForEvent('download')
    await messageRow.getByRole('button', { name: '下载 Markdown', exact: true }).click()
    const download = await downloading; const downloadPath = await download.path(); assert.ok(downloadPath)
    const downloaded = await readFile(downloadPath, 'utf8'); assert.match(downloaded, /582736/); assert.ok(!downloaded.includes(secret))
    await download.saveAs(join(evidence, 'browser-answer.md'))
    const outbound = JSON.stringify(provider.calls.filter(call => call.path === '/api/chat'))
    assert.ok(!outbound.includes(secret), 'search 和 read 发给模型前均须脱敏')
    provider.scenario('grounded')
    return { session_id: run.session_id, run_id: run.run_id, tools: value.tools.map(item => ({ name: item.name, status: item.status })), citation: cited }
  }, 'browser-protocol')

  await check('Chrome 断线、离开视图和刷新不重复发送或取消运行', async () => {
    provider.scenario('slow')
    const run = await browserSubmit('断线后继续的合成请求')
    await partial(run.session_id, run.run_id)
    browserOffline = true; await context.setOffline(true)
    await page.getByTestId('shell-primary').getByRole('button', { name: '首页', exact: true }).click()
    const done = await terminal(run.session_id, run.run_id); assert.equal(done.runs.find(item => item.id === run.run_id).state, 'completed')
    await context.setOffline(false); browserOffline = false; await page.reload(); await selectSession(run.session_id)
    await until(async () => assert.match(await page.getByTestId('chat-message').last().innerText(), /晚到结果/), '刷新恢复已保存答案')
    const restored = await snapshot(run.session_id)
    assert.equal(restored.messages.filter(item => item.role === 'user' && item.body === '断线后继续的合成请求').length, 1)
    assert.equal(restored.runs.filter(item => item.id === run.run_id).length, 1)
    await shot('reload-restores-history.png'); provider.scenario('grounded')
    return { session_id: run.session_id, run_id: run.run_id, state: 'completed', duplicate_users: 0 }
  }, 'browser-protocol')

  await check('Chrome 停止保存部分答案，重试保留旧回答及原问题', async () => {
    provider.scenario('hold')
    const run = await browserSubmit('请重新检索 phase07orchid 的兰花校验数字')
    const saved = await partial(run.session_id, run.run_id)
    await page.getByTestId('chat-stop').click()
    const cancelled = await terminal(run.session_id, run.run_id)
    assert.equal(cancelled.runs.find(item => item.id === run.run_id).state, 'cancelled')
    assert.equal(answer(cancelled, run.run_id).body, answer(saved, run.run_id).body)
    provider.scenario('grounded')
    const response = page.waitForResponse(response => /\/api\/v1\/chat\/sessions\/[^/]+\/runs$/.test(new URL(response.url()).pathname) && response.request().method() === 'POST' && response.ok())
    await page.getByTestId('chat-retry').last().click()
    const retried = await (await response).json(), value = await browserAnswer(retried)
    const retryRun = value.runs.find(item => item.id === retried.run_id)
    assert.equal(retryRun.retry_of, run.run_id); assert.equal(value.messages.filter(item => item.role === 'user' && item.body === '请重新检索 phase07orchid 的兰花校验数字').length, 1)
    assert.equal(answer(value, run.run_id).body, answer(cancelled, run.run_id).body)
    assert.match(answer(value, retried.run_id).body, /582736/)
    await shot('cancel-and-retry.png')
    return { original_run: run.run_id, retry_run: retried.run_id, preserved_partial: answer(value, run.run_id).body }
  }, 'browser-protocol')

  await check('服务重启标记 interrupted，保留部分答案和唯一终态事件', async () => {
    provider.scenario('hold'); const current = await session(), run = await submit(current.id, '重启中断请求')
    const saved = await partial(current.id, run.run_id), before = await events(run.run_id)
    await stop(); await start()
    const restored = await snapshot(current.id); assert.equal(restored.runs[0].state, 'interrupted'); assert.equal(answer(restored, run.run_id).body, answer(saved, run.run_id).body)
    const after = await events(run.run_id); assert.equal(after.terminal, true); assert.deepEqual(after.events.slice(0, before.events.length), before.events)
    const terminalEvents = after.events.filter(event => /interrupted/.test(event.kind) || event.data?.state === 'interrupted')
    assert.equal(terminalEvents.length, 1, '重启仅追加一个 interrupted 终态')
    await stop(); await start(); assert.deepEqual((await events(run.run_id)).events, after.events, '再次重启不得重复终态')
    provider.scenario('grounded')
    const next = await submit(current.id, '恢复后检索 phase07orchid'); const done = await terminal(current.id, next.run_id); assert.equal(done.runs.find(item => item.id === next.run_id).state, 'completed')
    return { session_id: current.id, interrupted: run.run_id, resumed: next.run_id, cursor: after.cursor, terminal_events: terminalEvents }
  })

  await check('缺少 Ollama done 必须失败且保留部分答案', async () => {
    provider.scenario('truncated'); const current = await session(), run = await submit(current.id, '截断协议请求')
    const value = await terminal(current.id, run.run_id); assert.equal(value.runs[0].state, 'failed'); assert.ok(value.runs[0].error_code)
    assert.match(answer(value, run.run_id).body, /连接中断/)
    provider.scenario('grounded'); return { run: value.runs[0], partial: answer(value, run.run_id).body }
  })

  await check('Chrome /compact 与显式压缩保留原消息，失败不推进摘要水位', async () => {
    await page.reload(); await selectSession(citedSession)
    const before = await snapshot(citedSession)
    const response = page.waitForResponse(response => response.url().endsWith(`/api/v1/chat/sessions/${citedSession}/compact`) && response.request().method() === 'POST' && response.ok())
    await page.getByTestId('chat-input').fill('/compact'); await page.getByTestId('chat-send').click()
    const compact = await (await response).json(), done = await terminal(citedSession, compact.run_id)
    assert.equal(done.runs.find(item => item.id === compact.run_id).state, 'completed'); assert.deepEqual(done.messages, before.messages)
    assert.equal(done.compactions.length, before.compactions.length + 1)
    const summary = done.compactions.at(-1)
    for (const heading of ['## 目标', '## 已确认事实', '## 已做工作', '## 决策与约束', '## 待办与未确认', '## 来源']) assert.ok(summary.summary.includes(heading))
    assert.ok(summary.through > 0)
    await until(async () => assert.equal(await page.getByTestId('chat-input').inputValue(), ''), '/compact 命令清空')
    provider.scenario('compact-invalid')
    const failing = page.waitForResponse(response => response.url().endsWith(`/api/v1/chat/sessions/${citedSession}/compact`) && response.request().method() === 'POST' && response.ok())
    await page.getByRole('button', { name: '压缩上下文', exact: true }).click()
    const invalid = await (await failing).json(), failed = await terminal(citedSession, invalid.run_id)
    assert.equal(failed.runs.find(item => item.id === invalid.run_id).state, 'failed'); assert.equal(failed.runs.find(item => item.id === invalid.run_id).error_code, 'COMPACT_INVALID')
    assert.deepEqual(failed.compactions, done.compactions); assert.deepEqual(failed.messages, before.messages)
    provider.scenario('grounded'); await shot('compact-success-and-failure.png')
    return { completed: compact.run_id, failed: invalid.run_id, summary_through: summary.through, original_messages: before.messages.length }
  }, 'browser-protocol')

  await check('当前隐私规则重投影历史、工具、事件和单条导出', async () => {
    await api('/api/v1/privacy/settings', { ...initialPolicy, enabled: false }, 'PUT')
    const current = await session(), run = await submit(current.id, `合成历史 password = "${secret}" 请读 phase07orchid`)
    await terminal(current.id, run.run_id)
    assert.ok(JSON.stringify(await snapshot(current.id)).includes(secret), '对照样本证明原始历史存在合成敏感字段')
    await api('/api/v1/privacy/settings', initialPolicy, 'PUT')
    const value = await snapshot(current.id); assert.ok(!JSON.stringify(value).includes(secret), '历史和已保存工具结果按当前策略脱敏')
    assert.ok(!JSON.stringify(await events(run.run_id)).includes(secret), '重放事件不得绕过当前隐私规则')
    for (const message of value.messages) for (const format of ['markdown', 'html']) {
      const exported = await api(chat + `/messages/${message.id}/export?format=${format}`)
      assert.ok(!exported.content.includes(secret)); assert.ok(exported.filename); assert.ok(exported.mime)
    }
    const startIndex = provider.calls.length
    const next = await submit(current.id, '延续历史，检索 phase07orchid'); await terminal(current.id, next.run_id)
    assert.ok(!JSON.stringify(provider.calls.slice(startIndex)).includes(secret), '模型历史也必须按当前规则重新脱敏')
    provider.scenario('slow'); const raceSession = await session(), race = await submit(raceSession.id, '隐私规则变化时的活动请求')
    await partial(raceSession.id, race.run_id)
    await api('/api/v1/privacy/settings', { ...initialPolicy, types: [...new Set([...initialPolicy.types, 'phone'])] }, 'PUT')
    const interrupted = await terminal(raceSession.id, race.run_id)
    assert.notEqual(interrupted.runs[0].state, 'completed'); assert.match(interrupted.runs[0].error_code ?? interrupted.runs[0].error_message ?? '', /privacy|隐私/i)
    await api('/api/v1/privacy/settings', initialPolicy, 'PUT'); provider.scenario('grounded')
    return { history_session: current.id, privacy_race_run: race.run_id, race_state: interrupted.runs[0].state }
  })

  await check('Chrome 模型 HTML 与远程 Markdown 安全输出及窄屏', async () => {
    provider.scenario('unsafe'); await page.reload(); await selectSession(citedSession)
    const run = await browserSubmit('输出合成恶意 HTML 安全样本'), value = await browserAnswer(run)
    assert.ok(answer(value, run.run_id).body.includes('<script>'), '保存原文与安全渲染分开验证')
    assert.equal(await page.evaluate(() => window.phase07xss), undefined)
    assert.equal(await page.locator('script[src*="phase07.invalid"],img[src*="phase07.invalid"],a[href^="javascript:"]').count(), 0)
    const exported = await api(chat + `/messages/${answer(value, run.run_id).id}/export?format=html`)
    assert.ok(!/<script[\s>]|<img[\s>]|onerror\s*=/i.test(exported.content.replace(/&lt;[^\n]*?(?:&gt;|$)/g, '')), 'HTML 导出不得保留可执行标签')
    assert.match(exported.content, /&lt;script&gt;/)
    await page.setViewportSize({ width: 760, height: 900 })
    assert.ok(await page.getByTestId('chat-input').isVisible()); assert.ok(await page.getByTestId('chat-send').isVisible())
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth + 1), false, '窄屏不横向溢出')
    await shot('narrow-safe-markdown.png'); await page.setViewportSize({ width: 1440, height: 1000 }); provider.scenario('grounded')
    return { run_id: run.run_id, escaped_html_export: true, viewport: 760 }
  }, 'browser-protocol')

  await check('来源修改和移除后引用明确 changed 与 unavailable', async () => {
    const initial = await api(chat + `/citations/${cited.id}`); assert.equal(initial.status, 'current'); assert.match(initial.body, /582736/)
    await writeFile(join(fixture, 'phase07orchid.md'), '# 兰花证据新版\n\n兰花校验数字为 927481。\n')
    const changed = await until(async () => { const value = await api(chat + `/citations/${cited.id}`); assert.equal(value.status, 'changed'); return value }, '引用识别新版来源')
    assert.match(changed.body, /582736/, 'changed 保留原读片段'); assert.ok(!changed.body.includes('927481'), '旧行号不得直接投射到新版')
    await rm(join(fixture, 'phase07orchid.md'))
    const missing = await until(async () => { const value = await api(chat + `/citations/${cited.id}`); assert.equal(value.status, 'unavailable'); return value }, '引用来源移除')
    await page.reload(); await selectSession(citedSession); await page.getByTestId('chat-citation').first().click()
    await page.getByRole('dialog').waitFor(); assert.match(await page.getByRole('dialog').innerText(), /不可用|已移除|不存在|无法/)
    await shot('citation-source-unavailable.png'); await page.keyboard.press('Escape')
    await writeFile(join(fixture, 'phase07orchid.md'), original); documentId = await readable()
    return { current: initial.status, changed: changed.status, removed: missing.status, citation_id: cited.id }
  })

  await check('Chrome 历史改名与删除，资料原文件保留', async () => {
    const current = await session(); await page.reload(); await selectSession(current.id)
    const row = page.getByTestId('chat-history-item').filter({ has: page.getByTestId(`chat-session-${current.id}`) })
    await row.getByTestId('chat-history-rename').click()
    const dialog = page.getByRole('dialog'); await dialog.waitFor(); await dialog.getByRole('textbox').fill('07验收重命名会话')
    await dialog.getByRole('button', { name: '保存', exact: true }).click()
    await until(async () => assert.equal((await snapshot(current.id)).session.title, '07验收重命名会话'), 'Chrome 改名已保存')
    await row.getByTestId('chat-history-delete').click(); await page.getByRole('dialog').getByRole('button', { name: '删除聊天', exact: true }).click()
    await until(async () => assert.ok(!(await api(chat + '/sessions')).some(item => item.id === current.id)), 'Chrome 删除会话')
    assert.equal((await raw(chat + `/sessions/${current.id}`)).response.status, 404)
    assert.equal(await readFile(join(fixture, 'phase07orchid.md'), 'utf8'), original)
    await shot('history-rename-delete.png')
    return { deleted_session: current.id, source_preserved: true }
  }, 'browser-protocol')

  assert.deepEqual(provider.faults, [], '固定协议服务自身不得出错')
  assert.deepEqual(networkViolations, [], '页面不得请求远程脚本、图片、字体或其它资源')
  assert.deepEqual(browserErrors, [], 'Chrome 不得有未处理异常或控制台错误')
  result.protocol_verified = true
  await save()

  if (realMode === 'off') result.real_llm.status = 'disabled-explicitly'
  else {
    const endpoint = result.real_llm.endpoint
    assert.notEqual(endpoint, 'http://127.0.0.1:11439', '真实聊天不得使用 embedding 端点')
    const available = await fetch(endpoint + '/api/version', { signal: AbortSignal.timeout(3000) }).then(response => response.ok, () => false)
    if (!available) { result.real_llm.status = 'unavailable'; if (realMode === 'required') throw new Error('真实聊天端点不可用，不能把协议夹具计作真实模型验收') }
    else await check('真实 Qwen 在 Chrome 搜索读取合成唯一事实、引用并重启恢复', async () => {
      const checked = await configure(endpoint, process.env.LINKLY_CHAT_MODEL ?? 'linkly-qwen3-chat:q8')
      result.real_llm.model = checked
      await page.reload(); await openChat(); await page.keyboard.press(process.platform === 'darwin' ? 'Meta+n' : 'Control+n')
      const run = await browserSubmit('请务必先 search 搜索唯一文件名 phase07orchid，再 read 读取该文件正文。兰花校验数字是多少？只根据实际工具证据作答，保留 read 返回的 [[cite:...]] 引用标记。不要猜测。')
      const value = await terminal(run.session_id, run.run_id, 240000)
      const savedRun = value.runs.find(item => item.id === run.run_id); assert.equal(savedRun.state, 'completed', JSON.stringify(savedRun))
      assert.match(answer(value, run.run_id).body, /582736/)
      assert.ok(value.tools.some(item => /search$/.test(item.name) && item.status === 'completed'))
      assert.ok(value.tools.some(item => /read$/.test(item.name) && item.status === 'completed'))
      assert.ok(value.citations.some(item => item.document_id === documentId))
      await page.getByTestId('chat-citation').first().click(); await page.getByRole('dialog').waitFor(); assert.match(await page.getByRole('dialog').innerText(), /582736/)
      await shot('real-qwen-grounded-citation.png'); await page.keyboard.press('Escape')
      await stop(); await start(); await page.reload(); await selectSession(run.session_id)
      await page.getByTestId('chat-citation').first().waitFor()
      const restored = await snapshot(run.session_id)
      assert.deepEqual(restored.messages, value.messages); assert.deepEqual(restored.citations, value.citations)
      await shot('real-qwen-restart-restored.png')
      result.real_llm.status = 'passed'
      return { session_id: run.session_id, run_id: run.run_id, model: checked.model, endpoint, tools: value.tools.map(item => ({ name: item.name, status: item.status })), answer: answer(value, run.run_id).body, citations: value.citations }
    }, 'real-llm')
  }
  assert.deepEqual(networkViolations, []); assert.deepEqual(browserErrors, [])
  result.verified = result.protocol_verified && result.real_llm.status === 'passed'
  console.log(`协议验收通过；真实模型 ${result.real_llm.status}；完整07验收 ${result.verified ? '通过' : '未完成'}`)
} catch (error) {
  result.error = error.stack; if (error.cause) result.cause = error.cause.stack
  if (page) { try { await shot('failure.png'); await writeFile(join(evidence, 'failure.html'), await page.content()) } catch {} }
  process.exitCode = 1
} finally {
  result.finished_at = new Date().toISOString(); result.temp_preserved = !result.verified
  await save(); await browser?.close(); await stop(); await provider?.close()
  if (result.verified) await rm(temp, { recursive: true, force: true })
}
