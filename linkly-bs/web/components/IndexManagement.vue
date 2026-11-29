<script setup lang="ts">
interface IndexStatus {
  discovered: number
  pending: number
  processed: number
  failed: number
  paused: boolean
}

interface Failure {
  id: number
  title: string
  path: string
  reason: string
}

const props = defineProps<{ status: IndexStatus | null; actionBusy: boolean; roots: { id: number | string; path: string }[]; initialTab?: "status" | "rules" }>()
const emit = defineEmits<{ toggle: []; changed: []; back: [] }>()
const tab = ref<"status" | "failures" | "rules" | "advanced">(props.initialTab ?? "status")
const failures = ref<Failure[]>([])
const error = ref("")
const loading = ref(false)
const retrying = ref<number | null>(null)
interface Metrics {
  discovered: number; pending: number; processed: number; failed: number
  formats: { extension: string; count: number }[]
  coverage: { filename: number; fulltext: number; semantic: number; outline: number }
  semantic: { enabled: boolean; status: string }; sampled_at: string; updated_at: string | null
}
const metrics = ref<Metrics | null>(null)
const resourceRuntime = ref<{ enhancements_paused: boolean; pause_reason: string | null } | null>(null)
function lastUpdate(value: string | null) {
  if (!value) return "尚未完成"
  const seconds = Math.max(0, (Date.now() - Date.parse(value)) / 1000)
  if (seconds < 60) return "刚刚"
  if (seconds < 3600) return Math.floor(seconds / 60) + " 分钟前"
  if (seconds < 86400) return Math.floor(seconds / 3600) + " 小时前"
  return Math.floor(seconds / 86400) + " 天前"
}
const metricsError = ref("")
const metricsLoading = ref(true)
const colors = ["var(--ui-primary)", "var(--ui-secondary)", "var(--ui-success)", "var(--ui-info)", "var(--ui-warning)", "var(--ui-error)", "color-mix(in srgb, var(--ui-primary) 60%, var(--ui-bg))", "color-mix(in srgb, var(--ui-secondary) 60%, var(--ui-bg))"]
const percent = (count: number, total: number) => total > 0 ? Math.max(0, Math.min(100, count / total * 100)) : 0
const number = (n: number) => n.toLocaleString("zh-CN")
const ringStyle = computed(() => {
  if (!metrics.value || !metrics.value.discovered) return { background: "var(--ui-bg-muted)" }
  const success = percent(metrics.value.processed, metrics.value.discovered)
  const pending = percent(metrics.value.pending, metrics.value.discovered)
  return { background: `conic-gradient(var(--ui-primary) 0 ${success}%, var(--ui-text-dimmed) ${success}% ${success + pending}%, var(--ui-border) ${success + pending}% 100%)` }
})
async function loadMetrics() {
  try { metrics.value = await $fetch<Metrics>("/api/v1/index/metrics", { cache: "no-store" }); metricsError.value = "" }
  catch { metricsError.value = "无法读取索引统计，请稍后重试。" }
  finally { metricsLoading.value = false }
}
let metricsTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => { loadMetrics(); metricsTimer = setInterval(loadMetrics, 5000) })
onUnmounted(() => { if (metricsTimer) clearInterval(metricsTimer) })

async function loadFailures() {
  if (tab.value !== "failures" || loading.value) return
  loading.value = true
  error.value = ""
  try {
    failures.value = await $fetch<Failure[]>("/api/v1/index/failures")
  } catch {
    error.value = "无法读取失败记录。"
  } finally {
    loading.value = false
  }
}

async function retry(id: number) {
  retrying.value = id
  try {
    await $fetch(`/api/v1/index/failures/${id}/retry`, { method: "POST" })
    failures.value = failures.value.filter((item) => item.id !== id)
    emit("changed")
  } catch {
    error.value = "重试请求失败。"
  } finally {
    retrying.value = null
  }
}

watch([tab, () => props.status], loadFailures)
</script>

