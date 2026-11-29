import { chooseOption } from './ui-controls.mjs'
import assert from 'node:assert/strict'
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { access, mkdtemp, mkdir, readFile, realpath, rm, utimes, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { extraFormatFixtures, officeFixtures } from './office-fixtures.mjs'

const project = fileURLToPath(new URL('../', import.meta.url))
const require = process.env.LINKLY_VERIFY_DEPS
  ? createRequire(resolve(process.env.LINKLY_VERIFY_DEPS, 'package.json'))
  : createRequire(import.meta.url)
const { chromium } = require('playwright')
const binary = process.env.LINKLY_VERIFY_BINARY ?? join(project, 'server/target/debug/linkly-server')
const web = process.env.LINKLY_PUBLIC_DIR ?? join(project, 'web/.output/public')
const port = process.env.LINKLY_VERIFY_PORT ?? '17862'
const base = `http://127.0.0.1:${port}`
await Promise.all([access(binary), access(join(web, 'index.html'))])
assert.equal(await fetch(base).then(() => true, () => false), false, '验收端口已被占用')

function pngWithText(bytes, text) {
  const payload = Buffer.from('Comment\0' + text)
  const typeAndData = Buffer.concat([Buffer.from('tEXt'), payload])
  let crc = 0xffffffff
  for (const byte of typeAndData) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0)
  }
  const chunk = Buffer.alloc(payload.length + 12)
  chunk.writeUInt32BE(payload.length)
  typeAndData.copy(chunk, 4)
  chunk.writeUInt32BE((crc ^ 0xffffffff) >>> 0, chunk.length - 4)
  return Buffer.concat([bytes.subarray(0, 33), chunk, bytes.subarray(33)])
}

function stableResponse(value) {
  return JSON.parse(JSON.stringify(value, (key, item) => ['_meta', 'relevance', 'semantic_coverage'].includes(key) ? undefined : item))
}

function pdfFixture() {
  const stream = 'BT /F1 14 Tf 12 76 Td (pdfindextoken) Tj ET'
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 120] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    '<< /Length ' + stream.length + ' >>\nstream\n' + stream + '\nendstream',
  ]
  let pdf = '%PDF-1.4\n'
  const offsets = []
  for (const object of objects) {
    offsets.push(pdf.length)
    pdf += offsets.length + ' 0 obj\n' + object + '\nendobj\n'
  }
  const xref = pdf.length
  pdf += 'xref\n0 6\n0000000000 65535 f \n'
  for (const offset of offsets) pdf += String(offset).padStart(10, '0') + ' 00000 n \n'
  return pdf + 'trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n' + xref + '\n%%EOF\n'
}

const temp = await realpath(await mkdtemp(join(tmpdir(), 'linkly-bs-verify-')))
let service
let browser

async function eventually(check, description) {
  const deadline = Date.now() + 25000
  let failure
  while (Date.now() < deadline) {
    try {
      await check()
      return
    } catch (error) {
      failure = error
      await delay(250)
    }
  }
  throw new Error(description, { cause: failure })
}

async function start() {
  const process = spawn(binary, [], {
    env: { ...globalThis.process.env, LINKLY_PORT: port, LINKLY_DATA_DIR: join(temp, 'data'), LINKLY_PUBLIC_DIR: web },
    stdio: 'inherit',
  })
  service = { process, exited: new Promise((done) => process.once('close', done)) }
  process.on('error', (error) => console.error(error))
  await eventually(async () => {
    assert.equal(process.exitCode, null)
    assert.equal((await fetch(base + '/api/v1/index/status')).status, 200)
  }, '本机服务未启动')
  const modelResponse = await fetch(base + '/api/v1/models/embedding', {
    method: 'PUT', headers: { Origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ enabled: false, endpoint: 'http://127.0.0.1:11439', model: 'linkly-qwen3-embedding:q8' }),
  })
  assert.equal(modelResponse.status, 200, '词法回归显式关闭语义模型')
}

async function stop() {
  if (!service) return
  const { process, exited } = service
  service = undefined
  process.kill('SIGTERM')
  const timeout = new AbortController()
  try {
    await Promise.race([exited, delay(2500, undefined, { signal: timeout.signal }).then(() => process.kill('SIGKILL'))])
    await exited
  } finally {
    timeout.abort()
  }
}

