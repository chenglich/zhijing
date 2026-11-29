<script setup lang="ts">
import { isActiveRun, type Session, type Snapshot } from '../types/chat'
const props = defineProps<{ activeId: string | null; refreshKey: number }>()
const emit = defineEmits<{ select: [id: string]; newChat: [] }>()
const sessions = ref<Session[]>([])
const error = ref('')
const loading = ref(false)
const editing = ref<Session | null>(null)
const deleting = ref<Session | null>(null)
const title = ref('')
const busy = ref(false)
let generation = 0
const groups = computed(() => {
  const result = new Map<string, Session[]>()
  for (const session of sessions.value) {
    const date = new Date(session.updated_at)
    const now = new Date(), today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
    const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime()
    const week = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 7).getTime()
    const month = new Date(now.getFullYear(), now.getMonth(), 1).getTime()
    const time = date.getTime()
    const key = Number.isNaN(time) ? '未知日期' : time >= today ? '今天' : time >= yesterday ? '昨天' : time >= week ? '过去 7 天' : time >= month ? '本月' : '更早'
    result.set(key, [...(result.get(key) ?? []), session])
  }
  return result
})
async function load() {
  const current = ++generation; loading.value = true
  try { const data = await $fetch<Session[]>('/api/v1/chat/sessions', { cache: 'no-store' }); if (current === generation) { sessions.value = data; error.value = '' } }
  catch { if (current === generation) error.value = '加载会话失败，请重试。' }
  finally { if (current === generation) loading.value = false }
}
function edit(session: Session) { editing.value = session; title.value = session.title; error.value = '' }
async function save() {
  if (!editing.value || !title.value.trim() || busy.value) return
  busy.value = true
  try { await $fetch(`/api/v1/chat/sessions/${encodeURIComponent(editing.value.id)}`, { method: 'PATCH', body: { title: title.value.trim(), revision: editing.value.revision } }); editing.value = null; await load() }
  catch { error.value = '重命名失败，会话可能已更新，请刷新后重试。' }
  finally { busy.value = false }
}
async function remove() {
  if (!deleting.value || busy.value) return
  busy.value = true
  const id = deleting.value.id
  try {
    const snapshot = await $fetch<Snapshot>(`/api/v1/chat/sessions/${encodeURIComponent(id)}`)
    for (const run of snapshot.runs.filter(isActiveRun)) await $fetch(`/api/v1/chat/runs/${encodeURIComponent(run.id)}/cancel`, { method: 'POST', body: {} })
    await $fetch(`/api/v1/chat/sessions/${encodeURIComponent(id)}`, { method: 'DELETE' })
    deleting.value = null
    if (props.activeId === id) emit('newChat')
    await load()
  } catch { error.value = '删除失败。如果会话仍在运行，请稍后重试。' }
  finally { busy.value = false }
}
watch(() => props.refreshKey, load, { immediate: true })
onBeforeUnmount(() => { generation++ })
</script>
<template>
  <section class="chat-history" aria-label="聊天历史" data-testid="chat-history">
    <div class="history-heading"><strong>聊天历史</strong><UButton icon="i-heroicons-plus" aria-label="新建聊天" data-testid="chat-new" @click="emit('newChat')" /></div>
    <p v-if="loading">加载中…</p><p v-if="error" role="alert">{{ error }} <UButton size="xs" @click="load">刷新</UButton></p>
    <p v-if="!loading && !sessions.length && !error" class="text-muted">暂无聊天记录</p>
    <div v-for="[date, items] in groups" :key="date" class="history-group"><small class="text-muted">{{ date }}</small>
      <div v-for="item in items" :key="item.id" class="history-row" data-testid="chat-history-item">
        <UButton class="history-title" :variant="activeId === item.id ? 'soft' : 'ghost'" :aria-current="activeId === item.id ? 'page' : undefined" :data-testid="`chat-session-${item.id}`" @click="emit('select', item.id)">{{ item.title || '新聊天' }}</UButton>
        <UButton data-testid="chat-history-rename" icon="i-heroicons-pencil-square" variant="ghost" size="xs" :aria-label="`重命名 ${item.title}`" @click="edit(item)" />
        <UButton data-testid="chat-history-delete" icon="i-heroicons-trash" color="error" variant="ghost" size="xs" :aria-label="`删除 ${item.title}`" @click="deleting = item; error = ''" />
      </div>
    </div>
    <UModal :open="!!editing" title="重命名聊天" :dismissible="!busy" :close="!busy" @update:open="!$event && !busy && (editing = null)"><template #body><UInput v-model="title" aria-label="聊天名称" @keydown.enter="save" /><p v-if="error" role="alert">{{ error }}</p></template><template #footer><UButton :loading="busy" :disabled="!title.trim()" @click="save">保存</UButton></template></UModal>
    <UModal :open="!!deleting" title="删除聊天" :dismissible="!busy" :close="!busy" @update:open="!$event && !busy && (deleting = null)"><template #body><p>删除“{{ deleting?.title }}”及其聊天记录？运行中的回答会先停止，原始文件不会删除。</p><p v-if="error" role="alert">{{ error }}</p></template><template #footer><UButton color="error" :loading="busy" @click="remove">删除聊天</UButton></template></UModal>
  </section>
</template>
<style scoped>
.chat-history { min-width: 0; } .history-heading,.history-row { display:flex; align-items:center; gap:.2rem; } .history-heading { justify-content:space-between; } .history-group { margin-top:.8rem; } .history-title { flex:1; min-width:0; overflow:hidden; } .history-row { margin-top:.2rem; }
</style>
