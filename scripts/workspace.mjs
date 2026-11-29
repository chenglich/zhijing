import { spawn } from 'node:child_process'
import { existsSync, mkdirSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const root = fileURLToPath(new URL('../', import.meta.url))
export const project = join(root, 'linkly-bs')
export function environment() {
  const file = join(root, '.env.local')
  if (existsSync(file)) process.loadEnvFile(file)
  const env = { ...process.env }
  env.LINKLY_PORT ??= '17862'
  env.NUXT_PORT ??= '3000'
  for (const key of ['LINKLY_PORT', 'NUXT_PORT']) {
    if (!/^\d+$/.test(env[key]) || Number(env[key]) < 1 || Number(env[key]) > 65535) throw new Error(`${key} 必须是有效端口`)
    env[key] = String(Number(env[key]))
  }
  env.LINKLY_DATA_DIR = resolve(root, env.LINKLY_DATA_DIR ?? '.local/data')
  env.LINKLY_PUBLIC_DIR = join(project, 'web/.output/public')
  env.LINKLY_ASR_MODEL_DIR = resolve(root, env.LINKLY_ASR_MODEL_DIR ?? 'models/sensevoice')
  env.NUXT_HOST = '127.0.0.1'
  mkdirSync(env.LINKLY_DATA_DIR, { recursive: true })
  mkdirSync(join(project, 'data'), { recursive: true })
  return env
}
export function run(command, args, options = {}) {
  return new Promise((accept, reject) => {
    const child = spawn(command, args, { cwd: root, env: environment(), stdio: 'inherit', ...options })
    child.once('error', reject)
    child.once('close', (code, signal) => code === 0 ? accept() : reject(new Error(`${command} 退出：${signal ?? code}`)))
  })
}
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm'
const cargo = ['--locked', '--manifest-path', join(project, 'server/Cargo.toml')]
async function build() {
  await run(npm, ['--prefix', join(project, 'web'), 'run', 'build'])
  await run('cargo', ['build', ...cargo])
}
async function dev() {
  await run('cargo', ['build', ...cargo])
  const env = environment()
  if (env.LINKLY_PORT === env.NUXT_PORT) throw new Error('前端与后端不能使用相同端口')
  env.LINKLY_DEV_ORIGIN = `http://127.0.0.1:${env.NUXT_PORT}`
  const children = []
  let stopping = false
  function stop() {
    if (stopping) return
    stopping = true
    children.forEach(child => {
      if (child.exitCode !== null) return
      try { process.platform === 'win32' ? child.kill('SIGTERM') : process.kill(-child.pid, 'SIGTERM') }
      catch (error) { if (error.code !== 'ESRCH') console.error(error.message) }
    })
  }
  process.once('SIGINT', stop)
  process.once('SIGTERM', stop)
  for (const [command, args] of [
    [join(project, 'server/target/debug', process.platform === 'win32' ? 'linkly-server.exe' : 'linkly-server'), []],
    [process.execPath, [join(project, 'web/node_modules/nuxt/bin/nuxt.mjs'), 'dev', '--cwd', join(project, 'web'), '--host', '127.0.0.1', '--port', env.NUXT_PORT]],
  ]) {
    const child = spawn(command, args, { cwd: root, env, stdio: 'inherit', detached: process.platform !== 'win32' })
    children.push(child)
    child.once('error', error => { console.error(error.message); process.exitCode = 1; stop() })
    child.once('exit', code => { if (!stopping) { process.exitCode = code || 1; stop() } })
  }
  console.log(`开发工作台：http://127.0.0.1:${env.NUXT_PORT}；API：http://127.0.0.1:${env.LINKLY_PORT}`)
  console.log('前端支持热更新；修改 Rust 后重新运行 npm run dev。Ctrl+C 同时停止两个进程。')
  await Promise.all(children.map(child => new Promise(done => child.once('close', done))))
}
async function main() {
  if (Number(process.versions.node.split('.')[0]) !== 24) throw new Error('请使用 Node.js 24（见 .node-version）')
  environment()
  const action = process.argv[2]
  if (action === 'setup') {
    await run(npm, ['--prefix', join(project, 'web'), 'ci'])
    await run('cargo', ['build', ...cargo])
    console.log('基础依赖已就绪。运行 npm run dev；无需下载模型。')
  } else if (action === 'build') await build()
  else if (action === 'dev') await dev()
  else if (action === 'start') {
    const binary = join(project, 'server/target/debug', process.platform === 'win32' ? 'linkly-server.exe' : 'linkly-server')
    if (!existsSync(binary) || !existsSync(join(project, 'web/.output/public/index.html'))) throw new Error('请先运行 npm run build')
    const env = environment()
    delete env.LINKLY_DEV_ORIGIN
    console.log(`工作台：http://127.0.0.1:${env.LINKLY_PORT}`)
    await run(binary, [], { env })
  } else if (action === 'check') {
    await run(npm, ['--prefix', join(project, 'web'), 'run', 'check:ui'])
    await run(npm, ['--prefix', join(project, 'web'), 'run', 'typecheck'])
    await run(process.execPath, ['scripts/check-repo.mjs'])
  } else if (action === 'test') {
    await run(process.execPath, ['--test', 'scripts/models.test.mjs'])
    await run('cargo', ['test', ...cargo, '--', '--test-threads=1'])
  } else if (action === 'asr') {
    const python = process.env.ZHIJING_PYTHON ?? 'python3.11'
    const runtime = join(project, 'data/asr-runtime')
    await run(python, ['-m', 'venv', runtime])
    await run(join(runtime, process.platform === 'win32' ? 'Scripts/python.exe' : 'bin/python'), ['-m', 'pip', 'install', '-r', join(project, 'tools/asr-requirements.txt')])
    console.log('语音运行库安装完成；另运行 npm run models -- fetch sensevoice 下载模型。')
  } else throw new Error('使用 setup / dev / build / start / check / test / asr')
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main().catch(error => { console.error(error.message); process.exitCode = 1 })