try {
  const root = join(temp, 'fixture')
  await mkdir(root)
  await officeFixtures(temp, root)
  await extraFormatFixtures(temp, root)
  await writeFile(join(root, 'sample.mdx'), '# MDX sample\nmdxindextoken\n')
  const outlineBody = ['# 阅读样本', 'readeroutlinetoken', '```', '# 代码中的井号', '```', ...Array(208).fill('段落'), '## 第二节', '结尾正文'].join('\n')
  await writeFile(join(root, 'reading.md'), outlineBody)
  const child = join(root, 'nested')
  await mkdir(child)
  await writeFile(join(child, 'shared.txt'), 'sharedindextoken\n')
  await writeFile(join(child, 'scoped-child.csv'), 'value\nscopeindextoken\n')
  await writeFile(join(root, 'scoped-parent.md'), '# 范围样本\nscopeindextoken\n')
  const note = join(root, 'field-notes.md')
  await writeFile(note, '# 样本笔记\n\ncedarcheckold\n')
  await writeFile(join(root, 'plain-log.txt'), 'plainchecktoken\n')
  await writeFile(join(root, 'reference.pdf'), pdfFixture())
  const invalid = join(root, 'invalid.txt')
  await writeFile(invalid, Buffer.from([0xff, 0xfe, 0xff]))
  await writeFile(join(root, 'password-example.txt'), 'syntheticvisibilitytoken')
  await start()
  browser = await chromium.launch({
    headless: true,
    channel: process.env.LINKLY_VERIFY_CHANNEL || undefined,
  })
  const imageFixture = await browser.newPage({ viewport: { width: 760, height: 260 } })
  await imageFixture.setContent('<body style="margin:24px;background:white;color:black;font: bold 64px Arial"><div>OCR LANTERN</div><div style="font-family:sans-serif">图像识别</div></body>')
  await imageFixture.screenshot({ path: join(root, 'printed-card.png') })
  await imageFixture.close()
  await writeFile(join(root, 'broken-image.png'), 'not an image')
  const page = await browser.newPage({ viewport: { width: 1400, height: 950 } })
  const pageErrors = []
  page.on('pageerror', (error) => pageErrors.push(error.message))
  await page.goto(base)
  const ui = (id) => page.getByTestId(id)
  async function search(query) {
    await ui('search-input').fill(query)
    const response = page.waitForResponse((request) =>
      request.url() === base + '/api/v1/search' && request.request().method() === 'POST')
    await ui('search-submit').click()
    assert.equal((await response).status(), 200)
    await page.getByText(`“${query}” 的结果`, { exact: true }).waitFor({ timeout: 1500 })
  }
  async function hit(query, name, kind) {
    await search(query)
    const item = ui('search-result').filter({ hasText: name })
    await item.waitFor({ timeout: 1000 })
    assert.match(await item.innerText(), kind)
    return item
  }
  async function miss(query) {
    await search(query)
    await ui('search-empty').waitFor({ timeout: 1000 })
    assert.equal(await ui('search-result').count(), 0)
  }

  const navigation = page.getByRole('navigation', { name: '主导航' })
  await navigation.getByRole('button', { name: '首页', exact: true }).waitFor()
  assert.deepEqual((await navigation.getByRole('button').allTextContents()).map((text) => text.trim()),
    ['问答', '找资料', '首页', '笔记', '剪藏', '作品', '资料库'])
  const actions = ui('shell-footer').getByRole('button')
  assert.deepEqual(await actions.evaluateAll((buttons) => buttons.map((button) => button.getAttribute('aria-label'))),
    ['人员菜单', '索引管理', 'Agent 使用', '隐私数据防护', '模型配额'])
  const primary = await ui('shell-primary').getByRole('button').evaluateAll((buttons) =>
    buttons.map((button) => ({ x: button.offsetLeft, y: button.offsetTop })))
  assert.ok(primary[0].y === primary[1].y && primary[0].x < primary[1].x, '问答和找资料需并排显示')
  const sections = await ui('shell-sections').boundingBox()
  const history = await ui('shell-history').boundingBox()
  const footer = await ui('shell-footer').boundingBox()
  assert.ok(sections.y < history.y && history.y < footer.y, '对话历史应位于主导航下方、工具栏上方')
  const top = await ui('home-guide').boundingBox()
  const assets = await ui('home-assets').boundingBox()
  const usage = await ui('home-usage').boundingBox()
  assert.ok(top.y < assets.y && assets.y < usage.y, '首页区块需按引导、资产、统计排列')
  if (process.env.LINKLY_VERIFY_HOME_SCREENSHOT) {
    await page.screenshot({ path: process.env.LINKLY_VERIFY_HOME_SCREENSHOT })
  }
  await page.getByRole('button', { name: '收起侧栏', exact: true }).click()
  await ui('workspace-sidebar').waitFor({ state: 'hidden' })
  await page.getByRole('button', { name: '展开侧栏', exact: true }).click()
  await ui('workspace-sidebar').waitFor()
  console.log('通过：全局导航和工具顺序、首页区块顺序及侧栏收起和展开')

  await ui('pause-index').click()
  await ui('resume-index').waitFor()
  await page.getByRole('navigation').getByRole('button', { name: '资料库', exact: true }).click()
  await ui('add-root-open').click()
  await ui('root-path').fill(root)
  await ui('add-root').click()
  await ui('source-entry').filter({ hasText: 'field-notes.md' }).waitFor()
  await page.getByRole('navigation').getByRole('button', { name: /找资料/ }).click()
  await eventually(() => hit('field-notes', 'field-notes.md', /文件名/), '暂停正文时未发现文件名')
  await miss('cedarcheckold')
  console.log('通过：暂停正文处理时文件名可搜，正文尚无命中')

  await ui('shell-footer').getByRole('button', { name: '索引管理', exact: true }).click()
  await ui('resume-index').click()
  await ui('pause-index').waitFor()
  await navigation.getByRole('button', { name: '找资料', exact: true }).click()
  await eventually(async () => {
    const item = await hit('cedarcheckold', 'field-notes.md', /正文/)
    await item.click()
    await ui('reader-body').waitFor({ timeout: 1000 })
    assert.match(await ui('reader-body').innerText(), /cedarcheckold/)
  }, '恢复后 Markdown 正文不可搜索或阅读')
  await page.keyboard.press('Escape')
  await hit('样本笔记', 'field-notes.md', /正文/)
  await eventually(() => hit('plainchecktoken', 'plain-log.txt', /正文/), 'TXT 正文未命中')
  console.log('通过：恢复处理后可搜索 Markdown 和 TXT 正文，并打开 Markdown 阅读')
  await eventually(async () => {
    const item = await hit('pdfindextoken', 'reference.pdf', /正文/)
    await item.click()
    await ui('reader-body').waitFor({ timeout: 1200 })
    assert.match(await ui('reader-body').innerText(), /pdfindextoken/)
  }, '文本 PDF 应可搜索并打开阅读')
  await page.keyboard.press('Escape')
  console.log('通过：文本 PDF 正文可搜索和阅读')

  for (const [query, name, text] of [
    ['wordindextoken', 'memo.docx', /计划验收 wordindextoken/],
    ['sheetindextoken', 'ledger.xlsx', /sheetindextoken.*行内文本.*42/s],
    ['csvindextoken', 'records.csv', /csvindextoken, 含逗号/],
    ['mdxindextoken', 'sample.mdx', /mdxindextoken/],
  ]) {
    await eventually(async () => {
      const item = await hit(query, name, /正文/)
      await item.click()
      await ui('reader-body').waitFor({ timeout: 1200 })
      assert.match(await ui('reader-body').innerText(), text)
    }, name + ' 应可按正文搜索并阅读')
    await page.keyboard.press('Escape')
  }
  await hit('broken.docx', 'broken.docx', /文件名/)
  console.log('通过：DOCX、XLSX、CSV、MDX 正文可搜索和阅读，损坏 DOCX 仍可按文件名定位')
  const extraFormats = [
    ['slidesindextoken', 'slides.pptx'],
    ['htmlindextoken', 'page.html'],
    ['epubindextoken', 'book.epub'],
  ]
  if (process.platform === 'darwin') extraFormats.push(['rtfindexmarker', 'notes.rtf'], ['docindexmarker', 'legacy.doc'])
  for (const [query, name] of extraFormats) {
    await eventually(async () => {
      const item = await hit(query, name, /正文/)
      await item.click()
      await ui('reader-body').getByText(new RegExp(query)).waitFor({timeout: 1200})
    }, name + ' 应可搜索和阅读')
    await page.keyboard.press('Escape')
  }
  await miss('unsearchablescriptmarker')
  await miss('unsearchablestylemarker')
  console.log('通过：新增文档格式可搜索和阅读，网页脚本与样式不进入正文')
  await eventually(async () => {
    const item = await hit('lantern', 'printed-card.png', /正文/)
    await item.click()
    await ui('reader-body').getByText(/OCR LANTERN/i).waitFor({ timeout: 1500 })
    await ui('reader-body').getByText(/图像识别/).waitFor({ timeout: 1500 })
  }, '图片 OCR 须可搜索并阅读中英文')
  await page.keyboard.press('Escape')
  await hit('broken-image', 'broken-image.png', /文件名/)


  const reading = await hit('readeroutlinetoken', 'reading.md', /正文/)
  await reading.click()
  const outline = page.getByRole('navigation', { name: '文档大纲', exact: true })
  assert.equal(await outline.getByRole('button', { name: '代码中的井号', exact: true }).count(), 0)
  await outline.getByRole('button', { name: '第二节', exact: true }).click()
  await page.getByText('第 201–215 行，共 215 行', { exact: true }).waitFor()
  await ui('reader-body').getByText('结尾正文', { exact: true }).waitFor()
  await page.keyboard.press('Escape')
  console.log('通过：Markdown 大纲可跳转到后续页，代码块不生成标题')




  await writeFile(note, '# 样本笔记\n\ncedarcheckreplacement\n')
  await eventually(() => hit('cedarcheckreplacement', 'field-notes.md', /正文/), '修改后的正文未命中')
  await miss('cedarcheckold')
  console.log('通过：修改后新正文可搜，旧关键词无结果')

  await stop()
  await start()
  await page.reload()
  await page.getByRole('navigation').getByRole('button', { name: /找资料/ }).click()
  await eventually(async () => {
    const item = await hit('cedarcheckreplacement', 'field-notes.md', /正文/)
    await item.click()
    await ui('reader-body').waitFor({ timeout: 1000 })
    assert.match(await ui('reader-body').innerText(), /cedarcheckreplacement/)
  }, '重启后未恢复正文搜索与阅读')
  await page.keyboard.press('Escape')
  await miss('cedarcheckold')
  if (process.env.LINKLY_VERIFY_SCREENSHOT) {
    const item = await hit('cedarcheckreplacement', 'field-notes.md', /正文/)
    await item.click()
    await ui('reader-body').waitFor()
    await page.screenshot({ path: process.env.LINKLY_VERIFY_SCREENSHOT })
  }
  assert.equal(await readFile(note, 'utf8'), '# 样本笔记\n\ncedarcheckreplacement\n')
  console.log('通过：重启后目录和最新正文可用，旧关键词仍无结果，原件保留')

  await page.keyboard.press('Escape')
  await ui('shell-footer').getByRole('button', { name: '索引管理', exact: true }).click()
  await page.getByRole('navigation', { name: '索引管理页签' }).getByRole('button', { name: '无法解析', exact: true }).click()
  const invalidRow = ui('index-failure').filter({ hasText: 'invalid.txt' })
  await ui('index-failure').filter({ hasText: 'broken-image.png' }).waitFor()
  await invalidRow.waitFor()
  assert.match(await invalidRow.innerText(), /无法解码为 UTF-8/)
  const retry = page.waitForResponse((response) =>
    response.url().endsWith('/retry') && response.request().method() === 'POST')
  await invalidRow.getByRole('button', { name: '重试', exact: true }).click()
  assert.equal((await retry).status(), 204)
  await writeFile(invalid, 'recoveredindextoken')
  await page.getByRole('button', { name: '返回', exact: true }).click()
  await eventually(() => hit('recoveredindextoken', 'invalid.txt', /正文/), '修复后的文件应重新可搜')
  console.log('通过：无法解析页显示失败文件和原因，重试请求成功，修复后正文可搜索')

  const indexButton = ui('shell-footer').getByRole('button', { name: '索引管理', exact: true })
  const indexTabs = page.getByRole('navigation', { name: '索引管理页签' })
  const rulesTab = indexTabs.getByRole('button', { name: '规则', exact: true })
  async function openRules() {
    await indexButton.click()
    await rulesTab.click()
  }
  async function editGlobalRules() {
    await page.getByRole('button', { name: '添加规则 所有资料夹', exact: true }).click()
    return page.getByRole('dialog', { name: '排除规则 · 所有资料夹' })
  }
  async function expectRulePreview(pattern) {
    await eventually(async () => assert.match(await ui('rule-preview').innerText({ timeout: 1000 }), pattern),
      '规则预览数量不正确')
  }
  const searchNav = navigation.getByRole('button', { name: '找资料', exact: true })
  await openRules()
  const dialog = await editGlobalRules()
  await dialog.getByRole('textbox', { name: '规则', exact: true }).fill('field-notes.md')
  await dialog.getByRole('button', { name: '添加', exact: true }).click()
  await expectRulePreview(/新增排除 1 个/)
  await dialog.getByRole('button', { name: '取消', exact: true }).click()
  await searchNav.click()
  const originalHit = await hit('cedarcheckreplacement', 'field-notes.md', /正文/)
  assert.ok(await originalHit.isVisible(), '取消规则后正文仍可搜索')
  const visibleId = await page.evaluate(async () => {
    const response = await fetch('/api/v1/search', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({query:'cedarcheckreplacement'}) })
    const result = await response.json()
    return result.hits[0].id
  })

  await openRules()
  await editGlobalRules()
  await dialog.getByRole('textbox', { name: '规则', exact: true }).fill('field-notes.md')
  await dialog.getByRole('button', { name: '添加', exact: true }).click()
  await expectRulePreview(/新增排除 1 个/)
  await dialog.getByRole('button', { name: '保存', exact: true }).click()
  await dialog.waitFor({ state: 'hidden' })
  await searchNav.click()
  await miss('cedarcheckreplacement')
  assert.equal((await fetch(base + '/api/v1/documents/' + visibleId + '/read')).status, 404)
  await navigation.getByRole('button', { name: '资料库', exact: true }).click()
  await ui('source-entry').filter({ hasText: 'plain-log.txt' }).waitFor()
  assert.equal(await ui('source-entry').filter({ hasText: 'field-notes.md' }).count(), 0)

  await stop()
  await start()
  await page.reload()
  await searchNav.click()
  await miss('cedarcheckreplacement')
  await openRules()
  await editGlobalRules()
  await dialog.getByRole('button', { name: '移除规则 field-notes.md', exact: true }).click()
  await expectRulePreview(/恢复 1 个/)
  await dialog.getByRole('button', { name: '保存', exact: true }).click()
  await dialog.waitFor({ state: 'hidden' })
  const pdfSwitch = page.getByRole('switch', { name: 'PDF', exact: true })
  await pdfSwitch.click()
  await eventually(async () => assert.equal(await pdfSwitch.isChecked(), false), '关闭 PDF 开关未保存')
  await searchNav.click()
  await miss('pdfindextoken')
  await eventually(() => hit('cedarcheckreplacement', 'field-notes.md', /正文/), '删除规则后文档未恢复')
  await openRules()
  await pdfSwitch.click()
  await eventually(async () => assert.equal(await pdfSwitch.isChecked(), true), '开启 PDF 开关未保存')
  await searchNav.click()
  await eventually(() => hit('pdfindextoken', 'reference.pdf', /正文/), '重新开启 PDF 后正文未恢复')
  console.log('通过：排除预览、取消、保存、搜索与资料页隐藏、旧 ID 无法阅读、规则跨重启及 PDF 开关')

  await openRules()
  const sheetSwitch = page.getByRole('switch', { name: '表格', exact: true })
  await sheetSwitch.click()
  await eventually(async () => assert.equal(await sheetSwitch.isChecked(), false), '表格开关未关闭')
  await searchNav.click()
  await miss('sheetindextoken')
  await miss('csvindextoken')
  await openRules()
  await sheetSwitch.click()
  await eventually(async () => assert.equal(await sheetSwitch.isChecked(), true), '表格开关未恢复')
  await searchNav.click()
  await eventually(() => hit('sheetindextoken', 'ledger.xlsx', /正文/), '重新启用表格后未恢复索引')
  console.log('通过：表格开关同时管理 XLSX 与 CSV')


  await miss('syntheticvisibilitytoken')
  await openRules()
  await page.getByRole('button', { name: '查看被跳过的文件', exact: true }).click()
  const suspected = page.getByRole('dialog', { name: '疑似密码文件', exact: true })
  await suspected.getByText(/password-example\.txt/).waitFor()
  await suspected.getByRole('button', { name: '关闭', exact: true }).click()
  await editGlobalRules()
  await dialog.getByRole('textbox', { name: '规则', exact: true }).fill('!password-example.txt')
  await dialog.getByRole('button', { name: '添加', exact: true }).click()
  await expectRulePreview(/恢复 1 个/)
  await dialog.getByRole('button', { name: '保存', exact: true }).click()
  await dialog.waitFor({ state: 'hidden' })
  await searchNav.click()
  await eventually(() => hit('syntheticvisibilitytoken', 'password-example.txt', /正文/),
    '疑似密码文件的显式例外未生效')
  console.log('通过：疑似密码文件默认跳过，跳过列表可查看，显式例外恢复检索')

  await indexButton.click()
  await indexTabs.getByRole('button', { name: '高级', exact: true }).click()
  const rebuild = page.getByRole('button', { name: '重建…', exact: true })
  await rebuild.click()
  await page.getByRole('button', { name: '取消', exact: true }).click()
  assert.equal(await ui('maintenance-status').count(), 0, '取消重建后没有任务')
  await page.getByRole('button', { name: '优化', exact: true }).click()
  await eventually(async () => assert.match(await ui('maintenance-status').innerText({ timeout: 1000 }), /优化已完成/),
    '索引优化未完成')
  await rebuild.click()
  await page.getByRole('button', { name: '确认重建', exact: true }).click()
  await eventually(async () => assert.match(await ui('maintenance-status').innerText({ timeout: 1000 }), /重建已完成/),
    '索引重建未完成')
  await searchNav.click()
  await hit('pdfindextoken', 'reference.pdf', /正文/)
  assert.equal(await readFile(note, 'utf8'), '# 样本笔记\n\ncedarcheckreplacement\n')
  console.log('通过：高级页可取消重建，优化和确认重建均实际完成，重新搜索成功，原件保留')


  const sources = navigation.getByRole('button', { name: '资料库', exact: true })
  const find = navigation.getByRole('button', { name: '找资料', exact: true })
  await sources.click()
  await ui('source-entry').filter({ hasText: 'nested' }).click()
  await ui('source-entry').filter({ hasText: 'shared.txt' }).waitFor()
  await find.click()
  await hit('sharedindextoken', 'shared.txt', /正文/)
  const indexedShared = await fetch(base + '/api/v1/search', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ query: 'sharedindextoken' }),
  }).then((response) => response.json())
  const sharedId = indexedShared.hits[0].id
  await writeFile(join(root, '.gitignore'), 'nested/shared.txt\n')
  await delay(2200)
  await hit('sharedindextoken', 'shared.txt', /正文/)
  execFileSync('git', ['init', '-q', root])
  await eventually(() => miss('sharedindextoken'), 'Git 仓库中的规则应撤销已有索引')
  assert.equal((await fetch(base + '/api/v1/documents/' + sharedId + '/read')).status, 404)
  await sources.click()
  await ui('source-entry').filter({ hasText: 'nested' }).click()
  await ui('source-entry').filter({ hasText: 'scoped-child.csv' }).waitFor()
  assert.equal(await ui('source-entry').filter({ hasText: 'shared.txt' }).count(), 0)
  await writeFile(join(root, '.gitignore'), '')
  await find.click()
  await eventually(() => hit('sharedindextoken', 'shared.txt', /正文/), '清空 Git 规则后应恢复索引')
  await writeFile(join(child, '.ignore'), 'shared.txt\n')
  await eventually(() => miss('sharedindextoken'), '子目录 .ignore 应排除文档')
  await writeFile(join(child, '.ignore'), 'shared.txt\n!shared.txt\n')
  await eventually(() => hit('sharedindextoken', 'shared.txt', /正文/), '子目录例外应恢复文档')
  console.log('通过：.gitignore 仅在仓库内生效，搜索、旧阅读链接及资料列表同步，嵌套 .ignore 例外恢复索引')
  await sources.click()
  await ui('add-root-open').click()
  await ui('root-path').fill(child)
  await ui('add-root').click()
  await ui('manage-roots').click()
  const close = page.getByRole('button', { name: '关闭', exact: true })
  const removeParent = page.getByRole('button', { name: `移除 ${root}`, exact: true })
  await page.getByRole('button', { name: `移除 ${child}`, exact: true }).waitFor()
  await close.click()
  await writeFile(join(child, '.ignore'), '')
  await writeFile(join(root, '.ignore'), 'nested/shared.txt\n')
  const roots = await fetch(base + '/api/v1/roots').then((response) => response.json())
  await find.click()
  await search('scopeindextoken')
  await ui('search-result').filter({ hasText: 'scoped-parent.md' }).waitFor()
  await ui('search-result').filter({ hasText: 'scoped-child.csv' }).waitFor()
  const childId = roots.find((entry) => entry.path === child).id
  await chooseOption(page, ui('search-root-filter'), child)
  await eventually(async () => {
    assert.equal(await ui('search-result').count(), 1)
    assert.match(await ui('search-result').first().innerText(), /scoped-child/)
  }, '资料夹范围未按有效关联过滤')
  await chooseOption(page, ui('search-type-filter'), 'Markdown 与纯文本')
  await ui('search-empty').waitFor()
  await chooseOption(page, ui('search-type-filter'), '表格')
  await ui('search-result').filter({ hasText: 'scoped-child.csv' }).waitFor()
  await chooseOption(page, ui('search-root-filter'), '全部资料夹')
  await chooseOption(page, ui('search-type-filter'), '全部类型')
  console.log('通过：资料夹和文件类型筛选可组合，重叠来源不产生重复结果')

  const parentId = roots.find((entry) => entry.path === root).id
  await eventually(async () => {
    const listing = await fetch(base + '/api/v1/roots/' + parentId + '/entries?path=nested').then((response) => response.json())
    assert.ok(!listing.entries.some((entry) => entry.name === 'shared.txt'))
  }, '父来源的列表应遵守父来源规则')
  await find.click()
  await hit('sharedindextoken', 'shared.txt', /正文/)
  await writeFile(join(root, '.ignore'), '')
  console.log('通过：父来源规则生效时，重叠来源仍保留共享文档')
  await sources.click()
  await ui('manage-roots').click()
  await removeParent.click()
  await removeParent.waitFor({ state: 'hidden' })
  await close.click()
  await find.click()
  await miss('cedarcheckreplacement')
  await hit('sharedindextoken', 'shared.txt', /正文/)
  await sources.click()
  await ui('manage-roots').click()
  const removeChild = page.getByRole('button', { name: `移除 ${child}`, exact: true })
  await removeChild.click()
  await removeChild.waitFor({ state: 'hidden' })
  const removedScope = await fetch(base + '/api/v1/search', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ query: 'scopeindextoken', root_id: childId }),
  })
  assert.equal(removedScope.status, 200)
  assert.deepEqual((await removedScope.json()).hits, [])

  await close.click()
  await find.click()
  await miss('sharedindextoken')
  assert.equal(await readFile(join(child, 'shared.txt'), 'utf8'), 'sharedindextoken\n')
  console.log('通过：可进入子目录，移除来源只撤销该来源的索引范围，重叠来源仍有效，原件保留')
  const notes = navigation.getByRole('button', { name: '笔记', exact: true })
  await notes.click()
  await ui('notes-new-body').fill('新建笔记 noteoriginalmarker #项目/测试')
  await ui('notes-create').click()
  const noteCard = ui('note-card').filter({ hasText: 'noteoriginalmarker' })
  await noteCard.waitFor()
  const noteApi = base + '/api/v1/notes'
  const [createdNote] = await fetch(noteApi).then((response) => response.json())
  assert.deepEqual(createdNote.tags, ['项目/测试'])
  assert.match(await readFile(createdNote.path, 'utf8'), /note_id:.*\n/)
  assert.match(await readFile(createdNote.path, 'utf8'), /noteoriginalmarker/)

  await noteCard.getByTestId('note-edit').click()
  await ui('note-body').fill('窗口一草稿 notedraftmarker')
  const otherSave = await fetch(noteApi + '/' + createdNote.id, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ body: '窗口二保存 noteupdatedmarker #项目/测试', version: createdNote.version }),
  })
  assert.ok(otherSave.ok)
  const updatedNote = await otherSave.json()
  assert.equal(updatedNote.path, createdNote.path)
  await ui('note-save').click()
  await page.getByRole('alert').filter({ hasText: /冲突|已被.*修改|已更新|较新的版本/ }).waitFor()
  assert.equal(await ui('note-body').inputValue(), '窗口一草稿 notedraftmarker')
  assert.match(await readFile(createdNote.path, 'utf8'), /noteupdatedmarker/)

  await stop()
  await start()
  await page.reload()
  await notes.click()
  await ui('note-body').waitFor()
  assert.equal(await ui('note-body').inputValue(), '窗口一草稿 notedraftmarker')
  await page.getByRole('button', { name: '取消', exact: true }).click()
  await ui('note-card').filter({ hasText: 'noteupdatedmarker' }).waitFor()
  await find.click()
  await eventually(() => hit('noteupdatedmarker', updatedNote.path.split('/').at(-1), /正文/), '保存的笔记未进入全局搜索')
  await miss('notedraftmarker')
  console.log('通过：笔记以 Markdown 持久化，标签可读，冲突保留草稿且不覆写新版本，重启后仍可阅读')
  async function createFixture(endpoint, data, method = 'POST') {
    const response = await fetch(base + endpoint, {
      method,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(data),
    })
    assert.ok(response.ok, endpoint + ' 应接受有效测试数据')
    return response.json()
  }

  const libraryNeedle = 'libraryscopemarker'
  await writeFile(join(child, 'library-file.md'), '# 库内文件\n' + libraryNeedle)
  const libraryParent = await createFixture('/api/v1/roots', { path: root })
  const libraryChild = await createFixture('/api/v1/roots', { path: child })
  const taggedBoth = await createFixture('/api/v1/notes', { body: libraryNeedle + ' 双标签 #阶段四/甲 #阶段四/乙' })
  const taggedEither = await createFixture('/api/v1/notes', { body: libraryNeedle + ' 额外规则 #阶段四/丙' })
  const partialTag = await createFixture('/api/v1/notes', { body: libraryNeedle + ' 单一标签 #阶段四/甲' })
  const basename = (path) => path.split('/').at(-1)
  await eventually(() => hit(libraryNeedle, basename(taggedBoth.path), /正文/), '库测试笔记须已入索引')
  await eventually(() => hit(libraryNeedle, basename(taggedEither.path), /正文/), '另一组标签测试笔记须已入索引')
  await eventually(() => hit(libraryNeedle, basename(partialTag.path), /正文/), '用于排除的笔记须在全局索引中')
  await eventually(() => hit(libraryNeedle, 'library-file.md', /正文/), '重叠来源文件须已入索引')
  await sources.click()
  await page.getByRole('button', { name: '库', exact: true }).click()
  await ui('library-create-open').click()
  await ui('library-title').fill('阶段四验收库')
  await ui('library-slug').fill('stage-four')
  await ui('library-save').click()
  await ui('library-settings').click()
  await page.getByRole('checkbox', { name: root, exact: true }).check()
  await page.getByRole('checkbox', { name: child, exact: true }).check()
  await ui('library-add-tag-group').click()
  await ui('library-tag-group').last().fill('阶段四/甲,阶段四/乙')
  await ui('library-add-tag-group').click()
  await ui('library-tag-group').last().fill('阶段四/丙')
  await ui('library-save').click()
  await ui('library-entry').filter({ hasText: 'library-file.md' }).waitFor()
  assert.equal(await ui('library-entry').filter({ hasText: 'library-file.md' }).count(), 1)
  await ui('library-search').click()
  await search(libraryNeedle)
  await eventually(async () => {
    const libraryHits = ui('search-result')
    assert.equal(await libraryHits.count(), 3)
    for (const title of ['library-file.md', basename(taggedBoth.path), basename(taggedEither.path)]) {
      assert.equal(await libraryHits.filter({ hasText: title }).count(), 1)
    }
    assert.equal(await libraryHits.filter({ hasText: basename(partialTag.path) }).count(), 0)
  }, '库级搜索未按资料夹与标签组筛选去重')

  await createFixture('/api/v1/notes/' + taggedBoth.id, {
    body: libraryNeedle + ' 去掉乙标签 #阶段四/甲',
    version: taggedBoth.version,
  }, 'PUT')
  await eventually(async () => {
    await search(libraryNeedle)
    assert.equal(await ui('search-result').count(), 2)
    assert.equal(await ui('search-result').filter({ hasText: basename(taggedBoth.path) }).count(), 0)
  }, '修改笔记标签后仍出现在旧的库范围内')
  await stop()
  await start()
  await page.reload()
  await sources.click()
  await page.getByRole('button', { name: '库', exact: true }).click()
  await page.getByRole('button', { name: /阶段四验收库/ }).click()
  await ui('library-search').click()
  await search(libraryNeedle)
  await eventually(async () => assert.equal(await ui('search-result').count(), 2),
    '重启后库范围或标签规则未恢复')
  assert.equal(await readFile(join(child, 'library-file.md'), 'utf8'), '# 库内文件\n' + libraryNeedle)
  const libraries = await fetch(base + '/api/v1/libraries').then((response) => response.json())
  assert.deepEqual([...libraries[0].root_ids].sort(), [libraryParent.id, libraryChild.id].sort())
  console.log('通过：建库、目录与标签来源、AND/OR、重叠去重、标签变动和重启持久化')
  const agentBase = base + '/api/v1/agent'
  const accessSettings = await fetch(agentBase + '/settings').then((response) => response.json())
  assert.equal(accessSettings.enabled, false)
  const agentSearch = (token, options = {}) => fetch(agentBase + '/search', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: 'Bearer ' + token } : {}) },
    body: JSON.stringify({ query: libraryNeedle, ...options }),
  })
  const agentRead = (id, token) => fetch(agentBase + '/read/' + id, {
    headers: { Authorization: 'Bearer ' + token },
  })
  assert.ok([401, 403].includes((await agentSearch()).status), '默认关闭且匿名不可用')
  const libraryId = libraries[0].id
  const globalHits = await createFixture('/api/v1/search', { query: libraryNeedle })
  const outOfScope = globalHits.hits.find(({ title }) => title === basename(partialTag.path))
  assert.ok(outOfScope, '范围外合成笔记须已进入全局索引')
  await ui('shell-footer').getByRole('button', { name: 'Agent 使用', exact: true }).click()
  await ui('agent-library-' + libraryId).check()
  await ui('agent-enabled').check()
  await ui('agent-save').click()
  await eventually(async () => {
    const settings = await fetch(agentBase + '/settings').then((response) => response.json())
    assert.equal(settings.enabled, true)
    assert.deepEqual(settings.library_ids, [libraryId])
  }, 'Agent 授权未保存')
  const tokenPromise = page.waitForResponse((response) =>
    response.url() === agentBase + '/token' && response.request().method() === 'POST')
  await ui('agent-rotate-token').click()
  const firstToken = (await (await tokenPromise).json()).token
  assert.ok(firstToken?.length >= 32)
  const readSettings = await fetch(agentBase + '/settings').then((response) => response.text())
  assert.ok(!readSettings.includes(firstToken))
  const scoped = await agentSearch(firstToken)
  assert.equal(scoped.status, 200)
  const scopedBody = await scoped.text()
  assert.ok(!scopedBody.includes(root), 'Agent 检索不得披露本机绝对路径')
  const { hits: allowed } = JSON.parse(scopedBody)
  assert.equal(allowed.length, 2)
  assert.ok(allowed.some(({ title }) => title === 'library-file.md'))
  assert.ok(allowed.some(({ title }) => title === basename(taggedEither.path)))
  assert.equal((await agentRead(outOfScope.id, firstToken)).status, 404)
  assert.equal((await agentRead(allowed[0].id, firstToken)).status, 200)
  assert.equal((await agentSearch(firstToken, { library_id: 999999 })).status, 403)
  const foreignSave = await fetch(agentBase + '/settings', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', Origin: 'https://example.invalid' },
    body: JSON.stringify({ enabled: false, library_ids: [] }),
  })
  assert.equal(foreignSave.status, 403)

  const rotatedPromise = page.waitForResponse((response) =>
    response.url() === agentBase + '/token' && response.request().method() === 'POST')
  await ui('agent-rotate-token').click()
  const secondToken = (await (await rotatedPromise).json()).token
  assert.notEqual(firstToken, secondToken)
  assert.equal((await agentSearch(firstToken)).status, 401)
  assert.equal((await agentSearch(secondToken)).status, 200)

  await ui('agent-logs').click()
  await ui('agent-log-row').first().waitFor()
  const logs = await fetch(agentBase + '/logs').then((response) => response.text())
  assert.ok(!logs.includes(firstToken) && !logs.includes(secondToken) && !logs.includes(libraryNeedle))
  assert.ok(JSON.parse(logs).some(({ operation, status }) => operation === 'read' && status === 404))
  console.log('通过：Agent 默认关闭、令牌生效与轮换、知识库范围、越权拒绝、跨站写入拒绝和脱敏日志')

  const protectedFile = join(child, 'privacy-fixture.md')
  const privacyQuery = 'privacyfixturemarker'
  const syntheticPassword = 'canaryprivacyvalue'
  const syntheticEmail = 'agent-fixture@example.invalid'
  const beforePassword = privacyQuery + ' '.repeat(178 - privacyQuery.length) + 'password = "'
  const protectedBody = beforePassword + syntheticPassword + '"\n' + syntheticEmail
  await writeFile(protectedFile, protectedBody)
  let publicHit
  await eventually(async () => {
    publicHit = (await createFixture('/api/v1/search', { query: privacyQuery })).hits[0]
    assert.equal(publicHit?.kind, 'body')
  }, '隐私样本未进入全文索引')
  assert.equal(publicHit.title, basename(protectedFile))
  const ownerBody = await fetch(base + '/api/v1/documents/' + publicHit.id + '/read').then((response) => response.json())
  assert.equal(ownerBody.body, protectedBody)
  const agentSnippet = async () => {
    const response = await agentSearch(secondToken, { query: privacyQuery })
    assert.equal(response.status, 200)
    const { hits } = await response.json()
    assert.equal(hits.length, 1)
    return hits[0].snippet
  }
  const agentBody = async () => {
    const response = await agentRead(publicHit.id, secondToken)
    assert.equal(response.status, 200)
    return (await response.json()).body
  }
  const privacyButton = ui('shell-footer').getByRole('button', { name: '隐私数据防护', exact: true })
  const privacyApi = base + '/api/v1/privacy'
  assert.ok((await agentSnippet()).includes('[已隐藏]'), '摘要在截断前识别完整密码')
  const defaultBody = await agentBody()
  assert.ok(defaultBody.includes('[已隐藏]') && !defaultBody.includes(syntheticPassword))
  assert.ok(defaultBody.includes(syntheticEmail), '邮箱默认不遮罩')
  await privacyButton.click()
  await ui('privacy-overview').waitFor()
  await ui('privacy-events').click()
  await ui('privacy-event-row').first().waitFor()
  const eventText = await fetch(privacyApi + '/events').then((response) => response.text())
  assert.ok(JSON.parse(eventText).some(({ operation, hidden_count }) => operation === 'read' && hidden_count > 0))
  assert.ok(!eventText.includes(syntheticPassword) && !eventText.includes(syntheticEmail))
  await ui('privacy-app').click()
  await ui('privacy-settings').click()
  await ui('privacy-type-email').check()
  const savePrivacy = async () => {
    const saved = page.waitForResponse((response) =>
      response.url() === privacyApi + '/settings' && response.request().method() === 'PUT')
    await ui('privacy-save').click()
    assert.equal((await saved).status(), 200)
  }
  await savePrivacy()
  assert.ok(!(await agentBody()).includes(syntheticEmail))
  await ui('privacy-exempt-' + libraryChild.id).check()
  await savePrivacy()
  assert.equal(await agentBody(), protectedBody)
  await ui('privacy-exempt-' + libraryChild.id).uncheck()
  await savePrivacy()
  await ui('privacy-enabled').uncheck()
  await savePrivacy()
  assert.equal(await agentBody(), protectedBody, '关闭自动隐藏后返回原文')
  await ui('privacy-enabled').check()
  await savePrivacy()
  await stop()
  await start()
  await page.reload()
  const restartedBody = await agentBody()
  assert.ok(!restartedBody.includes(syntheticPassword) && !restartedBody.includes(syntheticEmail))
  const restartedEvents = await fetch(privacyApi + '/events').then((response) => response.json())
  assert.ok(JSON.parse(eventText).every(({ id }) => restartedEvents.some((event) => event.id === id)))
  assert.deepEqual(await readFile(protectedFile, 'utf8'), protectedBody)
  console.log('通过：隐私四页签、截断前遮罩、邮箱选项、目录例外、无原文事件及重启持久化')

  const clientScript = join(project, 'tools/linkly.mjs')
  const clientEnv = { ...process.env, LINKLY_PORT: port, LINKLY_AGENT_TOKEN: secondToken }
  const cli = (args, input) => spawnSync(process.execPath, [clientScript, ...args], {
    env: clientEnv, encoding: 'utf8', timeout: 8000,
    input: input === undefined ? undefined : JSON.stringify(input),
  })
  function cliValue(args, input) {
    const result = cli([...args, '--json'], input)
    assert.equal(result.status, 0, result.stderr || result.error?.message)
    return JSON.parse(result.stdout)
  }
  const cliHits = cliValue(['search', privacyQuery, '--library-id', String(libraryId)])
  const ocrHits = cliValue(['search', 'lantern', '--type', 'image']).hits
  assert.deepEqual(ocrHits.map(({ title }) => title), ['printed-card.png'])
  assert.match(cliValue(['read', String(ocrHits[0].id)]).body, /OCR LANTERN/i)
  const plainImage = cliValue(['read', String(ocrHits[0].id)])
  assert.equal(plainImage.image, undefined)
  assert.equal(plainImage.image_info.status, 'not_requested')
  assert.equal(plainImage.image_info.width, 760)
  assert.equal(plainImage.image_info.height, 260)
  const visualFixture = await browser.newPage({ viewport: { width: 2000, height: 1200 } })
  await visualFixture.setContent('<body style="background:white;color:black;font:bold 80px Arial">VISUAL REFERENCE</body>')
  const metadataMarker = 'synthetic-camera-location-marker'
  const visualBytes = pngWithText(await visualFixture.screenshot(), metadataMarker)
  const visualPath = join(root, 'visual-preview.png')
  await writeFile(visualPath, visualBytes)
  await visualFixture.setContent('<body style="background:white;color:black;font:bold 80px Arial">SENSITIVE REFERENCE<br>synth@example.com</body>')
  await visualFixture.screenshot({ path: join(root, 'sensitive-preview.png') })
  await visualFixture.setContent('<body style="margin:0;background:#a4d4f4"></body>')
  await visualFixture.screenshot({ path: join(root, 'blank-preview.png') })
  let blankId
  let visualId, sensitiveId
  await eventually(() => {
    visualId = cliValue(['search', 'visual', '--type', 'image']).hits.find(hit => hit.title === 'visual-preview.png')?.id
    sensitiveId = cliValue(['search', 'sensitive', '--type', 'image']).hits.find(hit => hit.title === 'sensitive-preview.png')?.id
    assert.ok(visualId && sensitiveId)
    assert.match(cliValue(['read', String(visualId)]).body, /VISUAL REFERENCE/i)
    assert.match(cliValue(['read', String(sensitiveId)]).body, /\[已隐藏\]/)
  }, '原图与敏感图片须完成 OCR')
  await eventually(() => {
    blankId = cliValue(['search', 'blank-preview', '--type', 'image']).hits[0]?.id
    assert.ok(blankId)
    const blank = cliValue(['read', String(blankId), '--include-image'])
    assert.equal(blank.body.trim(), '')
    assert.equal(blank.image_info.status, 'included')
    assert.ok(blank.image.data)
  }, '无文字图片识别成功后须可返回图片')
  const visualRead = cliValue(['read', String(visualId), '--include-image'])
  assert.equal(visualRead.image_info.status, 'included')
  assert.equal(visualRead.image.mime_type, 'image/png')
  const visualPng = Buffer.from(visualRead.image.data, 'base64')
  const width = visualPng.readUInt32BE(16), height = visualPng.readUInt32BE(20)
  assert.ok(width <= 1568 && height <= 1568 && width * height <= 1_150_000)
  assert.equal(visualRead.image.width, width)
  assert.equal(visualRead.image.height, height)
  assert.ok(!visualPng.includes(Buffer.from(metadataMarker)))
  await visualFixture.setContent('<img id="preview">')
  await visualFixture.locator('#preview').evaluate((img, data) => { img.src = 'data:image/png;base64,' + data }, visualRead.image.data)
  await eventually(async () => {
    assert.deepEqual(await visualFixture.locator('#preview').evaluate(img => [img.naturalWidth, img.naturalHeight]), [width, height])
  }, 'Chrome 须能显示返回的图片')
  await visualFixture.close()
  const laterImage = cliValue(['read', String(visualId), '--offset', '2', '--include-image'])
  assert.equal(laterImage.image, undefined)
  assert.equal(laterImage.image_info.status, 'not_first_page')
  const sensitiveImage = cliValue(['read', String(sensitiveId), '--include-image'])
  assert.equal(sensitiveImage.image, undefined)
  assert.equal(sensitiveImage.image_info.status, 'sensitive')
  await createFixture('/api/v1/index/actions', { action: 'pause' })
  await writeFile(visualPath, pngWithText(visualBytes, 'changed-version'))
  const staleImage = cli(['read', String(visualId), '--include-image', '--json'])
  if (staleImage.status === 0) {
    assert.equal(JSON.parse(staleImage.stdout).image, undefined)
    assert.equal(JSON.parse(staleImage.stdout).image_info.status, 'stale')
  } else assert.match(staleImage.stderr, /CONTENT_UNAVAILABLE/)
  await writeFile(visualPath, visualBytes)
  await createFixture('/api/v1/index/actions', { action: 'resume' })
  await eventually(() => assert.equal(cliValue(['read', String(visualId), '--include-image']).image_info.status, 'included'), '恢复图片后须重新可读')
  console.log('通过：Chrome 显示重编码原图，尺寸与面积受限、元数据移除，后续页、隐私遮罩和过期 OCR 不返回图片')
  const mixedBody = [
    'mixedimagefixture',
    '![样本](../printed-card.png)',
    '正文',
    '~~~',
    '![围栏](../printed-card.png)',
    '~~~',
    '![网页](https://example.invalid/image.png)',
    '``![行内](../printed-card.png)``',
    '    ![缩进](../printed-card.png)',
  ].join('\n')
  await writeFile(join(child, 'image-guide.md'), mixedBody)
  let mixedId
  await eventually(() => {
    const hits = cliValue(['search', 'mixedimagefixture']).hits
    assert.equal(hits.length, 1)
    mixedId = hits[0].id
  }, '图文样本须进入索引')
  const mixedPage = cliValue(['read', String(mixedId), '--offset', '2', '--limit', '1'])
  assert.equal(mixedPage.images.length, 1)
  assert.equal(mixedPage.images[0].line, 2)
  assert.equal(mixedPage.images[0].doc_id, ocrHits[0].id)
  assert.match(mixedPage.images[0].text, /OCR LANTERN/i)
  const mixedNone = cliValue(['read', String(mixedId), '--image-text', 'none'])
  assert.equal(mixedNone.images.length, 1)
  assert.equal(mixedNone.images[0].text ?? null, null)
  assert.equal(cliValue(['read', String(mixedId), '--offset', '5', '--limit', '1']).images?.length ?? 0, 0)
  assert.notEqual(cli(['read', String(mixedId), '--image-text', 'invalid']).status, 0)
  const encodedImageName = '图 例(test).png'
  await writeFile(join(root, encodedImageName), await readFile(join(root, 'printed-card.png')))
  let encodedImageId
  await eventually(() => {
    const hits = cliValue(['search', 'lantern', '--type', 'image']).hits
    encodedImageId = hits.find(({ title }) => title === encodedImageName)?.id
    assert.ok(encodedImageId)
  }, '带空格图片须完成 OCR')
  const encodedGuideBody = [
    'encodedimagefixture',
    '![空格](<../图 例(test).png>)',
    '![编码](../' + encodeURIComponent(encodedImageName).replaceAll('(', '%28').replaceAll(')', '%29') + ')',
    '![转义](../图\\ 例\\(test\\).png)',
    '![非法编码](../bad%GG.png)',
    '![远程](https%3A%2F%2Fexample.invalid%2Fcard.png)',
    '![空字符](../card%00.png)',
    '![标题](../printed-card.png "![伪图片](../printed-card.png)")',
  ].join('\n')
  await writeFile(join(child, 'encoded-image-guide.md'), encodedGuideBody)
  let encodedGuideId
  await eventually(() => {
    encodedGuideId = cliValue(['search', 'encodedimagefixture']).hits[0]?.id
    assert.ok(encodedGuideId)
  }, '编码路径图文样本须进入索引')
  const encodedRead = cliValue(['read', String(encodedGuideId)])
  assert.deepEqual(encodedRead.images.map(({ doc_id, line }) => [doc_id, line]), [
    [encodedImageId, 2], [encodedImageId, 3], [encodedImageId, 4], [ocrHits[0].id, 8],
  ])
  const referenceBody = [
    'referenceimagefixture',
    '![说明][图 片]',
    '![简写][]',
    '![简写]',
    '~~~',
    '[伪定义]: ../printed-card.png',
    '~~~',
    '![忽略][伪定义]',
    '[图   片]: <../图 例(test).png> "说明"',
    '[简写]: ../printed-card.png',
    '[简写]: ../missing.png',
    '[标题]: ../printed-card.png "`"',
    '![标题][标题]',
    '[后续]: ../printed-card.png',
    '![后续][后续]',
    '~~~',
    '    ~~~',
    '![代码内](../printed-card.png)',
    '~~~',
  ].join('\n')
  await writeFile(join(child, 'reference-images.md'), referenceBody)
  let referenceGuideId
  await eventually(() => {
    referenceGuideId = cliValue(['search', 'referenceimagefixture']).hits[0]?.id
    assert.ok(referenceGuideId)
  }, '引用式图片样本须进入索引')
  const referenceRead = cliValue(['read', String(referenceGuideId)])
  assert.deepEqual(referenceRead.images.map(({ doc_id, line }) => [doc_id, line]), [
    [encodedImageId, 2], [ocrHits[0].id, 3], [ocrHits[0].id, 4],
    [ocrHits[0].id, 13], [ocrHits[0].id, 15],
  ])
  assert.equal(Number(cliHits.hits[0].doc_id ?? cliHits.hits[0].id), publicHit.id)
  assert.ok(cliHits.hits[0].snippet.includes('[已隐藏]'))
  const searchMarkdown = cli(['search', privacyQuery])
  assert.equal(searchMarkdown.status, 0, searchMarkdown.stderr)
  assert.match(searchMarkdown.stdout, /privacy-fixture\.md/)
  assert.ok(searchMarkdown.stdout.includes(String(publicHit.id)))
  assert.ok(searchMarkdown.stdout.includes('已隐藏'))
  assert.ok(!searchMarkdown.stdout.includes(syntheticPassword))
  assert.throws(() => JSON.parse(searchMarkdown.stdout))
  assert.notEqual(cli(['search', privacyQuery, '--output-format', 'yaml']).status, 0)
  const cliRead = cliValue(['read', String(publicHit.id)])
  assert.equal(cliRead.body, restartedBody)
  assert.notEqual(cli(['read', String(outOfScope.id)]).status, 0)
  const otherLibrary = await createFixture('/api/v1/libraries', {
    name: 'Agent 未授权验收库', slug: 'agent-private-fixture', root_ids: [libraryChild.id],
  })
  const listed = cliValue(['list-libraries']).libraries
  assert.deepEqual(listed.map(({ id }) => id), [libraryId])
  assert.ok(!JSON.stringify(listed).includes(otherLibrary.slug))
  assert.ok(!JSON.stringify(listed).includes(root))
  const libraryRef = 'local://' + libraryId
  assert.deepEqual(stableResponse(cliValue(['search', privacyQuery, '--library', listed[0].name])), stableResponse(cliHits))
  assert.deepEqual(cliValue(['search', privacyQuery, '--library', libraryRef]).hits.map(({ id, title, kind, snippet }) => ({ id, title, kind, snippet })), cliHits.hits.map(({ id, title, kind, snippet }) => ({ id, title, kind, snippet })))
  assert.notEqual(cli(['search', privacyQuery, '--library', otherLibrary.name]).status, 0)
  assert.notEqual(cli(['search', privacyQuery, '--library', 'local://' + otherLibrary.id]).status, 0)
  assert.notEqual(cli(['search', privacyQuery, '--library', 'local://9007199254740993']).status, 0)
  assert.notEqual(cli(['search', privacyQuery, '--library', 'cloud://fixture/library']).status, 0)
  assert.notEqual(cli(['search', privacyQuery, '--library', libraryRef, '--library-id', String(libraryId)]).status, 0)
  const outlineId = String(cliValue(['search', 'readeroutlinetoken']).hits[0].id)
  const agentOutline = cliValue(['outline', outlineId]).documents[0]
  const sectionLine = outlineBody.split('\n').findIndex((line) => line === '## 第二节') + 1
  assert.deepEqual(agentOutline.headings.map(({ line, title }) => [line, title]), [
    [1, '阅读样本'], [sectionLine, '第二节'],
  ])
  assert.equal(agentOutline.headings.at(-1).end_line, sectionLine + 1)
  assert.notEqual(cli(['outline', String(outOfScope.id)]).status, 0)
  assert.notEqual(cli(['grep', '[', outlineId]).status, 0)
  const grepCount = cliValue(['grep', syntheticPassword, String(publicHit.id), '--mode', 'count'])
  assert.equal(grepCount.total, 0, '已遮罩的密码不会通过正则计数发现')
  const discoveryFolder = join(child, 'wechatArchive', 'history')
  await mkdir(discoveryFolder, { recursive: true })
  await writeFile(join(discoveryFolder, 'collection.md'), 'collectioncanary orbitmarker orbitmarker')
  await writeFile(join(discoveryFolder, 'collection.txt'), 'collectioncanary orbitmarker')
  for (const [name, time] of [['collection.md', 1704067200], ['collection.txt', 1704153600]]) {
    await utimes(join(discoveryFolder, name), time, time)
  }
  const secretFolder = join(temp, 'forbidden-discovery')
  await mkdir(join(secretFolder, 'wechatSecret'), { recursive: true })
  await writeFile(join(secretFolder, 'wechatSecret', 'private.md'), 'collectioncanary ' + 'forbiddenword '.repeat(50))
  await utimes(join(secretFolder, 'wechatSecret', 'private.md'), 1704067200, 1704067200)
  const secretRoot = await createFixture('/api/v1/roots', { path: secretFolder })
  await createFixture('/api/v1/libraries/' + otherLibrary.id, {
    name: otherLibrary.name, slug: otherLibrary.slug, root_ids: [secretRoot.id],
  }, 'PUT')
  await eventually(async () => {
    const { hits } = await createFixture('/api/v1/search', { query: 'collectioncanary' })
    assert.equal(hits.length, 3)
  }, '授权与未授权的三个集合样本须均已索引')
  const collectionSearch = ['search', 'collectioncanary', '--library', libraryRef]
  const collectionTitles = args => cliValue([...collectionSearch, ...args]).hits.map(({ title }) => title)
  const ranked = cliValue(collectionSearch).hits
  assert.deepEqual(ranked.map(({ title }) => title).sort(), ['collection.md', 'collection.txt'])
  assert.ok(ranked[0].relevance >= ranked[1].relevance, '默认搜索应按实际相关度排序')
  assert.deepEqual(collectionTitles(['--limit', '1']), [ranked[0].title])
  assert.deepEqual(collectionTitles(['--type', 'txt', '--limit', '1']), ['collection.txt'])
  assert.deepEqual(collectionTitles(['--time-sort', 'newest', '--limit', '1']), ['collection.txt'])
  assert.deepEqual(collectionTitles(['--time-sort', 'oldest']), ['collection.md', 'collection.txt'])
  assert.deepEqual(collectionTitles([
    '--modified-after', '2024-01-01', '--modified-before', '2024-01-01T08:00:00+08:00',
    '--time-sort', 'newest', '--limit', '1',
  ]), ['collection.md'])
  assert.notEqual(cli([...collectionSearch, '--modified-after', '2024-02-30']).status, 0)
  assert.notEqual(cli([...collectionSearch, '--modified-after', '2024-01-02', '--modified-before', '2024-01-01']).status, 0)
  assert.deepEqual(collectionTitles(['--type', 'md,txt', '--format', 'pdf']), [])
  assert.notEqual(cli([...collectionSearch, '--limit', '0']).status, 0)
  assert.notEqual(cli([...collectionSearch, '--limit', '51']).status, 0)
  assert.notEqual(cli([...collectionSearch, '--type', 'unknown-type']).status, 0)
  const paths = cliValue(['find-paths', '--patterns', 'WECHAT', '--library-id', String(libraryId)])
  assert.deepEqual(stableResponse(cliValue(['find-paths', '--patterns', 'WECHAT', '--library', libraryRef])), stableResponse(paths))
  assert.equal(paths.total_files, 2)
  assert.equal(paths.directories.length, 1)
  const foundFolder = paths.directories[0]
  assert.equal(foundFolder.path, 'wechatArchive')
  assert.deepEqual(collectionTitles(['--path-glob', foundFolder.path_glob]).sort(), ['collection.md', 'collection.txt'])
  assert.deepEqual(collectionTitles(['--path-glob', 'wechatArchive*collectio?.txt']), ['collection.txt'])
  assert.deepEqual(collectionTitles(['--path-glob', 'WechatArchive']), [])
  assert.deepEqual(collectionTitles(['--path-glob', 'wechatSecret']), [])
  const listingBase = [
    'list', '--scope', 'library', '--library-id', String(libraryId),
    '--root-id', String(foundFolder.root_id), '--path', foundFolder.path,
  ]
  const listingArgs = [...listingBase, '--output-format', 'json']
  const renderedListing = cli([...listingBase, '--sort', 'name'])
  assert.equal(renderedListing.status, 0, renderedListing.stderr)
  assert.match(renderedListing.stdout, /collection\.md/)
  assert.throws(() => JSON.parse(renderedListing.stdout))
  const firstDocument = cliValue([...listingArgs, '--limit', '1'])
  assert.deepEqual(stableResponse(cliValue([
    'list', '--scope', 'library', '--library', listed[0].name, ...listingArgs.slice(5), '--limit', '1',
  ])), stableResponse(firstDocument))
  assert.equal(firstDocument.total, 2)
  assert.equal(firstDocument.has_more, true)
  const secondDocument = cliValue([...listingArgs, '--limit', '1', '--offset', '1'])
  assert.equal(secondDocument.has_more, false)
  const entryNames = [firstDocument.items[0], secondDocument.items[0]].map(({ title }) => title).sort()
  assert.deepEqual(entryNames, ['collection.md', 'collection.txt'])
  assert.equal(firstDocument.items[0].title, 'collection.txt', '默认按修改时间倒序分页')
  assert.equal(secondDocument.items[0].title, 'collection.md')
  assert.deepEqual(cliValue([...listingArgs, '--type', 'md,txt', '--sort', 'oldest']).items.map(({ title }) => title),
    ['collection.md', 'collection.txt'])
  const markdownOnly = cliValue([...listingArgs, '--type', 'md'])
  assert.equal(markdownOnly.total, 1)
  assert.deepEqual(markdownOnly.items.map(({ title }) => title), ['collection.md'])
  assert.equal(markdownOnly.items[0].doc_type, 'md')
  assert.equal(markdownOnly.items[0].snippet, null)
  const listedMd = markdownOnly.items[0]
  assert.equal(listedMd.word_count, 3)
  assert.equal(listedMd.char_count, 'collectioncanary orbitmarker orbitmarker'.length)
  assert.equal(listedMd.total_lines, 1)
  assert.equal(listedMd.has_outline, false)
  assert.equal(listedMd.modified_at, 1704067200000)
  assert.equal(listedMd.skip_reason, null)
  assert.equal(listedMd.keywords[0], 'orbitmarker')
  const snippets = cliValue([...listingArgs, '--snippet', '--type', 'md'])
  assert.equal(snippets.items[0].snippet, 'collectioncanary orbitmarker orbitmarker')
  assert.notEqual(cli([...listingArgs, '--snippet', '--limit', '51']).status, 0)
  assert.notEqual(cli([...listingArgs, '--type', 'unknown-type']).status, 0)
  const dateArgs = ['--modified-after', '2024-01-01', '--modified-before', '2024-01-01T08:00:00+08:00']
  const dateListing = cliValue([...listingArgs, ...dateArgs, '--limit', '1'])
  assert.equal(dateListing.total, 1)
  assert.equal(dateListing.has_more, false)
  assert.deepEqual(dateListing.items.map(({ title }) => title), ['collection.md'])
  assert.notEqual(cli([...listingArgs, '--modified-after', '2024-02-30']).status, 0)
  assert.notEqual(cli([...listingArgs, '--modified-after', '2024-01-02', '--modified-before', '2024-01-01']).status, 0)
  assert.ok(!JSON.stringify([paths, firstDocument, secondDocument]).includes(temp))
  assert.notEqual(cli(['explore', '--library-id', String(otherLibrary.id)]).status, 0)
  assert.notEqual(cli([...listingArgs, '--path', '../forbidden-discovery']).status, 0)
  const guideDir = join(child, 'guidefixture')
  await mkdir(join(guideDir, 'nested'), { recursive: true })
  await writeFile(join(guideDir, 'README.md'), '# 指南\nguidepointerfixture')
  await writeFile(join(guideDir, 'nested', 'README.md'), '# 子目录\nnestedpointerfixture')
  await writeFile(join(guideDir, 'broken.txt'), Buffer.from([0xff, 0xfe, 0xfd]))
  await eventually(async () => {
    const { hits } = await createFixture('/api/v1/search', { query: 'guidepointerfixture' })
    assert.equal(hits[0]?.kind, 'body')
  }, 'README 样本必须已完成索引')
  const guideArgs = [...listingArgs.slice(0, -4), '--path', 'guidefixture', '--output-format', 'json']
  const guide = cliValue(guideArgs)
  assert.equal(guide.readme.title, 'README.md')
  const directReadme = cliValue(['read', String(guide.readme.doc_id)])
  assert.ok(directReadme.body.includes('guidepointerfixture'))
  assert.equal(guide.items.find(({ doc_id }) => doc_id === guide.readme.doc_id).has_outline, true)
  const guideTxt = cliValue([...guideArgs, '--type', 'txt', '--limit', '1'])
  assert.equal(guideTxt.readme.doc_id, guide.readme.doc_id)
  assert.ok(guideTxt.items[0].skip_reason)
  assert.equal(guideTxt.items[0].total_lines, null)
  const parentGuide = cliValue([
    'list', '--scope', 'library', '--library-id', String(libraryId),
    '--root-id', String(libraryParent.id), '--path', guideDir.slice(root.length + 1),
    '--output-format', 'json',
  ])
  assert.equal(parentGuide.readme.doc_id, guide.readme.doc_id)
  assert.equal(cliValue([...listingArgs]).readme ?? null, null)
  const privateDirectory = join(child, 'fixture-contact@example.invalid')
  await mkdir(privateDirectory)
  await writeFile(join(privateDirectory, 'private-directory-sample.md'),
    'collectionprivacycanary\n' + ('password = "' + syntheticPassword + '"\n').repeat(50))
  await eventually(async () => {
    const { hits } = await createFixture('/api/v1/search', { query: 'collectionprivacycanary' })
    assert.equal(hits.length, 1)
  }, '敏感路径样本须已进入索引')
  const maskedPaths = cliValue(['find-paths', '--patterns', 'fixture-contact@example.invalid'])
  assert.deepEqual(cliValue(['search', 'collectionprivacycanary', '--path-glob', 'fixture-contact']).hits, [])
  assert.equal(cliValue(['search', 'collectionprivacycanary']).hits.length, 1)
  assert.equal(maskedPaths.total_files, 0)
  assert.equal(maskedPaths.directories.length, 0)
  const literalFolder = join(child, 'bracket[fixture]')
  const similarFolder = join(child, 'notbracket[fixture]')
  await mkdir(literalFolder)
  await mkdir(similarFolder)
  await writeFile(join(literalFolder, 'literal.md'), 'literalpathfixture | <fixture>')
  await writeFile(join(similarFolder, 'similar.md'), 'literalpathfixture')
  await eventually(() => {
    assert.equal(cliValue(['search', 'literalpathfixture']).hits.length, 2)
  }, '字面路径样本须已进入索引')
  const literalPath = cliValue(['find-paths', '--patterns', 'bracket']).directories
    .find(({ path }) => path === 'bracket[fixture]')
  assert.deepEqual(cliValue(['search', 'literalpathfixture', '--path-glob', literalPath.path_glob])
    .hits.map(({ title }) => title), ['literal.md'])
  const longLine = '文'.repeat(16_031) + '\n'
  const pagedFixture = [
    'agentpagefixture',
    '-----BEGIN PRIVATE KEY-----',
    'synthetic-private-key-body',
    '-----END PRIVATE KEY-----',
    '遮罩后的第五行',
    longLine.trimEnd(),
    '最后一行',
  ].join('\n')
  await writeFile(join(child, 'agent-pages.txt'), pagedFixture)
  let pagedDocId
  await eventually(() => {
    const { hits } = cliValue(['search', 'agentpagefixture'])
    assert.equal(hits.length, 1)
    pagedDocId = String(hits[0].doc_id ?? hits[0].id)
  }, '分页样本未进入授权索引')
  const firstPage = cliValue(['read', pagedDocId, '--offset', '1', '--limit', '4'])
  assert.equal(firstPage.page.total_lines, 7)
  assert.equal(firstPage.page.next_offset, 5)
  assert.ok(firstPage.body.includes('[已隐藏]'))
  assert.ok(!firstPage.body.includes('synthetic-private-key-body'))
  assert.equal((firstPage.body.match(/\n/g) ?? []).length, 4)
  const middlePage = cliValue(['read', pagedDocId, '--offset', '5', '--limit', '1'])
  assert.equal(middlePage.body, '遮罩后的第五行\n')
  assert.equal(middlePage.page.next_offset, 6)
  const oversizedPage = cliValue(['read', pagedDocId, '--offset', '6', '--limit', '1'])
  assert.equal(oversizedPage.body, '文'.repeat(16_000))
  assert.equal(oversizedPage.page.next_offset, 6)
  assert.equal(oversizedPage.page.next_column, 16_001)
  assert.notEqual(cli(['read', pagedDocId, '--limit', '501']).status, 0)
  assert.notEqual(cli(['read', String(outOfScope.id), '--offset', '1']).status, 0)
  const noteContent = [
    'agentnotecase 原始笔记，**加粗**，~~删除线~~',
    '',
    '- 无序列表',
    '- 跟踪 \\#114，保留 \\*符号\\*、foo_bar_baz 与 1 < 2 > 0',
    '',
    '1. 有序列表',
  ].join('\n')
  const createNote = { mode: 'create', content: noteContent, tags: ['阶段四/丙', 'ParityTag'] }
  assert.notEqual(cli(['note-save'], createNote).status, 0, '写入默认关闭')
  const readOnlyNotes = cliValue(['list', '--scope', 'notes'])
  assert.ok(readOnlyNotes.items.length > 0)
  assert.ok(readOnlyNotes.items.every(({ note_id, version }) => note_id == null && version == null))
  await ui('shell-footer').getByRole('button', { name: 'Agent 使用', exact: true }).click()
  await ui('agent-notes-write').check()
  await ui('agent-save').click()
  await eventually(async () => {
    const value = await fetch(agentBase + '/settings').then((response) => response.json())
    assert.equal(value.notes_write_enabled, true)
  }, '笔记写入授权未保存')
  assert.notEqual(cli(['note-save'], { mode: 'create', content: 'outofscopesyntheticnote' }).status, 0)
  for (const markup of ['*斜体*', '前*斜体*后', '_斜体_', '- > 引用', '标题\n===', '[引用][ref]\n\n[ref]: https://example.invalid', '    代码']) {
    const rejected = cli(['note-save'], { mode: 'create', content: markup, tags: ['阶段四/丙'] })
    assert.notEqual(rejected.status, 0)
    assert.match(rejected.stderr, /NOTE_INVALID_INPUT/)
  }
  await createFixture('/api/v1/index/actions', { action: 'pause' })
  await createFixture('/api/v1/notes', { body: 'ungranted pending fixture #ParityTag' })
  const noteResult = cliValue(['note-save'], createNote)
  assert.ok(noteResult.note_id && noteResult.version)
  assert.ok(noteResult.content.includes('#阶段四/丙'))
  assert.ok(noteResult.content.startsWith(noteContent))
  assert.ok(!JSON.stringify(noteResult).includes(temp))
  const beforeIndex = cliValue(['list', '--scope', 'notes', '--library-id', String(libraryId), '--tags', 'paritytag'])
  assert.equal(beforeIndex.total, 1)
  assert.equal(beforeIndex.items[0].doc_id, null)
  assert.equal(beforeIndex.items[0].indexed, false)
  assert.equal(beforeIndex.items[0].note_id, noteResult.note_id)
  assert.ok(beforeIndex.items[0].snippet.startsWith(noteContent))
  assert.equal(cliValue(['search', 'agentnotecase']).hits.length, 0)
  await createFixture('/api/v1/index/actions', { action: 'resume' })
  let noteDocId
  await eventually(async () => {
    const hits = cliValue(['search', 'agentnotecase']).hits
    assert.equal(hits.length, 1)
    noteDocId = String(hits[0].doc_id ?? hits[0].id)
  }, '新建笔记未进入授权范围')
  const taggedNotes = cliValue(['list', '--scope', 'notes', '--tags', '#PARITYTAG,阶段四/丙'])
  assert.equal(taggedNotes.total, 1)
  assert.equal(String(taggedNotes.items[0].doc_id), noteDocId)
  assert.equal(taggedNotes.items[0].indexed, true)
  assert.deepEqual(taggedNotes.items[0].tags.toSorted(), ['paritytag', '阶段四/丙'].sort())
  assert.equal(taggedNotes.items[0].note_id, noteResult.note_id)
  assert.equal(taggedNotes.items[0].version, noteResult.version)
  assert.ok(taggedNotes.available_tags.includes('paritytag'))
  assert.ok(taggedNotes.available_tags.indexOf('阶段四/丙') < taggedNotes.available_tags.indexOf('paritytag'))
  const noteSearch = cliValue([
    'search', 'agentnotecase', '--scope', 'notes', '--tags', '#PARITYTAG,阶段四/丙',
    '--library', 'local://' + otherLibrary.id, '--path-glob', '/not-present/',
  ])
  assert.deepEqual(noteSearch.hits.map(({ id }) => String(id)), [noteDocId])
  assert.equal(cliValue(['search', 'agentnotecase', '--scope', 'notes', '--tags', 'paritytag,absent']).hits.length, 0)
  assert.deepEqual(cliValue(['search', libraryNeedle, '--scope', 'notes']).hits
    .map(({ title }) => title), [basename(taggedEither.path)])
  assert.equal(cliValue(['search', libraryNeedle, '--scope', 'annotations']).hits.length, 0)
  assert.notEqual(cli(['search', libraryNeedle, '--scope', 'unknown']).status, 0)
  assert.notEqual(cli(['search', libraryNeedle, '--scope', 'notes', '--library', 'cloud://fixture/library']).status, 0)
  const mcp = spawn(process.execPath, [clientScript, 'mcp'], {
    env: clientEnv, stdio: ['pipe', 'pipe', 'inherit'],
  })
  const closed = new Promise((resolveClose) => mcp.once('close', resolveClose))
  const mcpLines = createInterface({ input: mcp.stdout })[Symbol.asyncIterator]()
  let requestId = 0
  const notifyMcp = (method, params) => mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, params }) + '\n')
  async function rpc(method, params) {
    const id = ++requestId
    mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
    const timer = new AbortController()
    try {
      const line = await Promise.race([
        mcpLines.next(),
        delay(8000, undefined, { signal: timer.signal }).then(() => { throw new Error('MCP 请求超时') }),
      ])
      assert.equal(line.done, false)
      const response = JSON.parse(line.value)
      assert.equal(response.id, id)
      assert.ok(!response.error, JSON.stringify(response.error))
      return response.result
    } finally {
      timer.abort()
    }
  }
  const callMcp = (name, args) => rpc('tools/call', { name, arguments: args })
  try {
    const initialization = await rpc('initialize', {
      protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'linkly-verify', version: '1' },
    })
    assert.equal(initialization.protocolVersion, '2025-06-18')
    notifyMcp('notifications/initialized')
    const { tools: definitions } = await rpc('tools/list')
    assert.deepEqual(definitions.map(({ name }) => name).sort(), [
      'explore', 'find_paths', 'grep', 'list', 'list_libraries', 'note_save', 'outline', 'read', 'search',
    ])
    const mcpOverview = await callMcp('explore', { library: listed[0].name })
    assert.ok(mcpOverview.structuredContent.total_files >= 2)
    assert.equal(mcpOverview.structuredContent.formats.reduce((sum, entry) => sum + entry.count, 0),
      mcpOverview.structuredContent.total_files)
    assert.ok(!JSON.stringify(mcpOverview.structuredContent).includes(secretFolder))
    const overview = mcpOverview.structuredContent
    const stats = overview.directories.find(({ root_id, path }) =>
      root_id === foundFolder.root_id && path === 'wechatArchive/history')
    assert.equal(stats.median_word_count, 2.5)
    const orbit = overview.keywords.find(({ term }) => term === 'orbitmarker')
    assert.equal(orbit.count, 3)
    assert.equal(orbit.document_count, 2)
    assert.ok(!overview.keywords.some(({ term }) =>
      term === 'forbiddenword' || term === syntheticPassword || term === '已隐藏'))
    assert.equal(overview.keywords_sampled, false)
    const mcpListing = await callMcp('list', { scope: 'notes', library_id: libraryId })
    assert.equal(String(mcpListing.structuredContent.items[0].doc_id), noteDocId)
    assert.equal(mcpListing.structuredContent.items[0].indexed, true)
    assert.ok(mcpListing.structuredContent.items[0].snippet.startsWith(noteContent))
    assert.deepEqual(JSON.parse(mcpListing.content[0].text), mcpListing.structuredContent)
    const noSnippet = cliValue(['list', '--scope', 'notes', '--no-snippet', '--limit', '51'])
    assert.equal(noSnippet.items[0].snippet, null)
    assert.equal(noSnippet.items[0].version, noteResult.version)
    assert.ok(mcpListing.structuredContent.items.every(({ root_id, path }) => root_id == null && path == null))
    const mcpFiles = await callMcp('list', {
      scope: 'folder', doc_types: ['md', 'txt'], sort: 'name',
    })
    const sortedTitles = mcpFiles.structuredContent.items.map(({ title }) => title)
    assert.ok(sortedTitles.includes('collection.md'))
    assert.ok(sortedTitles.indexOf('collection.md') < sortedTitles.indexOf('collection.txt'))
    assert.ok(!mcpFiles.structuredContent.items.some(({ root_id }) => root_id === secretRoot.id))
    assert.match(mcpFiles.content[0].text, /collection\.txt/)
    assert.throws(() => JSON.parse(mcpFiles.content[0].text))
    const protectedList = await callMcp('list', {
      scope: 'folder', doc_types: ['md'], snippet: true, output_format: 'json',
    })
    const protectedSnippet = protectedList.structuredContent.items.find(({ doc_id }) => doc_id === publicHit.id)?.snippet
    assert.match(protectedSnippet, /\[已隐藏\]/)
    assert.ok([...protectedSnippet].length <= 200)
    assert.ok(!JSON.stringify(protectedList).includes(syntheticPassword))
    assert.ok(!JSON.stringify(protectedList).includes(syntheticEmail))
    assert.deepEqual(JSON.parse(protectedList.content[0].text), protectedList.structuredContent)
    assert.equal((await callMcp('list', { scope: 'notes', doc_types: ['md'] })).isError, true)
    const exactDate = await callMcp('list', {
      scope: 'folder', doc_types: ['md'], modified_after: '2024-01-01', modified_before: '2024-01-01', sort: 'name',
    })
    assert.deepEqual(exactDate.structuredContent.items.map(({ title }) => title), ['collection.md'])
    const guideMcp = await callMcp('list', {
      scope: 'library', library: libraryRef, root_id: foundFolder.root_id, path: 'guidefixture', limit: 1,
    })
    assert.equal(guideMcp.structuredContent.readme.doc_id, guide.readme.doc_id)
    assert.match(guideMcp.content[0].text, /README/)
    assert.ok(!JSON.stringify(guideMcp).includes(temp))
    const noTagMatch = await callMcp('list', { scope: 'notes', tags: ['paritytag', 'differenttag'] })
    assert.equal(noTagMatch.structuredContent.total, 0)
    assert.equal((await callMcp('list', { scope: 'folder', tags: ['paritytag'] })).isError, true)
    assert.equal((await callMcp('list', { scope: 'notes', modified_after: '2024-01-01' })).isError, true)
    const grep = await callMcp('grep', { doc_id: outlineId, pattern: '第二节|结尾正文', limit: 1 })
    assert.equal(grep.structuredContent.total, 2)
    assert.equal(grep.structuredContent.matches[0].line, sectionLine)
    assert.ok(grep.structuredContent.matches[0].context.some(({ line, text }) =>
      line === sectionLine + 1 && text === '结尾正文'))
    assert.equal(grep.structuredContent.next_offset, 1)
    const nextMatch = await callMcp('grep', {
      doc_id: outlineId, pattern: '第二节|结尾正文', offset: grep.structuredContent.next_offset,
    })
    assert.equal(nextMatch.structuredContent.matches[0].line, sectionLine + 1)
    const jump = await callMcp('read', { doc_id: outlineId, offset: sectionLine, limit: 1 })
    assert.equal(jump.structuredContent.body, '## 第二节\n')
    const mcpLibraries = await callMcp('list_libraries', {})
    assert.deepEqual(mcpLibraries.structuredContent.libraries.map(({ id, slug }) => [id, slug]),
      listed.map(({ id, slug }) => [id, slug]))
    const mcpSearch = await callMcp('search', { query: privacyQuery })
    assert.ok(mcpSearch.content[0].text.includes('privacy-fixture.md'))
    assert.throws(() => JSON.parse(mcpSearch.content[0].text))
    const searchJson = await callMcp('search', { query: privacyQuery, output_format: 'json' })
    assert.deepEqual(JSON.parse(searchJson.content[0].text).hits, mcpSearch.structuredContent.hits)
    const literalMarkdown = await callMcp('search', {
      query: 'literalpathfixture', path_glob: literalPath.path_glob, output_format: 'markdown',
    })
    assert.ok(literalMarkdown.content[0].text.includes('\\| &lt;fixture&gt;'))
    const scopedNotes = await callMcp('search', { query: 'agentnotecase', scope: 'notes', tags: ['#PARITYTAG', '阶段四/丙'] })
    assert.deepEqual(scopedNotes.structuredContent.hits.map(({ id }) => String(id)), [noteDocId])
    const defaultScope = await callMcp('search', { query: privacyQuery, scope: 'folder', tags: [] })
    assert.deepEqual(defaultScope.structuredContent.hits, mcpSearch.structuredContent.hits)
    assert.equal(mcpSearch.structuredContent.hits[0].snippet, cliHits.hits[0].snippet)
    const filteredSearch = await callMcp('search', {
      query: 'collectioncanary', library: libraryRef, doc_types: ['txt'], limit: 1,
    })
    assert.deepEqual(filteredSearch.structuredContent.hits.map(({ title }) => title), ['collection.txt'])
    const datedSearch = await callMcp('search', {
      query: 'collectioncanary', modified_after: '2024-01-01', modified_before: '2024-01-02',
      time_sort: 'newest', limit: 2,
    })
    assert.deepEqual(datedSearch.structuredContent.hits.map(({ title }) => title), ['collection.txt', 'collection.md'])
    const pathSearch = await callMcp('search', {
      query: 'collectioncanary', library: libraryRef, path_glob: foundFolder.path_glob, doc_types: ['txt'],
    })
    assert.deepEqual(pathSearch.structuredContent.hits.map(({ title }) => title), ['collection.txt'])
    assert.equal((await callMcp('search', { query: 'collectioncanary', limit: 1.5 })).isError, true)
    const continued = await callMcp('read', {
      doc_id: pagedDocId, offset: oversizedPage.page.next_offset,
      column: oversizedPage.page.next_column,
    })
    assert.equal(oversizedPage.body + continued.structuredContent.body, longLine + '最后一行')
    assert.equal(continued.structuredContent.page.next_offset, null)
    const mcpRead = await callMcp('read', { doc_id: noteDocId })
    const mcpVisual = await callMcp('read', { doc_id: visualId, include_image: true })
    const mcpImageBlocks = mcpVisual.content.filter(block => block.type === 'image')
    assert.equal(mcpImageBlocks.length, 1)
    assert.equal(mcpImageBlocks[0].mimeType, 'image/png')
    assert.equal(mcpVisual.structuredContent.image, undefined)
    assert.equal(mcpVisual.structuredContent.image_info.status, 'included')
    assert.ok(!mcpVisual.content.filter(block => block.type === 'text').some(block => block.text.includes(mcpImageBlocks[0].data)))
    const mcpSensitive = await callMcp('read', { doc_id: sensitiveId, include_image: true })
    assert.equal(mcpSensitive.content.filter(block => block.type === 'image').length, 0)
    console.log('通过：MCP 原图为单独 ImageContent，文字和结构化结果不重复携带图片数据，敏感图不返回')
    const mixedFull = await callMcp('read', { doc_id: mixedId, image_text: 'full' })
    assert.equal(mixedFull.structuredContent.images.length, 1)
    assert.equal(mixedFull.structuredContent.images[0].doc_id, ocrHits[0].id)
    assert.match(mixedFull.structuredContent.images[0].text, /图像识别/)
    const encodedPage = await callMcp('read', { doc_id: encodedGuideId, offset: 3, limit: 1, image_text: 'none' })
    assert.deepEqual(encodedPage.structuredContent.images.map(({ doc_id, line }) => [doc_id, line]), [[encodedImageId, 3]])
    const referencePage = await callMcp('read', { doc_id: referenceGuideId, offset: 2, limit: 1, image_text: 'none' })
    assert.deepEqual(referencePage.structuredContent.images.map(({ doc_id, line }) => [doc_id, line]), [[encodedImageId, 2]])
    assert.equal(mcpRead.structuredContent.note_id, noteResult.note_id)
    assert.equal(mcpRead.structuredContent.note_version, noteResult.version)
    const partialNote = await callMcp('read', { doc_id: noteDocId, offset: 1, limit: 1 })
    assert.equal(partialNote.structuredContent.note_version ?? null, null)
    const edit = {
      mode: 'edit', note_id: taggedNotes.items[0].note_id, base_version: taggedNotes.items[0].version,
      content: 'agentnotesaved 更新笔记 #阶段四/丙',
    }
    const invalidEdit = await callMcp('note_save', { ...edit, content: '*斜体* #阶段四/丙' })
    assert.equal(invalidEdit.isError, true)
    assert.match(JSON.stringify(invalidEdit), /NOTE_INVALID_INPUT/)
    await createFixture('/api/v1/index/actions', { action: 'pause' })
    const edited = await callMcp('note_save', edit)
    assert.notEqual(edited.structuredContent.version, noteResult.version)
    const afterTagRemoval = await callMcp('list', { scope: 'notes', tags: ['paritytag'] })
    assert.equal(afterTagRemoval.structuredContent.total, 0)
    assert.ok(!afterTagRemoval.structuredContent.available_tags.includes('paritytag'))
    const whileReindexing = await callMcp('list', { scope: 'notes', library_id: libraryId, limit: 1 })
    const editedEntry = whileReindexing.structuredContent.items[0]
    assert.equal(editedEntry.note_id, noteResult.note_id)
    assert.equal(editedEntry.doc_id, null)
    assert.equal(editedEntry.indexed, false)
    assert.equal(editedEntry.snippet, edit.content)
    const stale = await callMcp('note_save', { ...edit, content: 'stalecontent #阶段四/丙' })
    assert.equal(stale.isError, true)
    assert.match(JSON.stringify(stale), /NOTE_VERSION_CONFLICT/)
    assert.ok(JSON.stringify(stale).includes(edited.structuredContent.version))
    const ownerNote = await fetch(base + '/api/v1/notes/' + noteResult.note_id).then((response) => response.json())
    assert.equal(ownerNote.body, edit.content)
    await createFixture('/api/v1/index/actions', { action: 'resume' })
    const tokenTag = 'sk-abcdefghijklmnop'
    await createFixture('/api/v1/notes', {
      body: 'privatenotefixture #阶段四/丙 #maskednotecheck\n#' + tokenTag + '\npassword = "' + syntheticPassword + '"',
    })
    await eventually(() => {
      const masked = cliValue(['list', '--scope', 'notes', '--tags', 'maskednotecheck'])
      assert.equal(masked.total, 1)
      assert.ok(masked.items[0].snippet.includes('[已隐藏]'))
      assert.ok(!JSON.stringify(masked).includes(syntheticPassword))
      assert.ok(!JSON.stringify(masked).includes(tokenTag))
      assert.equal(masked.items[0].version ?? null, null)
      assert.equal(masked.items[0].note_id ?? null, null)
    }, '遮罩笔记不得在列表发放编辑凭证')
    assert.equal(cliValue(['list', '--scope', 'notes', '--tags', tokenTag]).total, 0)
    await eventually(() => {
      assert.equal(cliValue(['search', 'privatenotefixture', '--scope', 'notes', '--tags', 'maskednotecheck']).hits.length, 1)
    }, '遮罩笔记已索引且可按普通标签搜索')
    assert.equal(cliValue(['search', 'privatenotefixture', '--scope', 'notes', '--tags', tokenTag]).hits.length, 0)
  } finally {
    mcp.stdin.end()
    mcp.kill()
    await closed
  }
  const duplicateLibrary = await createFixture('/api/v1/libraries', {
    name: listed[0].name, slug: 'duplicate-name-fixture', root_ids: [secretRoot.id],
  })
  await page.reload()
  await ui('shell-footer').getByRole('button', { name: 'Agent 使用', exact: true }).click()
  await ui('agent-library-' + duplicateLibrary.id).check()
  await ui('agent-save').click()
  await eventually(async () => {
    const settings = await fetch(agentBase + '/settings').then((response) => response.json())
    assert.ok(settings.library_ids.includes(duplicateLibrary.id))
  }, '同名测试库未获得授权')
  const ambiguous = cli(['search', privacyQuery, '--library', listed[0].name])
  assert.notEqual(ambiguous.status, 0)
  assert.match(ambiguous.stderr, /ambiguous/)
  assert.deepEqual(cliValue(['search', privacyQuery, '--library', libraryRef]).hits.map(({ id, title, kind, snippet }) => ({ id, title, kind, snippet })), cliHits.hits.map(({ id, title, kind, snippet }) => ({ id, title, kind, snippet })))
  console.log('通过：CLI/MCP 按授权库名和 local:// 标识选库，拒绝重名、非法标识及未授权库')
  console.log('通过：CLI 与 MCP 共享授权和遮罩，跨入口接续阅读，部分笔记不返回编辑凭证，完整笔记保留版本冲突检查')
  console.log('通过：列表时间范围包含端点，笔记标签必须全部匹配，筛选遵守授权和适用范围')
  console.log('通过：知识库列表仅返回授权库，大纲跳过代码块，正则在遮罩后定位，结果行号可直接跳转阅读')
  console.log('通过：路径定位返回相对目录，按目录列举可分页，集合统计与笔记列表遵守知识库授权')
  console.log('通过：集合概览返回可复算的目录中位字数和高频关键词，未授权和已遮罩文本不进入关键词')
  assert.deepEqual(pageErrors, [], '浏览器产生了未处理的异常')
} finally {
  await browser?.close()
  await stop()
  await rm(temp, { recursive: true, force: true })
}
