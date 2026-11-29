<script setup lang="ts">
type Action = "rebuild" | "optimize"
interface Details {
  data_dir: string
  disk_bytes: number | null
  action: Action | null
  status: "idle" | "queued" | "running" | "completed" | "failed"
  error: string | null
}

const endpoint = "/api/v1/index/maintenance"
const props = defineProps<{ paused: boolean }>()
const details = ref<Details | null>(null)
const error = ref("")
const sending = ref(false)
const showRebuild = ref(false)
let opener: HTMLElement | null = null
const heading = ref<HTMLElement | null>(null)
const active = computed(() => sending.value || details.value?.status === "queued" || details.value?.status === "running")
const statuses = { idle: "空闲", queued: "等待执行", running: "处理中", completed: "已完成", failed: "失败" }
const actions = { optimize: "优化", rebuild: "重建" }
let refresh: ReturnType<typeof setInterval>
let latest = 0

async function load() {
  const request = ++latest
  try {
    const current = await $fetch<Details>(endpoint)
    if (request === latest) details.value = current
  } catch {
    if (request === latest && !details.value) error.value = "无法读取索引维护状态。"
  }
}

async function start(action: Action) {
  if (active.value || (action === "rebuild" && props.paused)) return
  sending.value = true
  error.value = ""
  try {
    await $fetch(endpoint, { method: "POST", body: { action } })
    showRebuild.value = false
    await load()
  } catch (cause) {
    const data = typeof cause === "object" && cause !== null && "data" in cause ? cause.data : null
    error.value = typeof data === "object" && data !== null && "message" in data && typeof data.message === "string" ? data.message : "无法启动维护。"
    showRebuild.value = false
  } finally {
    sending.value = false
  }
}

function openRebuild(event: MouseEvent) {
  opener = event.currentTarget instanceof HTMLElement ? event.currentTarget : null
  showRebuild.value = true
}
function restoreFocus(event: Event) {
  event.preventDefault()
  if (opener && !opener.matches(":disabled")) opener.focus()
  else heading.value?.focus()
}

onMounted(() => {
  void load()
  refresh = setInterval(load, 1000)
})
onUnmounted(() => clearInterval(refresh))
</script>

<template>
  <section class="maintenance">
    <h2 ref="heading" tabindex="-1">索引数据</h2>
    <div class="card">
      <strong>数据目录</strong>
      <p>{{ details?.data_dir ?? "正在读取…" }}</p>
      <p>磁盘占用 {{ details?.disk_bytes == null ? "—" : (details.disk_bytes / 1048576).toFixed(2) + " MiB" }}</p>
    </div>
    <h2>维护</h2>
    <div class="card">
      <div class="item">
        <div><strong>索引存储优化</strong><p>整理全文索引并回收废弃索引文件。</p></div>
        <UButton type="button" :disabled="active || !details" @click="start('optimize')">优化</UButton>
      </div>
      <div class="item">
        <div><strong>完全重建索引</strong><p>重新扫描和处理正文。期间正文结果会逐步恢复。</p></div>
        <UButton type="button" color="error" :disabled="active || !details || paused" @click="openRebuild">重建…</UButton>
      </div>
      <p v-if="paused">请先恢复正文处理，再重建索引。</p>
      <p v-if="details?.action" role="status" data-testid="maintenance-status">{{ actions[details.action] }}{{ statuses[details.status] }}</p>
      <p v-if="error || details?.error" role="alert">{{ error || details?.error }}</p>
    </div>
    <UModal :open="showRebuild" title="完全重建索引" :dismissible="!sending" :close="!sending" :content="{ onCloseAutoFocus: restoreFocus }" @update:open="!sending && (showRebuild = $event)">
      <template #body>
        <p>已提取的正文会重新处理。磁盘上的原件保留。</p>
        <div class="item">
          <UButton type="button" :disabled="sending" @click="showRebuild = false">取消</UButton>
          <UButton type="button" color="error" :disabled="sending" @click="start('rebuild')">确认重建</UButton>
        </div>
      </template>
    </UModal>
  </section>
</template>

<style scoped>
.maintenance { display: grid; gap: 12px; }
.maintenance h2 { margin: 0; font-size: 1rem; }
.maintenance p { margin: 7px 0; color: var(--ui-text-muted); overflow-wrap: anywhere; }
.card { display: grid; gap: 10px; padding: 16px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.item { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.item + .item { padding-top: 10px; border-top: 1px solid var(--ui-border); }
</style>
