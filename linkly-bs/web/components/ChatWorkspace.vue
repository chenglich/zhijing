<script setup lang="ts">
import { isActiveRun, mentionKey, mentionLabel, type Accepted, type Citation, type EventPage, type Mention, type MentionOption, type Message, type ModelConfig, type Run, type Session, type Snapshot } from '../types/chat'
const props = defineProps<{ sessionId: string | null; initialMentions: Mention[]; seedKey: number }>()
const emit = defineEmits<{ sessionCreated: [id: string]; changed: []; openCitation: [id: string]; openRead: [id: string] }>()
const base = '/api/v1/chat'
const snapshot = ref<Snapshot | null>(null), draft = ref(''), mentions = ref<Mention[]>([]), labels = ref<Record<string, string>>({}), error = ref('')
const evidenceOpen = ref(true)
const loading = ref(false), sending = ref(false), mentionOpen = ref(false), mentionQuery = ref(''), options = ref<MentionOption[]>([]), mentionLoading = ref(false)
const modelOpen = ref(false), model = ref<ModelConfig | null>(null), modelDraft = ref<{ revision: number; enabled: boolean; endpoint: string; model: string } | null>(null), modelBusy = ref(false), modelError = ref('')
let generation = 0, mentionGeneration = 0, currentSession: string | null = null
let controller: AbortController | null = null
let activeSeed: number | null = null
let createRequestId = crypto.randomUUID()
type Submission = {request_id: string; expected_session_revision: number; message: string; mentions: Mention[]; retry_of?: string}
let pendingSubmission: {sessionId: string; key: string; body: Submission} | null = null
type Part = {kind: 'text'; text: string} | {kind: 'citation'; citation: Citation}
function messageParts(message: Message): Part[] {
  const citations = snapshot.value?.citations.filter(c => c.message_id === message.id) ?? []
  const parts: Part[] = []; let position = 0
  while (position < message.body.length) {
    let found: Citation | null = null; let at = message.body.length
    for (const citation of citations) { const index = message.body.indexOf(citation.key, position); if (index >= 0 && index < at) { at = index; found = citation } }
    if (!found) { parts.push({kind: 'text', text: message.body.slice(position)}); break }
    if (at > position) parts.push({kind: 'text', text: message.body.slice(position, at)})
    parts.push({kind: 'citation', citation: found}); position = at + found.key.length
  }
  return parts
}
function handleComposerKey(event: KeyboardEvent) {
  if (event.key !== '@' || !(event.target instanceof HTMLTextAreaElement)) return
  const input = event.target, before = input.value.slice(0, input.selectionStart)
  if (!before || /\s$/.test(before)) { event.preventDefault(); mentionQuery.value = ''; mentionOpen.value = true }
}
function workspaceKey(event: KeyboardEvent) {
  if ((event.metaKey || event.ctrlKey) && event.altKey && event.key.toLowerCase() === 'b') { event.preventDefault(); evidenceOpen.value = !evidenceOpen.value }
}

