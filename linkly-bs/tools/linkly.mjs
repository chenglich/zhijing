#!/usr/bin/env node
import { createInterface } from 'node:readline';
import { readFileSync } from 'node:fs';
const VERSION = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')).version;

const idSchema = {
  anyOf: [
    { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
    { type: 'string', pattern: '^[1-9][0-9]*$' },
  ],
};
const safeIdSchema = {
  anyOf: [
    { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
    { type: 'string', pattern: '^[1-9][0-9]*$' },
  ],
  safeId: true,
};
const nonnegativeInteger = { type: 'integer', minimum: 0, maximum: Number.MAX_SAFE_INTEGER };
const contextLines = { type: 'integer', minimum: 0, maximum: 10 };
let clientName;
const registry = {
  outline: {
    description: 'Get outlines for up to 10 authorized documents.',
    inputSchema: { type: 'object', properties: { doc_ids: { type: 'array', items: safeIdSchema, minItems: 1, maxItems: 10 } }, required: ['doc_ids'], additionalProperties: false },
    request: args => ({ method: 'POST', path: '/api/v1/agent/outline', body: { doc_ids: args.doc_ids.map(Number) } }),
  },
  grep: {
    description: 'Search within an authorized document.',
    inputSchema: {
      type: 'object', properties: {
        doc_id: safeIdSchema, pattern: { type: 'string', minLength: 1 },
        context: contextLines, before: contextLines, after: contextLines,
        case_insensitive: { type: 'boolean' }, output_mode: { type: 'string', enum: ['count', 'content'] },
        limit: { type: 'integer', minimum: 1, maximum: 100 }, offset: nonnegativeInteger,
      }, required: ['doc_id', 'pattern'], additionalProperties: false,
    },
    request: args => ({ method: 'POST', path: '/api/v1/agent/grep', body: { ...args, doc_id: Number(args.doc_id) } }),
  },
  list: {
    description: 'List authorized items in a folder, library, or notes.',
    inputSchema: {
      type: 'object', properties: {
        scope: { type: 'string', enum: ['folder', 'library', 'notes'] },
        library: { type: 'string', minLength: 1 },
        library_id: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        root_id: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        path: { type: 'string' }, format: { type: 'string' },
        doc_types: { type: 'array', items: { type: 'string', enum: ['pdf', 'docx', 'doc', 'pptx', 'xlsx', 'csv', 'epub', 'rtf', 'md', 'txt', 'html', 'image', 'audio', 'video'] } },
        tags: { type: 'array', items: { type: 'string' } },
        modified_after: { type: 'string' }, modified_before: { type: 'string' },
        sort: { type: 'string', enum: ['recent', 'oldest', 'name'], default: 'recent' },
        snippet: { type: 'boolean' }, output_format: { type: 'string', enum: ['json', 'markdown'] },
        offset: nonnegativeInteger, limit: { type: 'integer', minimum: 1, maximum: 200 },
      }, required: ['scope'], additionalProperties: false,
    },
    request: args => ({ method: 'POST', path: '/api/v1/agent/list', body: args }),
  },
  explore: {
    description: 'Explore authorized libraries and folders.',
    inputSchema: { type: 'object', properties: { library: { type: 'string', minLength: 1 }, library_id: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER } }, additionalProperties: false },
    request: args => ({ method: 'POST', path: '/api/v1/agent/explore', body: args }),
  },
  find_paths: {
    description: 'Find authorized paths matching patterns.',
    inputSchema: {
      type: 'object', properties: {
        patterns: { type: 'array', items: { type: 'string', minLength: 1 }, minItems: 1, maxItems: 50 },
        library: { type: 'string', minLength: 1 },
        library_id: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        limit: { type: 'integer', minimum: 1, maximum: 50 },
      }, required: ['patterns'], additionalProperties: false,
    },
    request: args => ({ method: 'POST', path: '/api/v1/agent/find-paths', body: args }),
  },
  list_libraries: {
    description: 'List authorized libraries.',
    inputSchema: { type: 'object', properties: {}, additionalProperties: false },
    request: () => ({ method: 'GET', path: '/api/v1/agent/libraries' }),
  },
  search: {
    description: 'Search documents in authorized libraries.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string', minLength: 1 },
        scope: { type: 'string', enum: ['folder', 'notes', 'annotations'] },
        tags: { type: 'array', items: { type: 'string', minLength: 1 } },
        path_glob: { type: 'string', minLength: 1 },
        library: { type: 'string', minLength: 1 },
        library_id: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        format: { type: 'string' },
        doc_types: { type: 'array', items: { type: 'string', enum: ['pdf', 'docx', 'doc', 'pptx', 'xlsx', 'csv', 'epub', 'rtf', 'md', 'txt', 'html', 'image', 'audio', 'video'] } },
        limit: { type: 'integer', minimum: 1, maximum: 50 },
        modified_after: { type: 'string' }, modified_before: { type: 'string' },
        time_sort: { type: 'string', enum: ['default', 'newest', 'oldest'] },
        output_format: { type: 'string', enum: ['json', 'markdown'] },
      },
      required: ['query'], additionalProperties: false,
    },
    request: ({ output_format, ...args }) => ({ method: 'POST', path: '/api/v1/agent/search', body: args }),
  },
  read: {
    description: 'Read an authorized document by ID.',
    inputSchema: {
      type: 'object', properties: {
        doc_id: idSchema,
        offset: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        limit: { type: 'integer', minimum: 1, maximum: 500 },
        column: { type: 'integer', minimum: 1, maximum: Number.MAX_SAFE_INTEGER },
        image_text: { type: 'string', enum: ['none', 'abstract', 'full'] },
        include_image: { type: 'boolean' },
        annotations_offset: nonnegativeInteger, output_format: { type: 'string', enum: ['json', 'markdown'] },
      }, required: ['doc_id'], additionalProperties: false,
    },
    request: args => {
      const query = new URLSearchParams();
      for (const key of ['offset', 'limit', 'column', 'image_text', 'include_image', 'annotations_offset']) if (args[key] !== undefined) query.set(key, String(args[key]));
      return { method: 'GET', path: `/api/v1/agent/read/${args.doc_id}${query.size ? `?${query}` : ''}` };
    },
  },
  note_save: {
    description: 'Create or update a note.',
    inputSchema: {
      type: 'object',
      properties: {
        mode: { type: 'string', enum: ['create', 'edit'] },
        content: { type: 'string' },
        note_id: { type: 'string' },
        base_version: { type: 'string' },
        tags: { type: 'array', items: { type: 'string' } },
      },
      required: ['mode', 'content'], additionalProperties: false,
      allOf: [{
        if: { properties: { mode: { const: 'edit' } }, required: ['mode'] },
        then: { required: ['note_id', 'base_version'] },
      }],
    },
    request: args => ({ method: 'POST', path: '/api/v1/agent/notes/save', body: args }),
  },
};

