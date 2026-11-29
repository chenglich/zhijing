import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'

function parse(value) {
  if (typeof value !== 'string') return value
  try { return JSON.parse(value) } catch { return value }
}
function objects(value) {
  if (!value || typeof value !== 'object') return []
  return [value, ...Object.values(value).flatMap(objects)]
}
function parameters(tool, values) {
  const props = tool.function?.parameters?.properties ?? {}
  const required = tool.function?.parameters?.required ?? []
  const result = {}
  for (const key of Object.keys(props)) {
    if (/^(query|q|keyword)$/.test(key)) result[key] = values.query
    else if (/^(document_id|doc_id|id)$/.test(key) && values.id !== undefined) result[key] = values.id
    else if (key === 'start_line') result[key] = 1
    else if (key === 'end_line') result[key] = 30
    else if (key === 'limit') result[key] = 8
    else if (required.includes(key)) throw new Error(`固定协议服务不认识必填工具参数 ${key}`)
  }
  return result
}

export async function createChatProvider({ port = 17871, query = 'phase07orchid', filename = 'phase07orchid.md' } = {}) {
  const calls = [], faults = [], sockets = new Set()
  let scenario = 'grounded', capabilities = ['completion', 'tools'], requestNumber = 0
  async function emit(response, record, pause = 0) {
    const bytes = Buffer.from(JSON.stringify(record) + '\n')
    const cuts = [1, 3, 11, Math.floor(bytes.length / 2), bytes.length].filter((n, i, values) => n > 0 && n <= bytes.length && values.indexOf(n) === i).sort((a, b) => a - b)
    let offset = 0
    for (const end of cuts) { if (response.destroyed) return; response.write(bytes.subarray(offset, end)); offset = end; if (pause) await delay(pause) }
  }
  const server = createServer(async (request, response) => {
    try {
      const chunks = []; for await (const chunk of request) chunks.push(chunk)
      const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString()) : null
      const entry = { number: ++requestNumber, path: request.url, body, scenario, at: new Date().toISOString() }; calls.push(entry)
      response.on('close', () => { entry.closed_at = new Date().toISOString() })
      if (request.url === '/api/version') { response.setHeader('content-type', 'application/json'); response.end(JSON.stringify({ version: '0.13.0' })); return }
      if (request.url === '/api/tags') { response.setHeader('content-type', 'application/json'); response.end(JSON.stringify({ models: [{ name: 'phase07-protocol:fixture', model: 'phase07-protocol:fixture', details: { family: 'qwen3', families: ['qwen3'], parameter_size: 'fixture', quantization_level: 'fixture' } }] })); return }
      if (request.url === '/api/show') { response.setHeader('content-type', 'application/json'); response.end(JSON.stringify({ capabilities, model_info: { 'general.architecture': 'qwen3', 'qwen3.context_length': 32768 }, details: { family: 'qwen3' }, parameters: 'num_ctx 32768', template: '{{ .Messages }}' })); return }
      if (request.url !== '/api/chat') { response.writeHead(404); response.end(); return }
      assert.equal(body.stream, true, '必须调用原生 Ollama 流协议')
      response.setHeader('content-type', 'application/x-ndjson')
      const currentScenario = scenario
      const record = content => ({ model: body.model, created_at: new Date().toISOString(), message: { role: 'assistant', content }, done: false })
      const finish = async () => { await emit(response, { model: body.model, created_at: new Date().toISOString(), done: true, done_reason: 'stop', prompt_eval_count: 121, eval_count: 23 }); response.end() }
      if (currentScenario === 'slow' || currentScenario === 'hold') {
        await emit(response, record('已保存的部分答案：兰花正在核对。'), 3)
        await new Promise(resolve => {
          const timer = setTimeout(done, currentScenario === 'hold' ? 30000 : 2200)
          function done() { clearTimeout(timer); response.off('close', done); resolve() }
          response.once('close', done)
        })
        if (!response.destroyed) { await emit(response, record('晚到结果不应覆盖取消状态。'), 3); await finish() }
        return
      }
      if (currentScenario === 'truncated') { await emit(response, record('连接中断前的部分答案。'), 2); response.end(); return }
      if (currentScenario === 'unsafe') { await emit(response, record('<script>window.phase07xss=1</script>\n<img src="https://phase07.invalid/leak.png" onerror="window.phase07xss=2">\n![远程图](https://phase07.invalid/remote.png)\n[危险链接](javascript:window.phase07xss=3)\n**安全可读文本**'), 2); await finish(); return }
      if (!(body.tools?.length)) {
        const summary = currentScenario === 'compact-invalid' ? '没有六段结构的合成失败摘要。' : '## 目标\n核对合成资料。\n## 已确认事实\n已读取的事实保留在原消息中。\n## 已做工作\n完成检索与阅读。\n## 决策与约束\n仅依据本机资料。\n## 待办与未确认\n暂无新增结论。\n## 来源\nphase07orchid.md，详见原始读取证据。'
        await emit(response, record(summary), 2); await finish(); return
      }
      const messages = body.messages ?? []
      let userIndex = -1
      for (let i = 0; i < messages.length; i++) if (messages[i].role === 'user') userIndex = i
      const toolMessages = messages.slice(userIndex + 1).filter(item => item.role === 'tool')
      const tools = body.tools ?? []
      const search = tools.find(tool => /(?:^|_)search$/.test(tool.function?.name ?? ''))
      const read = tools.find(tool => /(?:^|_)read$/.test(tool.function?.name ?? ''))
      assert.ok(search && read, '生成请求必须提供 search/read 工具')
      if (!toolMessages.length) {
        await emit(response, { ...record(''), message: { role: 'assistant', content: '', tool_calls: [{ function: { name: search.function.name, arguments: parameters(search, { query }) } }] } }, 2)
        await finish(); return
      }
      const readOutput = toolMessages.map(item => ({ raw: typeof item.content === 'string' ? item.content : JSON.stringify(item.content), value: parse(item.content) })).find(({ raw }) => /\[\[cite:[^\]]+\]\]/.test(raw))
      if (!readOutput) {
        const candidates = toolMessages.flatMap(item => objects(parse(item.content)))
        const hit = candidates.find(item => (item.title ?? item.label ?? item.name ?? '').includes(filename) && Number.isInteger(item.document_id ?? item.doc_id ?? item.id))
        assert.ok(hit, `search 实际结果必须包含 ${filename}`)
        const id = hit.document_id ?? hit.doc_id ?? hit.id
        entry.selected_document_id = id
        await emit(response, { ...record(''), message: { role: 'assistant', content: '', tool_calls: [{ function: { name: read.function.name, arguments: parameters(read, { id }) } }] } }, 2)
        await finish(); return
      }
      const citation = readOutput.raw.match(/\[\[cite:[^\]]+\]\]/)?.[0]
      assert.ok(citation, '必须从真实 read 输出取得 citation key')
      const code = readOutput.raw.match(/校验数字(?:为|是|[：:])?\s*(\d+)/)?.[1]
      assert.ok(code, '必须从真实 read 输出取得合成事实')
      entry.used_citation = citation
      await emit(response, record(`资料记载兰花校验数字为 ${code}。`), 2)
      await emit(response, record(citation + (currentScenario === 'forged' ? ' [[cite:00000000-0000-4000-8000-000000000000]]' : '')), 2)
      await finish()
    } catch (error) {
      faults.push({ message: error.message, stack: error.stack, at: new Date().toISOString() })
      if (!response.headersSent) response.writeHead(500, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ error: error.message }))
    }
  })
  server.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)) })
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(port, '127.0.0.1', resolve) })
  return {
    endpoint: `http://127.0.0.1:${port}`, calls, faults,
    scenario(value) { assert.ok(['grounded', 'forged', 'slow', 'hold', 'truncated', 'unsafe', 'compact-invalid'].includes(value)); scenario = value },
    capabilities(value) { capabilities = [...value] },
    async close() { for (const socket of sockets) socket.destroy(); await new Promise(resolve => server.close(resolve)) },
  }
}
