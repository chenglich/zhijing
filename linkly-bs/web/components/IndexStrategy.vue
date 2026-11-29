<script setup lang="ts">
type Performance = "auto" | "balanced" | "high"
interface Settings { revision: number; performance: Performance; battery_saver: boolean; model_idle_sleep: boolean }
interface Snapshot {
  settings: Settings
  runtime: { power: "ac" | "battery" | "unknown"; idle_seconds: number | null; source: "native" | "fixture"; effective_mode: "balanced" | "high"; enhancements_paused: boolean; pause_reason: "manual" | "battery" | "power_unknown" | null; observed_at: string; error: string | null }
  retention: { desired: "5m" | "-1"; status: "pending" | "applied" | "not_loaded" | "failed"; error: string | null; applied_at: string | null; asr: "per_task" }
}
const emit = defineEmits<{ runtime: [value: Snapshot["runtime"]] }>()
const snapshot = ref<Snapshot | null>(null)
const draft = ref<Settings | null>(null)
const error = ref("")
const readError = ref("")
let requestVersion = 0
const notice = ref("")
const busy = ref(false)
const dirty = computed(() => !!draft.value && !!snapshot.value && (draft.value.performance !== snapshot.value.settings.performance || draft.value.battery_saver !== snapshot.value.settings.battery_saver || draft.value.model_idle_sleep !== snapshot.value.settings.model_idle_sleep))
async function refresh() {
  if (busy.value) return
  const version = ++requestVersion
  try {
    const value = await $fetch<Snapshot>("/api/v1/index/strategy", { cache: "no-store" })
    if (version !== requestVersion) return
    const preserve = dirty.value
    snapshot.value = value; emit("runtime", value.runtime)
    if (!draft.value || !preserve) draft.value = { ...value.settings }
    readError.value = ""
  } catch { if (version === requestVersion) readError.value = "无法读取策略或运行状态，请检查本机服务。" }
}
async function save() {
  if (!draft.value) return
  ++requestVersion
  busy.value = true; error.value = ""; notice.value = ""
  try {
    const value = await $fetch<Snapshot>("/api/v1/index/strategy", { method: "PUT", body: draft.value, cache: "no-store" })
    snapshot.value = value; emit("runtime", value.runtime); draft.value = { ...value.settings }; notice.value = "策略已保存。"
  } catch (cause) {
    const conflict = typeof cause === "object" && cause !== null && "statusCode" in cause && cause.statusCode === 409
    error.value = conflict ? "策略已在别处更改。请重新读取后再保存；当前草稿仍保留。" : "保存策略失败，草稿仍保留。"
  } finally { busy.value = false }
}
function discard() { if (snapshot.value) { draft.value = { ...snapshot.value.settings }; error.value = ""; notice.value = "已恢复当前保存的策略。" } }
const performanceOptions: { label: string; value: Performance }[] = [
  { label: "自动", value: "auto" },
  { label: "均衡", value: "balanced" },
  { label: "高性能", value: "high" },
]
const powerLabels = { ac: "外接电源", battery: "电池供电", unknown: "电源状态未知" }
const pauseLabels = { manual: "手动暂停", battery: "电池供电", power_unknown: "电源状态未知" }
const retentionLabels = { pending: "等待同步", applied: "已同步", not_loaded: "模型未加载", failed: "同步失败" }
let timer: ReturnType<typeof setInterval> | undefined
onMounted(() => { refresh(); timer = setInterval(refresh, 5000) })
onUnmounted(() => { if (timer) clearInterval(timer) })
</script>

<template>
  <section class="strategy">
    <h2>策略</h2>
    <p v-if="readError" role="alert">{{ readError }} <UButton type="button" @click="refresh">重新读取</UButton></p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="!draft && !readError">正在读取策略…</p>
    <form v-if="draft" class="card" @submit.prevent="save">
      <div class="setting"><span><strong id="strategy-performance-label">性能模式</strong><small>自动模式在键鼠空闲超过 120 秒后使用高性能模式。</small></span><USelect v-model="draft.performance" :items="performanceOptions" :disabled="busy" aria-labelledby="strategy-performance-label" data-testid="strategy-performance" /></div>
      <div class="setting"><span><strong id="strategy-battery-label">省电模式</strong><small>电池供电时暂停本地 OCR、转写和语义索引；电源状态未知时也暂停增强处理。文件名与全文索引继续。</small></span><USwitch v-model="draft.battery_saver" :disabled="busy" aria-labelledby="strategy-battery-label" data-testid="strategy-battery-saver" /></div>
      <div class="setting"><span><strong id="strategy-idle-label">空闲时休眠模型</strong><small>控制 Ollama 模型的保留时限，开启后约 5 分钟。语音转写模型按文件任务加载，任务结束后释放。</small></span><USwitch v-model="draft.model_idle_sleep" :disabled="busy" aria-labelledby="strategy-idle-label" data-testid="strategy-model-idle-sleep" /></div>
      <div class="actions"><UButton data-testid="strategy-save" type="submit" :disabled="busy || !dirty">{{ busy ? '保存中…' : '保存策略' }}</UButton><UButton type="button" :disabled="busy || !dirty" @click="discard">放弃修改</UButton></div>
    </form>
    <div v-if="snapshot" class="runtime" data-testid="strategy-runtime">
      <p>当前 {{ powerLabels[snapshot.runtime.power] }} · {{ snapshot.runtime.source === 'native' ? '本机观察' : '测试数据' }} · 实际模式{{ snapshot.runtime.effective_mode === 'high' ? '高性能' : '均衡' }} · 键鼠空闲{{ snapshot.runtime.idle_seconds === null ? '未知' : Math.floor(snapshot.runtime.idle_seconds) + ' 秒' }}</p>
      <p v-if="snapshot.runtime.enhancements_paused">增强处理已暂停<span v-if="snapshot.runtime.pause_reason">（{{ pauseLabels[snapshot.runtime.pause_reason] }}）</span></p>
      <p>Ollama 保留策略 {{ snapshot.retention.desired === '5m' ? '5 分钟' : '持续保留' }} · {{ retentionLabels[snapshot.retention.status] }}</p>
      <p v-if="snapshot.runtime.error" role="alert">运行状态：{{ snapshot.runtime.error }}</p><p v-if="snapshot.retention.error" role="alert">模型策略：{{ snapshot.retention.error }}</p>
    </div>
  </section>
</template>

<style scoped>
.strategy { display: grid; gap: 14px; }
.strategy h2, .strategy p { margin: 0; }
.card { display: grid; gap: 20px; padding: 20px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.setting { display: flex; justify-content: space-between; gap: 20px; align-items: center; }
.setting span { display: grid; gap: 4px; }
small, .runtime { color: var(--ui-text-muted); }
.runtime { display: grid; gap: 6px; font-size: 13px; }
.actions { display: flex; gap: 8px; }
</style>
