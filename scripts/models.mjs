import { createHash } from 'node:crypto'
import { createReadStream, createWriteStream, existsSync } from 'node:fs'
import { mkdir, readFile, rename, stat, unlink, writeFile } from 'node:fs/promises'
import { spawn } from 'node:child_process'
import { Readable, Transform } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createConnection } from 'node:net'
import { setTimeout as delay } from 'node:timers/promises'
import { root } from './workspace.mjs'

const manifest = JSON.parse(await readFile(new URL('./model-manifest.json', import.meta.url), 'utf8'))
const directory = join(root, 'models')
export async function verifyFile(file, expected) {
  if (!existsSync(file) || (await stat(file)).size !== expected.size) return false
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  return hash.digest('hex') === expected.sha256
}
export async function downloadFile(url, destination, expected) {
  if (await verifyFile(destination, expected)) return 'cached'
  await mkdir(resolve(destination, '..'), { recursive: true })
  const temporary = `${destination}.${process.pid}.part`
  const hash = createHash('sha256')
  let size = 0
  try {
    const response = await fetch(url, { signal: AbortSignal.timeout(30 * 60 * 1000) })
    if (!response.ok || !response.body) throw new Error(`下载失败：HTTP ${response.status}`)
    const meter = new Transform({ transform(chunk, encoding, done) {
      size += chunk.length
      if (size > expected.size) return done(new Error('下载内容超过清单大小'))
      hash.update(chunk)
      done(null, chunk)
    } })
    await pipeline(Readable.fromWeb(response.body), meter, createWriteStream(temporary, { flags: 'wx' }))
    if (size !== expected.size || hash.digest('hex') !== expected.sha256) throw new Error('模型校验失败，未写入正式文件')
    await rename(temporary, destination)
    return 'downloaded'
  } finally {
    await unlink(temporary).catch(error => { if (error.code !== 'ENOENT') throw error })
  }
}
function selected(names) {
  const keys = names.length ? names : ['embedding', 'generation']
  return (keys.includes('all') ? Object.keys(manifest) : keys).map(key => {
    if (!manifest[key]) throw new Error(`未知模型 ${key}；使用 embedding / generation / sensevoice / all`)
    return [key, manifest[key]]
  })
}
async function portOccupied(port) {
  return new Promise(done => {
    const socket = createConnection({ host: '127.0.0.1', port })
    socket.once('connect', () => { socket.destroy(); done(true) })
    socket.once('error', () => done(false))
  })
}
async function serve(names, gpu) {
  const models = selected(names).filter(([, model]) => model.ollamaName)
  if (!models.length) throw new Error('SenseVoice 由应用按需加载，无需 Ollama 服务')
  for (const [key, model] of models) {
    if (!await verifyFile(join(directory, key, model.files[0].name), model.files[0])) throw new Error(`模型缺失或校验失败：先运行 npm run models -- fetch ${key}`)
    if (await portOccupied(model.port)) throw new Error(`端口 ${model.port} 已占用，不接管现有服务`)
  }
  const children = []
  let stopping = false
  function stop() {
    if (stopping) return
    stopping = true
    for (const child of children) {
      if (child.exitCode !== null) continue
      try { process.platform === 'win32' ? child.kill('SIGTERM') : process.kill(-child.pid, 'SIGTERM') }
      catch (error) { if (error.code !== 'ESRCH') console.error(error.message) }
    }
  }
  process.once('SIGINT', stop)
  process.once('SIGTERM', stop)
  try {
    for (const [key, model] of models) {
      const runtime = join(root, '.local', `ollama-${key}`)
      await mkdir(runtime, { recursive: true })
      const env = { ...process.env, OLLAMA_HOST: `127.0.0.1:${model.port}`, OLLAMA_MODELS: join(runtime, 'models'), OLLAMA_NO_CLOUD: '1', OLLAMA_NOHISTORY: '1', OLLAMA_NUM_PARALLEL: '1' }
      const child = spawn('ollama', ['serve'], { env, stdio: ['ignore', 'inherit', 'inherit'], detached: process.platform !== 'win32' })
      children.push(child)
      let spawnError
      child.once('error', error => { spawnError = error; stop() })
      child.once('exit', code => { if (!stopping) { process.exitCode = code || 1; stop() } })
      for (let attempt = 0; ; attempt++) {
        if (spawnError) throw spawnError
        if (stopping) throw new Error('模型服务已停止')
        try { const r = await fetch(`http://127.0.0.1:${model.port}/api/version`); if (r.ok) break } catch {}
        if (attempt >= 100) throw new Error('Ollama 启动超时')
        await delay(100)
      }
      const weight = join(directory, key, model.files[0].name)
      if (/["\n\r]/.test(weight)) throw new Error('模型目录不能包含双引号或换行')
      const modelfile = join(runtime, 'Modelfile')
      await writeFile(modelfile, `FROM "${weight}"\nPARAMETER num_ctx 4096\n${gpu ? '' : 'PARAMETER num_gpu 0\n'}`)
      await new Promise((done, fail) => {
        const create = spawn('ollama', ['create', model.ollamaName, '-f', modelfile], { env, stdio: 'inherit' })
        create.once('error', fail)
        create.once('close', code => code === 0 ? done() : fail(new Error('Ollama 模型导入失败')))
      })
      console.log(`${model.name} 就绪：http://127.0.0.1:${model.port} · ${model.ollamaName} · ${gpu ? '自动选择设备' : 'CPU'}`)
    }
    await Promise.all(children.map(child => new Promise(done => child.once('close', done))))
  } finally { stop() }
}
async function main() {
  const [action = 'list', ...args] = process.argv.slice(2)
  if (action === 'list') {
    for (const [key, model] of Object.entries(manifest)) {
      const complete = model.files.every(file => existsSync(join(directory, key, file.name)))
      console.log(`${key}: ${model.name} · ${Math.ceil(model.files.reduce((n, f) => n + f.size, 0) / 1024 / 1024)} MiB · ${complete ? '文件已存在（用 verify 检查）' : '未下载'}`)
    }
  } else if (action === 'fetch' || action === 'verify') {
    if (!args.length) throw new Error(`请指定模型：npm run models -- ${action} embedding|generation|sensevoice|all`)
    for (const [key, model] of selected(args)) for (const file of model.files) {
      const target = join(directory, key, file.name)
      if (action === 'verify') {
        if (!await verifyFile(target, file)) throw new Error(`校验失败：${key}/${file.name}`)
      } else {
        const url = `https://huggingface.co/${model.repository}/resolve/${model.revision}/${file.name}`
        console.log(`下载并校验 ${key}/${file.name}（${Math.ceil(file.size / 1024 / 1024)} MiB）`)
        await downloadFile(url, target, file)
      }
      console.log(`已校验 ${key}/${file.name}`)
    }
  } else if (action === 'serve') await serve(args.filter(x => x !== '--gpu'), args.includes('--gpu'))
  else throw new Error('使用 list / fetch / verify / serve；模型只保存到 models/，不会进入 Git')
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main().catch(error => { console.error(error.message); process.exitCode = 1 })