class ClientError extends Error {
  constructor(message, details = {}, kind = "input") { super(message); this.details = details; this.kind = kind; }
}

function validate(schema, value, name = 'arguments') {
  if (schema.anyOf) {
    const valid = schema.anyOf.some(option => {
      try { validate(option, value, name); return true; } catch { return false; }
    });
    if (!valid) throw new ClientError(`${name} is invalid`);
    if (typeof value === 'string' && BigInt(value) > (schema.safeId ? BigInt(Number.MAX_SAFE_INTEGER) : 9223372036854775807n)) {
      throw new ClientError(`${name} is out of range`);
    }
    return;
  }
  if (schema.type === 'object') {
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new ClientError(`${name} must be an object`);
    for (const key of schema.required ?? []) if (!(key in value)) throw new ClientError(`${name}.${key} is required`);
    for (const [key, item] of Object.entries(value)) {
      if (!Object.hasOwn(schema.properties, key)) throw new ClientError(`${name}.${key} is not supported`);
      validate(schema.properties[key], item, `${name}.${key}`);
    }
  } else if (schema.type === 'array') {
    if (!Array.isArray(value)) throw new ClientError(`${name} must be an array`);
    if (value.length < (schema.minItems ?? 0) || value.length > (schema.maxItems ?? Infinity)) throw new ClientError(`${name} has an invalid number of items`);
    for (const item of value) validate(schema.items, item, name);
  } else if (schema.type === 'integer') {
    if (!Number.isSafeInteger(value) || value < schema.minimum || value > schema.maximum) throw new ClientError(`${name} must be a safe positive integer`);
  } else if (schema.type === 'boolean') {
    if (typeof value !== 'boolean') throw new ClientError(`${name} must be a boolean`);
  } else if (schema.type === 'string') {
    if (typeof value !== 'string'
      || (schema.minLength && value.length < schema.minLength)
      || (schema.pattern && !(new RegExp(schema.pattern)).test(value))
      || (schema.enum && !schema.enum.includes(value))) {
      throw new ClientError(`${name} is invalid`);
    }
  }
}