<template>
  <section class="index-page">
    <UButton type="button" class="back" variant="ghost" icon="i-heroicons-arrow-left" aria-label="返回" @click="emit('back')">返回</UButton>
    <nav class="tabs" aria-label="索引管理页签">
      <UButton :variant="tab === 'status' ? 'soft' : 'ghost'" :aria-current="tab === 'status' ? 'page' : undefined" @click="tab = 'status'">索引</UButton>
      <UButton :variant="tab === 'rules' ? 'soft' : 'ghost'" :aria-current="tab === 'rules' ? 'page' : undefined" @click="tab = 'rules'">规则</UButton>
      <UButton aria-label="无法解析" :variant="tab === 'failures' ? 'soft' : 'ghost'" :aria-current="tab === 'failures' ? 'page' : undefined" @click="tab = 'failures'">无法解析<span v-if="status && status.failed > 0" class="tab-count" aria-hidden="true">{{ number(status.failed) }}</span></UButton>
      <UButton :variant="tab === 'advanced' ? 'soft' : 'ghost'" :aria-current="tab === 'advanced' ? 'page' : undefined" @click="tab = 'advanced'">高级</UButton>
    </nav>

    <template v-if="tab === 'status'">
      <h2>状态</h2>
      <div class="cards" data-testid="index-metrics">
        <article class="run-card">
          <h3>{{ status ? (status.paused ? "已暂停" : status.pending ? "处理中" : "监控中") : "准备中" }}</h3>
          <p v-if="metrics" data-testid="index-last-update" :title="metrics.updated_at ?? undefined">最后更新 {{ lastUpdate(metrics.updated_at) }}</p>
          <UButton type="button" :data-testid="status?.paused ? 'resume-index' : 'pause-index'" :disabled="!status || actionBusy" @click="emit('toggle')">{{ status?.paused ? "恢复正文处理" : "暂停正文处理" }}</UButton>
        </article>
        <article class="formats-card">
          <h3>已管理 {{ metrics ? number(metrics.discovered) : "—" }} 个文件</h3>
          <template v-if="metrics">
            <div class="format-bar" data-testid="index-format-bar"><span v-for="(format, i) in metrics.formats" :key="format.extension" :style="{ width: percent(format.count, metrics.discovered) + '%', background: colors[i % colors.length] }" /></div>
            <div v-if="metrics.formats.length" class="legend"><span v-for="(format, i) in metrics.formats" :key="format.extension"><i :style="{ background: colors[i % colors.length] }" />{{ format.extension || '无扩展名' }} {{ number(format.count) }}</span></div>
            <p v-else>暂无已管理文件</p>
          </template>
        </article>
        <article>
          <h3>文件解析</h3>
          <div v-if="metrics" class="parse-content">
            <div class="ring" data-testid="index-parse-ring" :style="ringStyle"><div><strong>{{ number(metrics.discovered) }}</strong><small>个文档</small></div></div>
            <div class="parse-legend"><span>解析成功 <strong>{{ number(metrics.processed) }}</strong></span><span>待处理 <strong>{{ number(metrics.pending) }}</strong></span><UButton type="button" variant="ghost" trailing-icon="i-heroicons-arrow-right" @click="tab = 'failures'">无法解析 <strong>{{ number(metrics.failed) }}</strong></UButton></div>
          </div>
        </article>
        <article>
          <h3>搜索质量</h3>
          <div v-if="metrics" class="coverage" data-testid="index-coverage"><div v-for="item in [{label:'文件名搜索', value:metrics.coverage.filename}, {label:'全文搜索', value:metrics.coverage.fulltext}, {label:'语义搜索', value:metrics.coverage.semantic}, {label:'大纲索引', value:metrics.coverage.outline}]" :key="item.label"><span>{{ item.label }}</span><UProgress :model-value="percent(item.value, metrics.discovered)" :aria-label="item.label" /><strong>{{ number(item.value) }}</strong></div></div>
        </article>
      </div>
      <p v-if="metricsLoading">正在读取索引统计…</p>
      <p v-if="metricsError" role="alert">{{ metricsError }} <UButton type="button" @click="loadMetrics">重试</UButton></p>
      <IndexEnhancements :resource-paused="resourceRuntime?.enhancements_paused ?? false" />
      <IndexStrategy @runtime="resourceRuntime = $event" />
    </template>

    <IndexRules v-else-if="tab === 'rules'" :roots="roots" @changed="emit('changed')" />

    <IndexMaintenance v-else-if="tab === 'advanced'" :paused="status?.paused ?? false" />

    <template v-else>
      <h2>无法解析</h2>
      <p>这些文件仍可通过文件名搜索。修复文件后可重试正文处理。</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-if="loading && !failures.length">正在读取…</p>
      <p v-else-if="!failures.length" data-testid="no-index-failures">没有解析失败的文件</p>
      <ul v-else class="failure-list">
        <li v-for="item in failures" :key="item.id" data-testid="index-failure">
          <div><strong>{{ item.title }}</strong><small>{{ item.path }}</small><span>{{ item.reason }}</span></div>
          <UButton type="button" :disabled="retrying !== null" @click="retry(item.id)">重试</UButton>
        </li>
      </ul>
    </template>
  </section>
