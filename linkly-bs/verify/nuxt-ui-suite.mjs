import { spawn } from 'node:child_process'
import { mkdir, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
const project = fileURLToPath(new URL('../', import.meta.url))
const evidence = join(project, '.audit/nuxt-ui')
const cases = ['browser', 'phase01', 'phase05', 'phase06', 'nuxt-ui', 'phase06-strategy']
const result = { verified: false, startedAt: new Date().toISOString(), cases: [] }
await mkdir(evidence, { recursive: true })
try {
 for (const name of cases) {
  const row = { name, status: 'running', startedAt: new Date().toISOString() }
  result.cases.push(row)
  const exitCode = await new Promise((resolve, reject) => {
   const child = spawn(process.execPath, [join(project, 'verify', `${name}.mjs`)], { cwd: project, env: process.env, stdio: 'inherit' })
   child.once('error', reject)
   child.once('close', (code, signal) => resolve(signal ? 1 : code))
  })
  Object.assign(row, { exitCode, status: exitCode === 0 ? 'passed' : 'failed', finishedAt: new Date().toISOString() })
  await writeFile(join(evidence, 'suite-result.json'), JSON.stringify(result, null, 2))
  if (exitCode !== 0) throw new Error(`${name} 验收未通过，后续用例未执行`)
 }
 result.verified = true
} finally {
 result.finishedAt = new Date().toISOString()
 await writeFile(join(evidence, 'suite-result.json'), JSON.stringify(result, null, 2))
}