function configuration() {
  const port = process.env.LINKLY_PORT ?? '17861';
  if (!/^[0-9]+$/.test(port) || Number(port) < 1 || Number(port) > 65535) throw new ClientError('LINKLY_PORT must be a valid TCP port');
  const token = process.env.LINKLY_AGENT_TOKEN;
  if (!token || /[\r\n]/.test(token)) throw new ClientError('LINKLY_AGENT_TOKEN is required');
  return { port: Number(port), token };
}

async function invoke(name, args) {
  const tool = Object.hasOwn(registry, name) && registry[name];
  if (!tool) throw new ClientError('Unknown tool');
  validate(tool.inputSchema, args);
  if (name === 'note_save' && args.mode === 'edit' && (!args.note_id || !args.base_version)) throw new ClientError('note_id and base_version are required for edit');
  if (name === 'search' && args.scope === 'notes') {
    if (args.library?.includes('://') && !args.library.startsWith('local://')) throw new ClientError('Only local libraries are supported');
    const { library, library_id, ...rest } = args;
    args = rest;
  }
  if (args.library !== undefined) {
    if (args.library_id !== undefined) throw new ClientError('Use either library or library_id');
    let libraryId;
    if (args.library.startsWith('local://')) {
      const id = args.library.slice('local://'.length);
      if (!/^[1-9][0-9]*$/.test(id) || BigInt(id) > BigInt(Number.MAX_SAFE_INTEGER)) throw new ClientError('Invalid local library identifier');
      libraryId = Number(id);
    } else {
      if (args.library.includes('://')) throw new ClientError('Only local libraries are supported');
      const { libraries } = await invoke('list_libraries', {});
      const matches = libraries.filter(library => !library.name.includes('[已隐藏]') && library.name === args.library);
      if (matches.length === 0) throw new ClientError('Library not found or not authorized');
      if (matches.length > 1) throw new ClientError('Library name is ambiguous; use local://<id>');
      libraryId = matches[0].id;
    }
    const { library, ...rest } = args;
    args = { ...rest, library_id: libraryId };
  }
  const { port, token } = configuration();
  const request = tool.request(args);
  let response;
  try {
    response = await fetch(`http://127.0.0.1:${port}${request.path}`, {
      method: request.method, redirect: 'manual', signal: AbortSignal.timeout(10000),
      headers: { authorization: `Bearer ${token}`, ...(clientName ? { 'x-linkly-client': /^[\x20-\x7e]+$/.test(clientName) ? clientName : 'utf8:' + Buffer.from(clientName, 'utf8').toString('hex') } : {}), ...(request.body ? { 'content-type': 'application/json' } : {}) },
      ...(request.body ? { body: JSON.stringify(request.body) } : {}),
    });
  } catch { throw new ClientError('Unable to reach the local Linkly service', {}, 'request'); }
  if (response.status >= 300 && response.status < 400) throw new ClientError('Linkly service returned a redirect', { status: response.status });
  let payload;
  try { payload = await response.json(); } catch { throw new ClientError('Linkly service returned invalid JSON', { status: response.status }); }
  if (!response.ok) {
    const redact = value => typeof value === 'string' ? value.replaceAll(token, '[redacted]')
      : Array.isArray(value) ? value.map(redact)
      : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key.replaceAll(token, '[redacted]'), redact(item)]))
      : value;
    const safe = redact(payload);
    throw new ClientError(typeof safe?.message === 'string' ? safe.message : 'Linkly request failed', { ...safe, status: response.status });
  }
  if (name === 'search' && Array.isArray(payload.hits)) payload.results ??= payload.hits.map(hit => ({ ...hit, doc_id: hit.doc_id ?? hit.id }));
  if (payload && typeof payload === 'object') payload._meta ??= { now: new Date().toISOString() };
  return payload;
}