const active = computed(() => snapshot.value?.runs.find(isActiveRun) ?? null)
const lastUsage = computed(() => [...(snapshot.value?.runs ?? [])].reverse().find(run => run.usage)?.usage ?? null)
function label(m: Mention) { return labels.value[mentionKey(m)] ?? mentionLabel(m) }
function pretty(value: unknown) { return JSON.stringify(value, null, 2) ?? '' }
function cancelPolling() { controller?.abort(); controller = null }
async function refresh(id: string, version: number) {
  const data = await $fetch<Snapshot>(`${base}/sessions/${encodeURIComponent(id)}`, { cache: 'no-store' })
  if (version !== generation || currentSession !== id) return null
  snapshot.value = data; return data
}
async function poll(id: string, run: Run, version: number) {
  cancelPolling(); const local = new AbortController(); controller = local; let cursor = run.cursor
  try {
    while (!local.signal.aborted && version === generation && currentSession === id) {
      const page = await $fetch<EventPage>(`${base}/runs/${encodeURIComponent(run.id)}/events`, { query: { after: cursor, limit: 100, wait_ms: 1000 }, signal: local.signal, cache: 'no-store' })
      if (version !== generation || currentSession !== id) return
      cursor = page.next_cursor
      if (page.events.length || page.terminal) { const updated = await refresh(id, version); if (!updated) return; cursor = updated.runs.find(item => item.id === run.id)?.cursor ?? cursor; emit('changed') }
      if (page.terminal) return
      if (!page.events.length) await new Promise(resolve => setTimeout(resolve, 250))
    }
  } catch { if (!local.signal.aborted && version === generation) error.value = '连接中断，回答可能仍在后台运行。请刷新会话恢复。' }
}
async function openSession(id: string | null) {
  const version = ++generation; cancelPolling(); currentSession = id; snapshot.value = null; error.value = ''; sending.value = false
  if (!id) { loading.value = false; return }
  loading.value = true
  try { const data = await refresh(id, version); const run = data?.runs.find(isActiveRun); if (run) void poll(id, run, version) }
  catch { if (version === generation) error.value = '加载会话失败，请重试。' }
  finally { if (version === generation) loading.value = false }
}
async function ensureSession(version: number) {
  if (currentSession) return currentSession
  const session = await $fetch<Session>(`${base}/sessions`, { method: 'POST', body: { request_id: createRequestId } })
  if (version !== generation) return null
  currentSession = session.id; emit('sessionCreated', session.id); emit('changed'); return session.id
}
async function submit(retry?: Message, retryRunId?: string) {
  if (sending.value || active.value) return
  const text = retry?.body ?? draft.value.trim(); if (!text) return
  if (!retry && text === '/compact') { await compact(); return }
  const selected = retry?.mentions ?? [...mentions.value], version = generation; sending.value = true; error.value = ''
  try {
    const id = await ensureSession(version); if (!id || version !== generation) return
    const current = snapshot.value ?? await refresh(id, version); if (!current) return
    const key = JSON.stringify({text, selected, retryRunId})
    if (!pendingSubmission || pendingSubmission.sessionId !== id || pendingSubmission.key !== key) pendingSubmission = {sessionId: id, key, body: {request_id: crypto.randomUUID(), expected_session_revision: current.session.revision, message: text, mentions: selected, ...(retryRunId ? {retry_of: retryRunId} : {})}}
    const accepted = await $fetch<Accepted>(`${base}/sessions/${encodeURIComponent(id)}/runs`, { method: 'POST', body: pendingSubmission.body })
    if (version !== generation || currentSession !== id) return
    pendingSubmission = null
    if (!retry) { draft.value = ''; mentions.value = [] }
    const next = await refresh(id, version); emit('changed'); const run = next?.runs.find(item => item.id === accepted.run_id); if (run && isActiveRun(run)) void poll(id, run, version)
  } catch (cause) { if (version === generation) { if (typeof cause === 'object' && cause !== null && 'statusCode' in cause && typeof cause.statusCode === 'number' && cause.statusCode >= 400 && cause.statusCode < 500) pendingSubmission = null; error.value = '发送结果未确认。可以重试同一条消息，或刷新会话核对已保存记录。' } }
  finally { if (version === generation) sending.value = false }
}
async function compact() {
  if (sending.value || active.value || !currentSession || !snapshot.value) return
  const id = currentSession, version = generation; sending.value = true; error.value = ''
  try { const accepted = await $fetch<Accepted>(`${base}/sessions/${encodeURIComponent(id)}/compact`, { method: 'POST', body: { request_id: crypto.randomUUID(), expected_session_revision: snapshot.value.session.revision } }); if (version !== generation) return; if (draft.value.trim() === '/compact') draft.value = ''; const next = await refresh(id, version); emit('changed'); const run = next?.runs.find(item => item.id === accepted.run_id); if (run && isActiveRun(run)) void poll(id, run, version) }
  catch { if (version === generation) error.value = '压缩上下文失败，请刷新后重试。' }
  finally { if (version === generation) sending.value = false }
}
async function stop() { const run = active.value, id = currentSession, version = generation; if (!run || !id) return; try { await $fetch(`${base}/runs/${encodeURIComponent(run.id)}/cancel`, { method: 'POST', body: {} }); if (version === generation) { await refresh(id, version); emit('changed') } } catch { if (version === generation) error.value = '停止失败，请重试。' } }
function retryMessage(run: Run) { return snapshot.value?.messages.find(message => message.id === run.user_message_id) }
async function exportMessage(message: Message, format: 'markdown' | 'html') {
  const version = generation
  try { const data = await $fetch<{ filename: string; mime: string; content: string }>(`${base}/messages/${encodeURIComponent(message.id)}/export`, { query: { format } }); if (version !== generation) return; const url = URL.createObjectURL(new Blob([data.content], { type: data.mime })); const anchor = document.createElement('a'); anchor.href = url; anchor.download = data.filename; anchor.click(); URL.revokeObjectURL(url) }
  catch { if (version === generation) error.value = '导出失败，请重试。' }
}
async function loadMentions() {
  const version = ++mentionGeneration; mentionLoading.value = true
  try { const data = await $fetch<{ libraries: MentionOption[]; files: MentionOption[]; folders: MentionOption[] }>(`${base}/mentions`, { query: { q: mentionQuery.value.trim() } }); if (version === mentionGeneration && mentionOpen.value) options.value = [...data.libraries, ...data.files, ...data.folders] }
  catch { if (version === mentionGeneration) { options.value = []; error.value = '加载资料建议失败。' } }
  finally { if (version === mentionGeneration) mentionLoading.value = false }
}
function addMention(option: MentionOption) { const { label: text, ...item } = option; labels.value[mentionKey(item)] = text; if (!mentions.value.some(existing => mentionKey(existing) === mentionKey(item))) mentions.value.push(item) }
function applyModel(config: ModelConfig) { model.value = config; modelDraft.value = { revision: config.revision, enabled: config.enabled, endpoint: config.endpoint, model: config.model } }
async function openModel() { modelOpen.value = true; modelError.value = ''; modelBusy.value = true; try { const config = await $fetch<ModelConfig>(`${base}/models`); if (modelOpen.value) applyModel(config) } catch { modelError.value = '加载模型配置失败。' } finally { modelBusy.value = false } }
async function saveModel() { if (!modelDraft.value || modelBusy.value) return; modelBusy.value = true; modelError.value = ''; try { applyModel(await $fetch<ModelConfig>(`${base}/models`, { method: 'PUT', body: modelDraft.value })) } catch { modelError.value = '保存失败，请检查地址、模型名称或刷新配置。' } finally { modelBusy.value = false } }
async function checkModel() { if (modelBusy.value) return; modelBusy.value = true; modelError.value = ''; try { applyModel(await $fetch<ModelConfig>(`${base}/models/check`, { method: 'POST', body: {} })) } catch { modelError.value = '检查失败，请重试。' } finally { modelBusy.value = false } }
watch([() => props.sessionId, () => props.seedKey], ([id, seed]) => {
  const fresh = seed !== activeSeed; activeSeed = seed
  if (fresh) { draft.value = ''; mentions.value = [...props.initialMentions]; pendingSubmission = null; createRequestId = crypto.randomUUID() }
  if (fresh || id !== currentSession) void openSession(id)
}, { immediate: true })
watch(mentionQuery, () => { if (mentionOpen.value) void loadMentions() })
watch(mentionOpen, value => { if (value) void loadMentions(); else mentionGeneration++ })
onMounted(() => window.addEventListener('keydown', workspaceKey))
onBeforeUnmount(() => { generation++; mentionGeneration++; cancelPolling(); window.removeEventListener('keydown', workspaceKey) })
</script>
<template>
  <section :class="['chat-workspace', {'without-evidence': !evidenceOpen}]" aria-label="聊天工作区" data-testid="chat-workspace">
    <main class="conversation">
      <header class="chat-header"><div><h2>{{ snapshot?.session.title || '新聊天' }}</h2><small class="text-muted">{{ lastUsage ? `最近一次：输入 ${lastUsage.prompt_tokens}，输出 ${lastUsage.completion_tokens} token${lastUsage.context_length ? `，上下文上限 ${lastUsage.context_length}` : ''}` : '上下文用量未知' }}</small></div><div class="actions"><UButton icon="i-heroicons-view-columns" :aria-expanded="evidenceOpen" @click="evidenceOpen = !evidenceOpen">{{ evidenceOpen ? '收起工作区' : '展开工作区' }}</UButton><UButton icon="i-heroicons-cog-6-tooth" data-testid="chat-models-open" @click="openModel">模型配置</UButton><UButton icon="i-heroicons-archive-box" :disabled="!snapshot || !!active || sending" @click="compact">压缩上下文</UButton></div></header>
      <p v-if="loading">加载中…</p><p v-if="error" role="alert">{{ error }} <UButton size="xs" @click="openSession(currentSession)">刷新</UButton></p>
      <div class="messages" aria-live="polite">
        <p v-if="!loading && !snapshot?.messages.length" class="text-muted">输入问题开始聊天。可以添加资料作为本条消息的建议范围。</p>
        <article v-for="message in snapshot?.messages" :key="message.id" class="message" data-testid="chat-message"><strong>{{ message.role === 'user' ? '你' : '助手' }}</strong><p v-if="message.mentions.length" class="text-muted">建议资料：{{ message.mentions.map(label).join('、') }}</p><div class="message-body"><template v-for="(part, index) in messageParts(message)" :key="index"><span v-if="part.kind === 'text'">{{ part.text }}</span><UButton v-else size="xs" variant="soft" icon="i-heroicons-book-open" :aria-label="`查看引用 ${part.citation.title}`" @click="emit('openCitation', part.citation.id)">{{ part.citation.title }}</UButton></template><span v-if="!message.body && message.role === 'assistant'">{{ snapshot?.runs.some(r => r.id === message.run_id && isActiveRun(r)) ? '正在生成…' : '未生成回复内容' }}</span></div>
          <div class="actions"><UButton v-for="citation in snapshot?.citations.filter(item => item.message_id === message.id)" :key="citation.id" size="xs" icon="i-heroicons-book-open" data-testid="chat-citation" @click="emit('openCitation', citation.id)">{{ citation.title }} {{ citation.start_line }}–{{ citation.end_line }}</UButton><template v-if="message.role === 'assistant'"><UButton size="xs" variant="ghost" @click="exportMessage(message, 'markdown')">下载 Markdown</UButton><UButton size="xs" variant="ghost" @click="exportMessage(message, 'html')">下载 HTML</UButton></template></div>
          <template v-if="message.run_id"><details v-if="snapshot?.tools.some(tool => tool.run_id === message.run_id)" :open="snapshot?.runs.some(r => r.id === message.run_id && isActiveRun(r))" data-testid="chat-tool"><summary>工具过程</summary><div v-for="tool in snapshot?.tools.filter(item => item.run_id === message.run_id)" :key="tool.id"><strong>{{ tool.name }} · {{ tool.status }}</strong><pre>{{ pretty(tool.input) }}</pre><pre v-if="tool.result !== null">{{ pretty(tool.result) }}</pre></div></details><div v-for="run in snapshot?.runs.filter(item => item.id === message.run_id)" :key="run.id"><p v-if="run.error_message" role="alert">{{ run.error_message }}</p><UButton v-if="['failed', 'cancelled', 'interrupted'].includes(run.state) && retryMessage(run)" size="xs" icon="i-heroicons-arrow-path" data-testid="chat-retry" :disabled="!!active || sending" @click="submit(retryMessage(run), run.id)">重试</UButton></div></template>
        </article><details v-if="snapshot?.compactions.length"><summary>上下文摘要</summary><pre v-for="item in snapshot.compactions" :key="item.id">{{ item.summary }}</pre></details>
      </div>
      <div class="composer"><div v-if="mentions.length" class="actions"><UButton v-for="item in mentions" :key="mentionKey(item)" size="xs" trailing-icon="i-heroicons-x-mark" data-testid="chat-mention-chip" :aria-label="`移除 ${label(item)}`" @click="mentions = mentions.filter(m => mentionKey(m) !== mentionKey(item))">{{ label(item) }}</UButton></div><UTextarea v-model="draft" :rows="3" autoresize placeholder="输入问题，或输入 /compact 压缩上下文" aria-label="聊天消息" data-testid="chat-input" @keydown="handleComposerKey" @keydown.meta.enter.prevent="submit()" @keydown.ctrl.enter.prevent="submit()" /><div class="composer-actions"><UButton icon="i-heroicons-at-symbol" @click="mentionOpen = true">添加资料</UButton><span class="text-muted">⌘ / Ctrl + Enter 发送</span><UButton v-if="active" color="error" icon="i-heroicons-stop" data-testid="chat-stop" @click="stop">停止</UButton><UButton v-else icon="i-heroicons-paper-airplane" :loading="sending" :disabled="!draft.trim()" data-testid="chat-send" @click="submit()">发送</UButton></div></div>
    </main>
    <aside v-if="evidenceOpen" class="evidence" aria-label="引用和读过的文件"><h3>引用</h3><p v-if="!snapshot?.citations.length" class="text-muted">暂无引用</p><UButton v-for="citation in snapshot?.citations" :key="citation.id" variant="ghost" icon="i-heroicons-book-open" @click="emit('openCitation', citation.id)">{{ citation.title }} · {{ citation.start_line }}–{{ citation.end_line }}</UButton><h3>读过的文件</h3><p v-if="!snapshot?.reads.length" class="text-muted">暂无读取记录</p><UButton v-for="read in snapshot?.reads" :key="read.id" variant="ghost" data-testid="chat-read-file" @click="emit('openRead', read.id)">{{ read.title }} · {{ read.start_line }}–{{ read.end_line }}</UButton></aside>
    <UModal v-model:open="mentionOpen" title="添加资料建议" description="选择的资料仅用于本条消息，不会自动限制搜索范围。"><template #body><UInput v-model="mentionQuery" aria-label="搜索资料" placeholder="输入文件或文件夹名称" data-testid="chat-mention-input" autofocus /><p v-if="mentionLoading">加载中…</p><p v-else-if="!options.length" class="text-muted">没有匹配的资料</p><div class="mention-list"><UButton v-for="option in options" :key="mentionKey(option)" variant="ghost" data-testid="chat-mention-option" :disabled="mentions.some(item => mentionKey(item) === mentionKey(option))" @click="addMention(option)">{{ option.label }} · {{ option.kind === 'library' ? '库' : option.kind === 'document' ? '文档' : '文件夹' }}</UButton></div></template><template #footer><UButton @click="mentionOpen = false">完成</UButton></template></UModal>
    <UModal :open="modelOpen" title="聊天模型配置" :dismissible="!modelBusy" :close="!modelBusy" @update:open="!$event && !modelBusy && (modelOpen = false)"><template #body><div v-if="modelDraft" class="model-form"><UCheckbox v-model="modelDraft.enabled" label="启用本地聊天模型" /><label>本地 Ollama 地址<UInput v-model="modelDraft.endpoint" aria-label="本地 Ollama 地址" /></label><label>模型名称<UInput v-model="modelDraft.model" aria-label="模型名称" /></label><p>状态：{{ model?.status }}<template v-if="model?.context_length"> · 上下文 {{ model.context_length }}</template></p><p v-if="model?.error" role="alert">{{ model.error }}</p><p class="text-muted">先保存配置，再检查模型是否支持工具调用。</p></div><p v-if="modelError" role="alert">{{ modelError }}</p></template><template #footer><UButton :loading="modelBusy" :disabled="!modelDraft" @click="saveModel">保存</UButton><UButton :disabled="modelBusy || !modelDraft" @click="checkModel">检查模型</UButton><UButton :disabled="modelBusy" @click="openModel">重新加载</UButton></template></UModal>
  </section>