</template>

<style scoped>
.index-page { display: grid; gap: 18px; }
.index-page h2, .index-page h3, .index-page p { margin: 0; }
.back { justify-self: start; }
.tabs { display: flex; gap: 6px; padding-bottom: 12px; border-bottom: 1px solid var(--ui-border); }
.tab-count { margin-left: 5px; padding: 1px 6px; border-radius: var(--ui-radius); background: var(--ui-bg-accented); font-size: 11px; }
.cards { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 12px; }
.cards article, .failure-list li { display: grid; gap: 9px; padding: 15px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.cards article { grid-column: span 2; }
.cards .run-card { grid-column: span 1; }
.cards .formats-card { grid-column: span 3; }
.run-card { background: color-mix(in srgb, var(--ui-success) 10%, var(--ui-bg)); }
.formats-card { min-width: 0; }
.format-bar { display: flex; overflow: hidden; height: 24px; border-radius: var(--ui-radius); background: var(--ui-bg-muted); }
.legend { display: flex; flex-wrap: wrap; gap: 8px 14px; color: var(--ui-text-muted); font-size: 12px; }
.legend span { display: flex; align-items: center; gap: 4px; }
.legend i { width: 9px; height: 9px; border-radius: calc(var(--ui-radius) / 2); }
.parse-content { display: flex; flex-wrap: wrap; align-items: center; gap: 24px; }
.ring { width: 130px; height: 130px; border-radius: 50%; display: grid; place-items: center; }
.ring > div { width: 92px; height: 92px; border-radius: 50%; background: var(--ui-bg); display: grid; place-content: center; text-align: center; }
.ring strong { font-size: 20px; }.ring small { color: var(--ui-text-muted); }
.parse-legend { display: grid; gap: 10px; flex: 1; min-width: 130px; }
.parse-legend span { display: flex; justify-content: space-between; gap: 15px; }
.coverage { display: grid; gap: 12px; }.coverage > div { display: grid; grid-template-columns: 80px 1fr auto; align-items: center; gap: 8px; font-size: 13px; }
.failure-list { display: grid; gap: 8px; list-style: none; margin: 0; padding: 0; }
.failure-list li { grid-template-columns: 1fr auto; align-items: center; }
.failure-list li div { display: grid; gap: 5px; overflow-wrap: anywhere; }
.failure-list small, .failure-list span, .index-page p { color: var(--ui-text-muted); }
@media (max-width: 600px) {
  .cards { grid-template-columns: 1fr; }
  .cards article, .cards .run-card, .cards .formats-card { grid-column: span 1; }
  .tabs { flex-wrap: wrap; }
}
</style>
