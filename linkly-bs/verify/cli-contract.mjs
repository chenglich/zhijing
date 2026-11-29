import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
const toolPath = fileURLToPath(new URL('../tools/linkly.mjs', import.meta.url));

const calls = [];
const server = createServer(async (req, res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  calls.push({ url: req.url, client: req.headers['x-linkly-client'], body: body && JSON.parse(body) });
  const path = req.url.split('?')[0];
  let result;
  if (path.endsWith('/search')) result = { hits: body.includes('missing') ? [] : [{ id: 1, title: 'Doc', kind: 'content', snippet: 'text' }] };
  else if (path.includes('/read/')) result = { title: 'Doc', body: 'first\nsecond\n', page: { offset: 3, next_offset: 5, next_column: 1 }, image: { mime_type: 'image/png', data: 'aGVsbG8=' } };
  else if (path.endsWith('/outline')) result = { documents: JSON.parse(body).doc_ids.map(doc_id => ({ doc_id, title: `Doc ${doc_id}`, headings: [{ depth: 1, title: 'Section', line: 3, end_line: 4 }] })) };
  else if (path.endsWith('/grep')) result = { total: body.includes('missing') ? 0 : 1, matches: [{ line: 3, text: 'first', context: [] }] };
  else if (path.endsWith('/list')) result = { total: 0, items: [], has_more: false };
  else if (path.endsWith('/find-paths')) result = { directories: [] };
  else if (path.endsWith('/libraries')) result = { libraries: [{ id: 1, name: 'Library' }] };
  else { res.writeHead(404).end('{}'); return; }
  res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(result));
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const env = { ...process.env, LINKLY_PORT: String(server.address().port), LINKLY_AGENT_TOKEN: 'test-token' };
function run(args, input = '') {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [toolPath, ...args], { env });
    let out = '', err = '';
    child.stdout.on('data', chunk => out += chunk);
    child.stderr.on('data', chunk => err += chunk);
    child.on('error', reject);
    child.on('close', code => resolve({ code, out, err }));
    child.stdin.end(input);
  });
}
try {
  let r = await run(['--client', 'cli-test', 'search', 'text', '--json']);
  assert.equal(r.code, 0); assert.equal(JSON.parse(r.out).results[0].doc_id, 1); assert.equal(calls.at(-1).client, 'cli-test');
  r = await run(['read', '1', '--offset', '3']);
  assert.equal(r.code, 0); assert.match(r.out, /3: first\n4: second/); assert.match(r.out, /--offset 5/); assert.match(r.out, /\[meta\] now=/);
  r = await run(['read', '-', '--json', '--client', 'batch'], '1\n2\n');
  assert.equal(r.code, 0); assert.equal(r.out.trim().split('\n').map(JSON.parse).length, 2); assert.equal(calls.at(-1).client, 'batch');
  r = await run(['grep', 'first', '1', '2', '--json']);
  assert.equal(r.code, 0); assert.equal(r.out.trim().split('\n').map(JSON.parse).length, 2);
  r = await run(['outline', '1', '2', '--json']);
  assert.equal(r.code, 0); assert.equal(r.out.trim().split('\n').map(JSON.parse).length, 2);
  for (const args of [['search', 'missing'], ['grep', 'missing', '1'], ['list', '--scope', 'notes'], ['find-paths', '--patterns', 'missing']]) {
    assert.equal((await run([...args, '--exit-code'])).code, 1);
    assert.equal((await run(args)).code, 0);
  }
  assert.equal((await run(['read', '01'])).code, 2);
  assert.equal((await run(['unknown-command'])).code, 2);
  assert.notEqual((await run(['read', '-'], '1'.repeat(4 * 1024 * 1024 + 1))).code, 0);
  assert.equal((await run(['doctor'])).code, 0);
  const requests = [
    { jsonrpc: '2.0', id: 1, method: 'initialize', params: { clientInfo: { name: 'mcp-test' } } },
    { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'read', arguments: { doc_id: 1, annotations_offset: 2 } } },
  ];
  r = await run(['mcp'], requests.map(JSON.stringify).join('\n') + '\n');
  assert.equal(r.code, 0); const result = r.out.trim().split('\n').map(JSON.parse)[1].result;
  assert.match(result.content[0].text, /3: first/); assert.equal(result.content[1].type, 'image');
  assert.equal(result.structuredContent.image, undefined); assert.equal(calls.at(-1).client, 'mcp-test');
  assert.match(calls.at(-1).url, /annotations_offset=2/);
  r = await run(['mcp', '--client', 'override'], requests.map(JSON.stringify).join('\n') + '\n');
  assert.equal(r.code, 0); assert.equal(calls.at(-1).client, 'override');
  console.log('CLI/MCP contract checks passed');
} finally { server.close(); }
