<script setup lang="ts">
interface Enhancements {
  revision: number
  ocr_enabled: boolean
  audio_transcription: boolean
  video_transcription: boolean
}
interface ModelSnapshot {
  revision: number
  embedding: { enabled: boolean; endpoint: string; model: string; status: string; indexed: number; eligible: number; error: string | null; available_models: string[]; dimension: number | null }
  asr: { enabled: boolean; model: string; status: string; error: string | null }
  llm: { enabled: boolean; status: string }
}
const props = defineProps<{ resourcePaused: boolean }>()
const savedSettings = ref<Enhancements | null>(null)
const settings = ref<Enhancements | null>(null)
const models = ref<ModelSnapshot | null>(null)
const embedding = ref<{ enabled: boolean; endpoint: string; model: string } | null>(null)
const busy = ref("")
const error = ref("")
const notice = ref("")
const labels: Record<string, string> = {
  ready: "可用", unchecked: "尚未检查", not_checked: "尚未检查", engine_missing: "未找到语音运行环境", timeout: "检查超时", error: "检查失败", disabled: "已关闭", not_configured: "未配置",
  engine_unavailable: "无法连接本机服务", model_missing: "未找到模型", model_changed: "模型已变化，需重新检查",
  model_load_failed: "模型加载或推理失败", invalid_output: "模型输出无效", partial: "部分完成", empty: "暂无可索引正文",
  unavailable: "不可用", missing: "未找到模型",
}
function enhancementStatus(key: "ocr_enabled" | "audio_transcription" | "video_transcription") {
  if (!savedSettings.value || !settings.value) return "正在读取"
  if (settings.value[key] !== savedSettings.value[key]) return "待保存"
  if (!savedSettings.value[key]) return "已关闭"
  return props.resourcePaused ? "已暂停" : "已开启"
}
function status(value: string) { return labels[value] ?? value }
function message(cause: unknown, fallback: string) {
  if (typeof cause === "object" && cause !== null && "data" in cause) {
    const data = cause.data
    if (typeof data === "object" && data !== null && "message" in data && typeof data.message === "string") return data.message
  }
  return fallback
}
function setModels(value: ModelSnapshot, resetDraft = true) {
  models.value = value
  if (resetDraft) embedding.value = { enabled: value.embedding.enabled, endpoint: value.embedding.endpoint, model: value.embedding.model }
}
async function load() {
  busy.value = "load"; error.value = ""; notice.value = ""
  try {
    const [nextSettings, nextModels] = await Promise.all([
      $fetch<Enhancements>("/api/v1/index/enhancements"),
      $fetch<ModelSnapshot>("/api/v1/models"),
    ])
    settings.value = nextSettings; savedSettings.value = { ...nextSettings }; setModels(nextModels)
  } catch (cause) { error.value = message(cause, "无法读取设置，请检查本机服务。") }
  finally { busy.value = "" }
}
async function saveEnhancements() {
  if (!settings.value) return
  busy.value = "enhancements"; error.value = ""; notice.value = ""
  try {
    settings.value = await $fetch<Enhancements>("/api/v1/index/enhancements", { method: "PUT", body: settings.value })
    savedSettings.value = { ...settings.value }; setModels(await $fetch<ModelSnapshot>("/api/v1/models"), false)
    notice.value = "解析设置已保存。"
  } catch (cause) { error.value = message(cause, "保存解析设置失败。") }
  finally { busy.value = "" }
}
async function saveEmbedding() {
  if (!embedding.value || !models.value) return
  busy.value = "embedding"; error.value = ""; notice.value = ""
  try {
    setModels(await $fetch<ModelSnapshot>("/api/v1/models/embedding", { method: "PUT", body: { ...embedding.value, revision: models.value.revision, provider: "ollama" } }))
    notice.value = "模型设置已保存，请检查连接。"
  } catch (cause) { error.value = message(cause, "保存模型设置失败。") }
  finally { busy.value = "" }
}
async function check(kind: "embedding" | "asr") {
  busy.value = kind + "-check"; error.value = ""; notice.value = ""
  try { setModels(await $fetch<ModelSnapshot>(`/api/v1/models/${kind}/check`, { method: "POST" }), false) }
  catch (cause) { error.value = message(cause, "模型检查失败。") }
  finally { busy.value = "" }
}
onMounted(load)
</script>