function errorPayload(error) { return { message: error.message || 'Request failed', ...(error.details ?? {}) }; }
function escapeMarkdown(text) {
  return String(text ?? '')
    .replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g, ' ')
    .replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
    .replace(/[\\|`*_\[\]]/g, char => '\\' + char);
}

function listMarkdown(value) {
  const rows = value.items.map(item => `| ${item.doc_id ?? ''} | ${escapeMarkdown(item.title)} | ${escapeMarkdown(item.doc_type ?? item.format)} | ${item.root_id ?? ''} | ${escapeMarkdown(item.path)} | ${item.word_count ?? ''} | ${item.total_lines ?? ''} | ${escapeMarkdown(item.skip_reason)} | ${escapeMarkdown(item.snippet)} |`);
  const readme = value.readme ? [`README：${escapeMarkdown(value.readme.title)}（ID ${value.readme.doc_id}）`, ''] : [];
  return [`共 ${value.total} 条，${value.has_more ? '还有下一页' : '已到末页'}。`, '', ...readme, '| ID | 标题 | 类型 | 来源 ID | 目录 | 词数 | 行数 | 状态 | 摘录 |', '| --- | --- | --- | --- | --- | --- | --- | --- | --- |', ...rows].join('\n');
}

function searchMarkdown(value) {
  const rows = value.hits.map(hit => `| ${hit.id} | ${escapeMarkdown(hit.title)} | ${escapeMarkdown(hit.kind)} | ${escapeMarkdown(hit.snippet)} |`);
  return [`共 ${value.hits.length} 条结果。`, '', '| ID | 标题 | 命中 | 摘录 |', '| --- | --- | --- | --- |', ...rows].join('\n');
}

function outputText(name, args, value) {
  const format = args.output_format ?? (name === 'list' && args.scope === 'notes' ? 'json' : ['search', 'list', 'read', 'grep', 'outline'].includes(name) ? 'markdown' : 'json');
  if (format === 'json') return JSON.stringify(value);
  let content;
  if (name === 'list') content = listMarkdown(value);
  else if (name === 'search') content = searchMarkdown(value);
  else if (name === 'read') {
    const offset = value.page?.offset ?? args.offset ?? 1;
    const lines = (value.body ?? '').replace(/\n$/, '').split('\n');
    content = [`# ${value.title ?? args.doc_id}`, '', ...lines.map((line, index) => `${offset + index}: ${line}`)].join('\n');
    if (value.page?.next_offset != null) content += `\n\n继续阅读: --offset ${value.page.next_offset}${value.page.next_column != null ? ` --column ${value.page.next_column}` : ''}`;
    if (value.image_info) {
      const info = value.image_info;
      content += `\n\n图片: ${info.width ?? '?'} × ${info.height ?? '?'} ${info.format ?? ''} · ${info.message ?? info.status}`;
      if (info.status === 'not_requested') content += '\n查看图片: --include-image';
    }
    if (value.images?.length) {
      content += '\n\n## Referenced images';
      for (const image of value.images) {
        content += `\n- L${image.line}: ${escapeMarkdown(image.title)} (doc_id=${image.doc_id})`;
        if (image.text) content += `\n${image.text}`;
        if (image.truncated) content += `\n图片文字已截断，可单独 read ${image.doc_id}。`;
      }
    }
    if (value.annotations) {
      const annotations = value.annotations;
      const start = Number(args.annotations_offset ?? 0);
      content += `\n\n## User annotations (${annotations.shown.length ? start + 1 : 0}-${start + annotations.shown.length} of ${annotations.total})`;
      for (const [index, item] of annotations.shown.entries()) {
        const anchor = item.lost ? ', lost' : item.line != null ? `, L${item.line}` : '';
        content += `\n${start + index + 1}. [${item.type}${anchor}]${item.quote ? ' "' + escapeMarkdown(item.quote) + '"' : ''}${item.text ? ' — ' + escapeMarkdown(item.text) : ''}${item.text_truncated ? ' [truncated]' : ''}`;
      }
      if (annotations.next_annotations_offset != null) content += `\n批注续读: --annotations-offset ${annotations.next_annotations_offset}`;
    }
  } else if (name === 'outline') {
    content = (value.documents ?? []).map(doc => [`# ${doc.title ?? doc.doc_id}`, ...(doc.headings ?? []).map(h => `${'  '.repeat(Math.max(0, h.depth - 1))}- ${h.title} (行 ${h.line}-${h.end_line})`)].join('\n')).join('\n\n');
  } else if (name === 'grep') {
    content = [`共 ${value.total ?? 0} 处匹配。`, ...(value.matches ?? []).flatMap(m => [`${m.line}: ${m.text}`, ...(m.context ?? []).map(c => `${c.line}- ${c.text}`)])].join('\n');
    if (value.next_offset != null) content += `\n继续搜索: --offset ${value.next_offset}`;
  } else return JSON.stringify(value);
  return `${content}\n\n---\n[meta] now=${value._meta?.now ?? new Date().toISOString()}`;
}

