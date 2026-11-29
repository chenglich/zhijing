import assert from 'node:assert/strict'
import test from 'node:test'
import { createServer } from 'node:http'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash } from 'node:crypto'
import { downloadFile } from './models.mjs'

test('download publishes only verified content and reuses verified files', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'zhijing-model-test-'))
  const content = Buffer.from('synthetic model fixture')
  const expected = { size: content.length, sha256: createHash('sha256').update(content).digest('hex') }
  let requests = 0
  const server = createServer((req, res) => { requests++; res.end(content) })
  await new Promise(done => server.listen(0, '127.0.0.1', done))
  const target = join(dir, 'fixture.gguf')
  try {
    const url = `http://127.0.0.1:${server.address().port}/fixture`
    assert.equal(await downloadFile(url, target, expected), 'downloaded')
    assert.deepEqual(await readFile(target), content)
    assert.equal(await downloadFile(url, target, expected), 'cached')
    assert.equal(requests, 1)
    await writeFile(target, 'keep old model')
    await assert.rejects(downloadFile(url, target, { ...expected, sha256: '0'.repeat(64) }), /校验失败/)
    assert.equal(await readFile(target, 'utf8'), 'keep old model')
  } finally {
    await new Promise(done => server.close(done))
    await rm(dir, { recursive: true, force: true })
  }
})