<template>
  <section class="enhancements">
    <h2>管理</h2>
    <p v-if="error" role="alert">{{ error }} <UButton type="button" :disabled="!!busy" @click="load">重新读取</UButton></p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="busy === 'load'">正在读取设置…</p>
    <template v-if="models && embedding">
      <form class="card" @submit.prevent="saveEmbedding">
        <h3>搜索能力</h3>
        <div class="capability"><span><strong>文件名搜索</strong><small>文件发现后即可搜索</small></span><span class="badge">常开</span><USwitch :model-value="true" disabled aria-label="文件名搜索常开" /></div>
        <div class="capability"><span><strong>全文搜索</strong><small>用关键词搜索正文，依赖文件解析</small></span><span class="badge">常开</span><USwitch :model-value="true" disabled aria-label="全文搜索常开" /></div>
        <label class="capability"><span><strong>语义搜索</strong><small>按意思搜索文件，需要建立语义索引</small></span><span class="badge" :class="{ unavailable: models.embedding.status !== 'ready' }">{{ status(models.embedding.status) }}</span><USwitch :disabled="!!busy" v-model="embedding.enabled" aria-label="启用 Embedding" /></label>
        <details v-if="embedding && models" open><summary>语义检索模型设置与检查</summary>
          <label class="field">本机 Ollama 地址<UInput :disabled="!!busy" v-model.trim="embedding.endpoint" placeholder="http://127.0.0.1:11439" /></label>
          <label class="field">模型名称<UInput :disabled="!!busy" v-model.trim="embedding.model" list="embedding-models" /></label>
          <datalist id="embedding-models"><option v-for="item in models.embedding.available_models" :key="item" :value="item" /></datalist>
          <p data-testid="embedding-status">状态：{{ status(models.embedding.status) }} · 语义索引 {{ models.embedding.indexed }} / {{ models.embedding.eligible }} 个可处理文档<span v-if="models.embedding.dimension"> · {{ models.embedding.dimension }} 维</span></p>
          <p v-if="models.embedding.error" role="alert">{{ models.embedding.error }}</p>
          <UButton data-testid="embedding-check" type="button" :disabled="!!busy || !models.embedding.enabled" @click="check('embedding')">{{ busy === 'embedding-check' ? '检查中…' : '检查模型' }}</UButton>
        </details>
        <div class="actions"><UButton type="submit" :disabled="!!busy">保存模型设置</UButton></div>
      </form>
    </template>
    <form v-if="settings" class="card" @submit.prevent="saveEnhancements">
      <h3>解析增强</h3>
      <p>开启后，等待该能力的文件会重新排队。处理仍受模型和本机工具状态影响。</p>
      <label class="capability"><span><strong>文字识别（OCR）</strong><small>从图片和扫描件提取文字</small></span><span class="badge unavailable" data-testid="enhancement-ocr-status">{{ enhancementStatus('ocr_enabled') }}</span><USwitch :disabled="!!busy" aria-label="文字识别 OCR" data-testid="enhancement-ocr" v-model="settings.ocr_enabled" /></label>
      <label class="capability"><span><strong>音频转写</strong><small>mp3 · m4a · wav · flac · aac · ogg</small></span><span class="badge unavailable" data-testid="enhancement-audio-status">{{ enhancementStatus('audio_transcription') }}</span><USwitch :disabled="!!busy" aria-label="音频转写" data-testid="enhancement-audio" v-model="settings.audio_transcription" /></label>
      <label class="capability"><span><strong>视频转写</strong><small>mp4 · mov · mkv · webm</small></span><span class="badge unavailable" data-testid="enhancement-video-status">{{ enhancementStatus('video_transcription') }}</span><USwitch :disabled="!!busy" aria-label="视频转写" data-testid="enhancement-video" v-model="settings.video_transcription" /></label>
      <UButton data-testid="enhancements-save" type="submit" :disabled="!!busy">{{ busy === 'enhancements' ? '保存中…' : '保存解析设置' }}</UButton>
      <details v-if="models" open><summary>语音转写模型状态与检查</summary><p data-testid="asr-status">{{ models.asr.model }} · {{ models.asr.enabled ? '转写已开启' : '转写未开启' }} · {{ status(models.asr.status) }}</p><p v-if="models.asr.error" role="alert">检查结果：{{ models.asr.error }}</p><UButton data-testid="asr-check" type="button" :disabled="!!busy" @click="check('asr')">{{ busy === 'asr-check' ? '检查中…' : '检查语音模型' }}</UButton><p>语音模型按文件任务加载，任务结束后释放。</p></details>
    </form>
    <details v-if="models" class="card"><summary>生成模型</summary><p>{{ status(models.llm.status) }}</p></details>
  </section>
</template>

<style scoped>
.enhancements { display: grid; gap: 14px; }
h2, h3, p { margin: 0; }
.card { display: grid; gap: 12px; padding: 16px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.card p { color: var(--ui-text-muted); }
label { display: flex; justify-content: space-between; gap: 12px; align-items: center; }
.capability { display: flex; align-items: center; gap: 12px; padding: 8px 0; }.capability > span:first-child { display: grid; gap: 4px; flex: 1; }.capability small { color: var(--ui-text-muted); }.badge { color: var(--ui-success); background: color-mix(in srgb, var(--ui-success) 10%, var(--ui-bg)); padding: 3px 9px; border-radius: var(--ui-radius); font-size: 12px; }
details { display: grid; } details > * { margin-top: 10px; } summary { cursor: pointer; color: var(--ui-text-muted); }
.badge.unavailable { color: var(--ui-text-muted); background: var(--ui-bg-muted); }
.field { display: grid; gap: 5px; justify-content: stretch; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
