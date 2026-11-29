import { execFileSync } from 'node:child_process'
import { readFileSync, statSync, lstatSync, readlinkSync } from 'node:fs'
import { resolve } from 'node:path'
import { root } from './workspace.mjs'

const files = execFileSync('git', ['ls-files', '-z'], { cwd: root }).toString().split('\0').filter(Boolean)
const forbidden = /(?:^|\/)(?:node_modules|target|\.nuxt|\.output|data|models|\.local|\.audit|\.archify|\.playwright-mcp)(?:\/|$)|\.(?:gguf|onnx|safetensors|bin|pt|pth|ckpt|tflite|traineddata|sqlite3?|db|pem|key|p12|pfx|log|pid|part)$/i
const secrets = [/(?:ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{60,})/, /^-----BEGIN (?:RSA |OPENSSH |EC )?PRIVATE KEY-----\s*$/m, /sk-(?:proj-)?[A-Za-z0-9_-]{40,}/]
const errors = []
for (const file of files) {
  if (forbidden.test(file) || /(?:^|\/)\.env(?:\.|$)/.test(file) && !file.endsWith('.env.example')) errors.push(`${file}: 禁止提交运行数据、模型、环境密钥或生成物`)
  const path = resolve(root, file)
  if (lstatSync(path).isSymbolicLink()) {
    if (readlinkSync(path).startsWith('/')) errors.push(`${file}: 不可提交本机绝对路径链接`)
    continue
  }
  const size = statSync(path).size
  if (size > 5 * 1024 * 1024) errors.push(`${file}: 超过5 MiB，请确认不是模型或生成物`)
  const text = readFileSync(path, 'utf8')
  if (secrets.some(pattern => pattern.test(text))) errors.push(`${file}: 发现疑似密钥，请移出仓库`)
}
if (errors.length) {
  console.error(errors.join('\n'))
  process.exitCode = 1
} else console.log(`仓库检查通过：${files.length} 个跟踪文件，无模型、运行数据或疑似密钥。`)