</template>
<style scoped>
.chat-workspace.without-evidence { grid-template-columns:minmax(0,1fr); }
.chat-workspace { display:grid; grid-template-columns:minmax(0,1fr) minmax(12rem,17rem); height:100%; min-height:0; gap:1rem; } .conversation { display:flex; flex-direction:column; min-width:0; min-height:0; } .chat-header,.composer-actions,.actions { display:flex; align-items:center; gap:.5rem; flex-wrap:wrap; } .chat-header,.composer-actions { justify-content:space-between; } .chat-header { padding:.6rem 0; } h2,h3 { font-weight:600; } .messages { flex:1; overflow:auto; padding:1rem 0; } .message { padding:.8rem; margin-bottom:.8rem; border:1px solid var(--ui-border); border-radius:var(--ui-radius); } .message-body,pre { white-space:pre-wrap; overflow-wrap:anywhere; } pre { font-size:.8rem; } .composer { display:grid; gap:.5rem; padding:.7rem 0; } .evidence { overflow:auto; border-left:1px solid var(--ui-border); padding:1rem; display:flex; flex-direction:column; align-items:flex-start; gap:.5rem; } .evidence h3 { margin-top:.8rem; } .mention-list,.model-form { display:flex; flex-direction:column; align-items:stretch; gap:.6rem; margin-top:.6rem; } .model-form label { display:grid; gap:.3rem; } @media(max-width:800px) { .chat-workspace { grid-template-columns:minmax(0,1fr); } .evidence { border-left:0; border-top:1px solid var(--ui-border); max-height:12rem; } }
</style>