function toolResult(value, isError = false, text) {
  const structured = value && typeof value === 'object' && !Array.isArray(value) ? value : { value };
  return { content: [{ type: 'text', text: text ?? JSON.stringify(structured) }], structuredContent: structured, ...(isError ? { isError: true } : {}) };
}

async function mcp() {
  const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = value => process.stdout.write(`${JSON.stringify(value)}\n`);
  for await (const line of input) {
    let message;
    if (Buffer.byteLength(line) > 4 * 1024 * 1024) { send({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Input is too large' } }); continue; }
    try { message = JSON.parse(line); } catch { send({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } }); continue; }
    if (!message || typeof message !== 'object' || Array.isArray(message) || message.jsonrpc !== '2.0' || typeof message.method !== 'string') {
      send({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid Request' } }); continue;
    }
    if (!Object.hasOwn(message, 'id')) continue;
    if (!(typeof message.id === 'string' || Number.isSafeInteger(message.id))) {
      send({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid Request' } });
      continue;
    }
    let result;
    if (message.method === 'initialize') {
      if (!clientName && typeof message.params?.clientInfo?.name === 'string' && /^[^\r\n]{1,128}$/.test(message.params.clientInfo.name)) clientName = message.params.clientInfo.name;
      result = { protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'linkly', version: VERSION } };
    } else if (message.method === 'ping') result = {};
    else if (message.method === 'tools/list') result = { tools: Object.entries(registry).map(([name, tool]) => ({ name, description: tool.description, inputSchema: tool.inputSchema })) };
    else if (message.method === 'tools/call') {
      const name = message.params?.name;
      if (typeof name !== 'string' || !Object.hasOwn(registry, name)) {
        send({ jsonrpc: '2.0', id: message.id, error: { code: -32602, message: 'Unknown tool' } }); continue;
      }
      try {
        const args = message.params?.arguments ?? {};
        const value = await invoke(name, args);
        const { image, ...document } = name === 'read' ? value : {};
        const visible = name === 'read' ? document : value;
        result = toolResult(visible, false, outputText(name, args, visible));
        if (image) result.content.push({ type: 'image', mimeType: image.mime_type, data: image.data });
      }
      catch (error) { result = toolResult(errorPayload(error), true); }
    } else { send({ jsonrpc: '2.0', id: message.id, error: { code: -32601, message: 'Method not found' } }); continue; }
    send({ jsonrpc: '2.0', id: message.id, result });
  }
}

async function readStdin() {
  const chunks = []; let size = 0;
  for await (const chunk of process.stdin) {
    size += chunk.length;
    if (size > 4 * 1024 * 1024) throw new ClientError('Input is too large');
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString('utf8');
}

async function main() {
  if (process.argv.slice(2).includes('--version')) { process.stdout.write(VERSION + '\n'); return; }
  const raw = process.argv.slice(2), normalized = [];
  let json = false, exitCode = false;
  for (let i = 0; i < raw.length; i++) {
    if (raw[i] === '--client') {
      clientName = raw[++i];
      if (!clientName || !/^[^\r\n]{1,128}$/.test(clientName)) throw new ClientError('Invalid client name');
    } else if (raw[i] === '--json') json = true;
    else if (raw[i] === '--exit-code') exitCode = true;
    else normalized.push(raw[i]);
  }
  const [command, ...args] = normalized;
  if ((command === '--help' || command === '-h' || command === 'help') && args.length === 0) {
    process.stdout.write('Usage: linkly.mjs search QUERY [--output-format json|markdown] [--scope folder|notes|annotations] [--tags A,B] [--library NAME|local://ID] [--library-id ID] [--format FORMAT] [--type A,B] [--limit N] [--modified-after DATE] [--modified-before DATE] [--time-sort default|newest|oldest] [--path-glob PATTERN]\n       linkly.mjs read ID [--offset N] [--limit N] [--column N] [--image-text none|abstract|full] [--include-image] [--annotations-offset N]\n       linkly.mjs outline DOC_ID [DOC_ID ...]\n       linkly.mjs grep PATTERN ID [-C N] [-i] [--mode count|content] [--offset N] [--limit N] [--before N] [--after N]\n       linkly.mjs list --scope folder|library|notes [--library NAME|local://ID] [--library-id ID] [--root-id ID] [--path RELATIVE] [--format FORMAT] [--type A,B] [--tags A,B] [--modified-after DATE] [--modified-before DATE] [--sort recent|oldest|name] [--snippet|--no-snippet] [--output-format json|markdown] [--offset N] [--limit N]\n       linkly.mjs explore [--library NAME|local://ID] [--library-id ID]\n       linkly.mjs find-paths --patterns A,B [--library NAME|local://ID] [--library-id ID] [--limit N]\n       linkly.mjs list-libraries\n       linkly.mjs note-save < input.json\n       linkly.mjs mcp\n\nGlobal: --json, --client NAME, --exit-code. Multiple IDs and stdin - work with read, grep and outline.\n       linkly.mjs status | doctor\nSet LINKLY_AGENT_TOKEN and optionally LINKLY_PORT (default 17861).\n');
    return;
  }
  if (command === 'mcp' && args.length === 0) return mcp();
  if (['status', 'doctor'].includes(command) && args.length === 0) {
    const value = await invoke('list_libraries', {});
    process.stdout.write(json ? `${JSON.stringify({ connected: true, libraries: value.libraries, _meta: value._meta })}\n` : `本地服务可用，已授权知识库 ${value.libraries.length} 个。\n`);
    return;
  }
  let name, input, ids;
  if (['outline', 'grep', 'read'].includes(command)) {
    name = command; input = {};
    if (command === 'grep') { input.pattern = args.shift(); if (!input.pattern) throw new ClientError('Missing pattern'); }
    ids = [];
    const fields = command === 'read' ? { '--offset': 'offset', '--limit': 'limit', '--column': 'column', '--image-text': 'image_text', '--annotations-offset': 'annotations_offset', '--output-format': 'output_format' }
      : command === 'grep' ? { '-C': 'context', '--before': 'before', '--after': 'after', '--offset': 'offset', '--limit': 'limit', '--mode': 'output_mode', '--output-format': 'output_format' } : { '--output-format': 'output_format' };
    while (args.length) {
      const flag = args.shift();
      if (flag === '-i' && command === 'grep') { input.case_insensitive = true; continue; }
      if (flag === '--include-image' && command === 'read') { input.include_image = true; continue; }
      if (Object.hasOwn(fields, flag)) {
        const field = fields[flag], value = args.shift();
        if (!value) throw new ClientError('Missing option value');
        if (['context', 'before', 'after', 'offset', 'limit', 'column', 'annotations_offset'].includes(field)) {
          if (!/^(0|[1-9][0-9]*)$/.test(value)) throw new ClientError('Invalid numeric option');
          input[field] = Number(value);
        } else input[field] = value;
      } else if (flag === '-' || !flag.startsWith('-')) ids.push(flag);
      else throw new ClientError('Invalid option');
    }
    if (ids.includes('-')) {
      if (ids.filter(id => id === '-').length !== 1) throw new ClientError('stdin may be specified once');
      const text = await readStdin();
      ids.splice(ids.indexOf('-'), 1, ...text.split(/\r?\n/).filter(Boolean));
    }
    if (!ids.length || ids.length > 1000) throw new ClientError('Invalid number of document IDs');
    for (const id of ids) validate(command === 'read' ? idSchema : safeIdSchema, id, 'doc_id');
  } else if (['list', 'explore', 'find-paths'].includes(command)) {
    name = command === 'find-paths' ? 'find_paths' : command; input = {};
    const fields = command === 'list'
      ? { '--scope': 'scope', '--library': 'library', '--library-id': 'library_id', '--root-id': 'root_id', '--path': 'path', '--format': 'format', '--type': 'doc_types', '--tags': 'tags', '--modified-after': 'modified_after', '--modified-before': 'modified_before', '--sort': 'sort', '--offset': 'offset', '--limit': 'limit', '--output-format': 'output_format' }
      : command === 'explore' ? { '--library': 'library', '--library-id': 'library_id' }
        : { '--patterns': 'patterns', '--library': 'library', '--library-id': 'library_id', '--limit': 'limit' };
    while (args.length) {
      const flag = args.shift();
      if (command === 'list' && (flag === '--snippet' || flag === '--no-snippet')) {
        input.snippet = flag === '--snippet';
        continue;
      }
      const value = args.shift();
      const field = Object.hasOwn(fields, flag) && fields[flag];
      if (!field || value === undefined || value === '') throw new ClientError(`Invalid ${command} option`);
      if (['library_id', 'root_id', 'offset', 'limit'].includes(field)) {
        if (!/^(0|[1-9][0-9]*)$/.test(value)) throw new ClientError(`Invalid ${command} option`);
        input[field] = Number(value);
      } else if (field === 'doc_types' || field === 'tags') {
        (input[field] ??= []).push(...value.split(',').map(item => item.trim()));
      } else input[field] = field === 'patterns' ? value.split(',') : value;
    }
  } else if (command === 'list-libraries' && args.length === 0) {
    name = 'list_libraries'; input = {};
  } else if (command === 'search' && args.length) {
    name = 'search'; input = { query: args.shift() };
    while (args.length) {
      const flag = args.shift(), value = args.shift();
      if (!value || !['--library', '--library-id', '--format', '--type', '--limit', '--modified-after', '--modified-before', '--time-sort', '--path-glob', '--scope', '--tags', '--output-format'].includes(flag)) throw new ClientError('Invalid search option');
      if (flag === '--library-id') {
        if (!/^[1-9][0-9]*$/.test(value)) throw new ClientError('Invalid library ID');
        input.library_id = Number(value);
      } else if (flag === '--library') input.library = value;
      else if (flag === '--type') (input.doc_types ??= []).push(...value.split(',').map(type => type.trim()));
      else if (flag === '--limit') {
        if (!/^[1-9][0-9]*$/.test(value)) throw new ClientError('Invalid search limit');
        input.limit = Number(value);
      }
      else if (flag === '--modified-after') input.modified_after = value;
      else if (flag === '--modified-before') input.modified_before = value;
      else if (flag === '--time-sort') input.time_sort = value;
      else if (flag === '--path-glob') input.path_glob = value;
      else if (flag === '--scope') input.scope = value;
      else if (flag === '--output-format') input.output_format = value;
      else if (flag === '--tags') (input.tags ??= []).push(...value.split(',').map(tag => tag.trim()));
      else input.format = value;
    }
  }
  else if (command === 'note-save' && args.length === 0) {
    name = 'note_save'; const text = await readStdin();
    try { input = JSON.parse(text); } catch { throw new ClientError('Expected JSON on stdin'); }
  } else throw new ClientError('Usage: linkly.mjs search | read | outline | grep | list | explore | find-paths | list-libraries | note-save | mcp');
  if (json) input.output_format = 'json';
  if (ids) {
    const format = input.output_format;
    if (format && !['json', 'markdown'].includes(format)) throw new ClientError('Invalid output format');
    if (name === 'outline') {
      const { output_format, ...rest } = input;
      if (output_format && !['json', 'markdown'].includes(output_format)) throw new ClientError('Invalid output format');
      const chunks = [];
      for (let i = 0; i < ids.length; i += 10) chunks.push(await invoke(name, { ...rest, doc_ids: ids.slice(i, i + 10) }));
      const value = { documents: chunks.flatMap(chunk => chunk.documents), _meta: chunks.at(-1)._meta };
      if (format === 'json' && ids.length > 1) {
        for (const document of value.documents) process.stdout.write(`${JSON.stringify({ ...document, _meta: value._meta })}\n`);
      } else process.stdout.write(`${outputText(name, input, value)}\n`);
    } else {
      let found = false;
      for (const id of ids) {
        const { output_format, ...rest } = input;
        const args = { ...rest, doc_id: id };
        const value = await invoke(name, args);
        if (name === 'grep' && value.total > 0) found = true;
        process.stdout.write(`${outputText(name, { ...args, output_format: format }, value)}\n`);
      }
      if (exitCode && name === 'grep' && !found) process.exitCode = 1;
    }
    return;
  }
  if (json && !['search', 'list'].includes(name)) delete input.output_format;
  const value = await invoke(name, input);
  process.stdout.write(`${json ? JSON.stringify(value) : outputText(name, input, value)}\n`);
  if (exitCode && ((name === 'search' && value.hits?.length === 0) || (name === 'list' && value.items?.length === 0) || (name === 'find_paths' && (value.directories ?? value.paths ?? value.results ?? []).length === 0))) process.exitCode = 1;
}

main().catch(error => { process.stderr.write(`${JSON.stringify(errorPayload(error))}\n`); const inputError = error.details?.status === 400 || (!error.details?.status && error.kind === 'input'); process.exitCode = inputError || process.argv.includes('--exit-code') ? 2 : 1; });
