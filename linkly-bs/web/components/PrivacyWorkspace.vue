<script setup lang="ts">
type Kind = "token" | "password" | "recovery" | "bank_card" | "id_number" | "phone" | "email"
interface Settings {
  enabled: boolean
  types: Kind[]
  exempt_root_ids: number[]
}
interface PrivacyEvent {
  id: number
  at: string
  operation: string
  hidden_count: number
  types: Kind[]
}
const props = defineProps<{ roots: { id: number | string; path: string }[] }>()
const emit = defineEmits<{ showRules: [] }>()
const types: { key: Kind; label: string }[] = [
  { key: "token", label: "密钥和令牌" },
  { key: "password", label: "密码" },
  { key: "recovery", label: "恢复码和助记词" },
  { key: "bank_card", label: "银行卡号" },
  { key: "id_number", label: "证件号" },
  { key: "phone", label: "手机号" },
  { key: "email", label: "邮箱" },
]
const tabs = [
  { key: "overview", label: "概览" },
  { key: "events", label: "事件" },
  { key: "settings", label: "设置" },
  { key: "app", label: "应用隐私" },
] as const
const tab = ref<(typeof tabs)[number]["key"]>("overview")
const settings = ref<Settings | null>(null)
const draft = ref<Settings>({ enabled: false, types: [], exempt_root_ids: [] })
const events = ref<PrivacyEvent[]>([])
const settingsError = ref("")
const eventsError = ref("")
const notice = ref("")
const saving = ref(false)
const loading = ref(true)
const eventLoading = ref(true)
const recent = computed(() => events.value.filter((event) => {
  const age = Date.now() - new Date(event.at).getTime()
  return age >= 0 && age < 7 * 86400000
}))
const hidden = computed(() => recent.value.reduce((sum, event) => sum + event.hidden_count, 0))

interface WatchSettings {
  apps: { id: string; name: string; available: boolean; enabled: boolean; locations: string[] }[]
  sound: boolean; system_notifications: boolean; paused_until: string | null; paused: boolean
}
interface WatchEvent { id: number; at: string; app: string; hidden_count: number; types: Record<string, number>; notification_state: string; sound_state: string }
interface Summary {
  days: number; today: { checked_files: number; hidden_count: number; alerts: number }
  protected_calls: number; hidden_count: number; alerts: number
  trend: { date: string; checked_files: number; hidden_count: number; alerts: number; protected_calls: number }[]
  types: { kind: Kind; count: number }[]
  recent_files: { document_id: number; title: string; at: string }[]; recent_alerts: WatchEvent[]
}
const summary = ref<Summary | null>(null)
const watchSettings = ref<WatchSettings | null>(null)
const watchEvents = ref<WatchEvent[]>([])
const days = ref(7)
const supplementError = ref("")
const watchBusy = ref(false)
const monitored = computed(() => watchSettings.value?.apps.filter(app => app.available && app.enabled).length ?? 0)
const maxTrend = computed(() => Math.max(1, ...summary.value?.trend.map(point => point.protected_calls + point.alerts) ?? []))
const localFeatures = ['文档解析', '全文搜索索引', '图片 OCR', '本地笔记', '本机 Agent 服务', 'CLI 与 MCP', '隐私隐藏与事件', '应用会话监控', '本机通知与声音', '本机语言模型问答', '语义检索与语音转写']
async function loadSupplement() {
  supplementError.value = ""
  try {
    const [stats, watch, alerts] = await Promise.all([
      $fetch<Summary>("/api/v1/privacy/summary?days=" + days.value),
      $fetch<WatchSettings>("/api/v1/privacy/watch/settings"),
      $fetch<WatchEvent[]>("/api/v1/privacy/watch/events"),
    ])
    summary.value = stats; watchSettings.value = watch; watchEvents.value = alerts
  } catch { supplementError.value = "无法读取防护统计或应用监控状态。" }
}
async function saveWatch() {
  if (!watchSettings.value) return
  watchBusy.value = true
  try {
    const value = watchSettings.value
    watchSettings.value = await $fetch<WatchSettings>("/api/v1/privacy/watch/settings", { method: "PUT", body: { apps: value.apps.map(({ id, enabled }) => ({ id, enabled })), sound: value.sound, system_notifications: value.system_notifications } })
    notice.value = "应用监控设置已保存。"
    supplementError.value = ""
  } catch { supplementError.value = "无法保存应用监控设置。" }
  finally { watchBusy.value = false }
}
async function pauseWatch() {
  watchBusy.value = true
  try {
    await $fetch("/api/v1/privacy/watch/actions", { method: "POST", body: { action: watchSettings.value?.paused ? "resume" : "pause" } })
    await loadSupplement()
  } catch { supplementError.value = "无法更改监控暂停状态。" }
  finally { watchBusy.value = false }
}
watch(days, () => void loadSupplement())
let refreshTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => { void loadSupplement(); refreshTimer = setInterval(() => { if (tab.value !== "settings") void loadSupplement() }, 30000) })
onUnmounted(() => clearInterval(refreshTimer))

function setType(kind: Kind, enabled: boolean) {
  if (saving.value) return
  const selected = draft.value.types
  draft.value.types = enabled ? [...new Set([...selected, kind])] : selected.filter(value => value !== kind)
}
function setExemptRoot(value: number | string, enabled: boolean) {
  const id = Number(value)
  if (saving.value || !Number.isSafeInteger(id) || id <= 0) return
  const selected = draft.value.exempt_root_ids
  draft.value.exempt_root_ids = enabled ? [...new Set([...selected, id])] : selected.filter(value => value !== id)
}
function apply(value: Settings) {
  settings.value = value
  draft.value = { enabled: value.enabled, types: [...value.types], exempt_root_ids: [...value.exempt_root_ids] }
}
async function loadSettings() {
  loading.value = true
  settingsError.value = ""
  try {
    apply(await $fetch<Settings>("/api/v1/privacy/settings"))
  } catch {
    settingsError.value = "无法读取隐私设置，请检查本机服务。"
  } finally {
    loading.value = false
  }
}
async function loadEvents() {
  eventLoading.value = true
  eventsError.value = ""
  try {
    events.value = await $fetch<PrivacyEvent[]>("/api/v1/privacy/events", { cache: "no-store" })
  } catch {
    eventsError.value = "无法读取隐私事件，请检查本机服务。"
  } finally {
    eventLoading.value = false
  }
}
async function save() {
  saving.value = true
  settingsError.value = ""
  notice.value = ""
  try {
    apply(await $fetch<Settings>("/api/v1/privacy/settings", { method: "PUT", body: draft.value }))
    notice.value = "隐私设置已保存。"
  } catch {
    settingsError.value = "无法保存隐私设置。"
  } finally {
    saving.value = false
  }
}
function label(key: string) {
  return types.find((type) => type.key === key)?.label ?? key
}
function displayTime(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString("zh-CN", { hour12: false })
}
watch(tab, (value) => {
  if (value === "events") { void loadEvents(); void loadSupplement() }
})
onMounted(() => {
  void loadSettings()
  void loadEvents()
})
</script>

<template>
  <div class="privacy-workspace">
    <nav class="tabs" aria-label="隐私数据防护页签">
      <UButton v-for="item in tabs" :key="item.key" type="button" :data-testid="'privacy-' + item.key" :variant="tab === item.key ? 'soft' : 'ghost'" :aria-current="tab === item.key ? 'page' : undefined" @click="tab = item.key">{{ item.label }}</UButton>
    </nav>
    <p v-if="settingsError" role="alert">{{ settingsError }} <UButton type="button" @click="loadSettings">重试</UButton>
    </p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="supplementError" role="alert">{{ supplementError }} <UButton @click="loadSupplement">重试</UButton></p>
    <template v-if="tab === 'overview'">
      <section class="card hero"><UIcon name="i-heroicons-shield-check" class="shield" aria-hidden="true" /><div><h2>{{ watchSettings?.paused ? '应用监控已暂停' : '隐私数据防护' }}</h2><p>监控 {{ monitored }} 个应用 · {{ settings?.enabled ? '自动隐藏保护中' : '自动隐藏已关闭' }}</p><p>主动提醒和工具输出隐藏分别管理，暂停应用监控不关闭 Agent 自动隐藏。</p><p v-if="watchSettings?.paused_until">恢复时间 {{ displayTime(watchSettings.paused_until) }}</p></div><UButton data-testid="privacy-pause" :disabled="watchBusy || !watchSettings" @click="pauseWatch">{{ watchSettings?.paused ? '恢复监控' : '暂停 10 分钟' }}</UButton></section>
      <h2>今日数据</h2><div class="metrics"><div class="card"><span>隐藏敏感信息</span><strong>{{ summary?.today.hidden_count ?? '—' }}</strong><small>处</small></div><div class="card"><span>检查文件</span><strong>{{ summary?.today.checked_files ?? '—' }}</strong><small>个</small></div><div class="card"><span>主动提醒</span><strong>{{ summary?.today.alerts ?? '—' }}</strong><small>次</small></div></div>
      <section class="card"><div class="heading"><h2>近期摘要</h2><UButton trailing-icon="i-heroicons-arrow-right" @click="tab = 'events'">查看全部</UButton></div><h3>主动提醒</h3><p v-if="!summary?.recent_alerts.length">近 3 天没有提醒。</p><p v-for="event in summary?.recent_alerts.slice(0, 3)" :key="event.id">{{ event.app }} · 检测到 {{ event.hidden_count }} 处敏感信息 · {{ displayTime(event.at) }}</p><h3>自动隐藏</h3><p v-if="!summary?.recent_files.length">近 7 天没有隐藏过敏感信息。</p><p v-for="file in summary?.recent_files.slice(0, 3)" :key="file.document_id + file.at">{{ file.title }} · {{ displayTime(file.at) }}</p></section>
      <section class="card"><div class="heading"><h2>防护统计</h2><div><UButton v-for="value in [7, 30]" :key="value" :variant="days === value ? 'soft' : 'ghost'" :aria-pressed="days === value" @click="days = value">{{ value }} 天</UButton></div></div><div class="metrics"><div><strong>{{ summary?.protected_calls ?? 0 }}</strong><span>次保护</span></div><div><strong>{{ summary?.hidden_count ?? 0 }}</strong><span>处隐藏</span></div><div><strong>{{ summary?.alerts ?? 0 }}</strong><span>次提醒</span></div></div><div class="privacy-trend"><div v-for="point in summary?.trend" :key="point.date" :title="point.date + ' · ' + (point.protected_calls + point.alerts) + ' 次'"><span :style="{ height: Math.max(2, (point.protected_calls + point.alerts) / maxTrend * 72) + 'px' }" /><small>{{ point.date.slice(5) }}</small></div></div><p>UTC 时间，按完整保留期内的实际事件汇总。</p></section>
      <section class="card"><div class="heading"><h2>自动隐藏类型</h2><span>近 {{ days }} 天</span></div><div v-for="type in summary?.types" :key="type.kind" class="heading"><span>{{ label(type.kind) }}</span><strong>{{ type.count }}</strong></div><p v-if="!summary">正在读取统计…</p></section>
    </template>
    <template v-else-if="tab === 'events'">
      <section class="card">
        <div class="heading">
          <h2>最近事件</h2>
          <UButton type="button" :disabled="eventLoading" @click="loadEvents">刷新</UButton>
        </div>
        <p>处数按截取摘要或阅读正文前的规则命中计算。</p>
        <p v-if="eventsError" role="alert">{{ eventsError }}</p>
        <p v-else-if="eventLoading">正在读取事件…</p>
        <p v-else-if="!events.length">暂无自动隐藏事件。</p>
        <div v-for="event in events" v-else :key="event.id" class="event" data-testid="privacy-event-row">
          <div>
            <strong>{{ event.operation === 'search' ? '搜索' : event.operation === 'read' ? '读取' : event.operation }} · 隐藏 {{ event.hidden_count }} 处</strong>
            <p>{{ event.types.map(label).join('、') || '未记录类型' }}</p>
          </div>
          <time>{{ displayTime(event.at) }}</time>
        </div>
      </section>
      <section class="card"><h2>主动提醒</h2><p v-if="!watchEvents.length">暂无主动提醒。</p><div v-for="event in watchEvents" :key="event.id" class="event" data-testid="privacy-alert-row"><div><strong>{{ event.app }} · {{ event.hidden_count }} 处敏感信息</strong><p>{{ Object.keys(event.types).map(label).join('、') }} · 系统通知 {{ event.notification_state }} · 声音 {{ event.sound_state }}</p></div><time>{{ displayTime(event.at) }}</time></div></section>
      <section class="card">
        <h2>最近保护文件</h2>
        <p v-if="!summary?.recent_files.length">近 7 天没有隐藏过敏感信息。</p><div v-for="file in summary?.recent_files" :key="file.document_id + file.at" class="heading"><span>{{ file.title }}</span><small>{{ displayTime(file.at) }}</small></div>
      </section>
    </template>
    <template v-else-if="tab === 'settings'">
      <section>
        <h2>主动提醒</h2>
        <p>仅在你开启后增量检查会话记录，不保存原始会话或敏感值。</p><form v-if="watchSettings" class="card form-card" @submit.prevent="saveWatch"><label v-for="app in watchSettings.apps" :key="app.id" class="switch-row"><span><strong>{{ app.name }}</strong><small>{{ app.available ? '已找到会话记录' : '未找到会话记录' }}</small></span><USwitch v-model="app.enabled" :aria-label="app.name" :data-testid="'privacy-watch-' + app.id" :disabled="watchBusy || !app.available" /></label><label class="switch-row"><span>看门狗声音提醒</span><USwitch v-model="watchSettings.sound" aria-label="看门狗声音提醒" data-testid="privacy-watch-sound" :disabled="watchBusy" /></label><label class="switch-row"><span>系统通知</span><USwitch v-model="watchSettings.system_notifications" aria-label="系统通知" data-testid="privacy-watch-notifications" :disabled="watchBusy" /></label><UButton type="submit" data-testid="privacy-watch-save" :disabled="watchBusy">保存提醒设置</UButton></form>
      </section>
      <form v-if="settings" @submit.prevent="save">
        <h2>自动隐藏敏感数据</h2>
        <p>本机 Agent 与内置问答检索、读取和发送模型前，按所选类型隐藏内容。</p>
        <div class="card form-card">
          <label class="switch-row">
            <span>
              <strong>本机保护</strong>
              <small>保存后对本机 Agent 和内置问答生效</small>
            </span>
            <USwitch v-model="draft.enabled" aria-label="本机保护" data-testid="privacy-enabled" :disabled="saving" />
          </label>
          <p>局域网与远程访问未启用，内置对话随问答模块接入。本机保护开关仅影响工具输出，不改变文件纳入索引的规则。</p>
          <label v-for="scope in ['局域网', '远程', '内置对话']" :key="scope" class="switch-row"><span>{{ scope }}<small>{{ scope === '内置对话' ? '随问答模块接入' : '本机版本未开放访问' }}</small></span><USwitch disabled :aria-label="scope + '保护范围'" /></label>
          <h3>Agent 读取时隐藏的内容</h3>
          <div class="type-grid">
            <label v-for="type in types" :key="type.key" :class="['type-row', { selected: draft.types.includes(type.key) }]">
              <span>{{ type.label }}</span>
              <USwitch :model-value="draft.types.includes(type.key)" :aria-label="type.label" :data-testid="'privacy-type-' + type.key" :disabled="saving" @update:model-value="setType(type.key, $event)" />
            </label>
          </div>
          <h3>这些资料目录里的内容不隐藏</h3>
          <p>可选择已登记的资料目录作为例外。例外目录内返回的内容不会自动隐藏。</p>
          <p v-if="!props.roots.length">暂无已登记的资料目录。</p>
          <label v-for="root in props.roots" :key="root.id" class="root-row">
            <UCheckbox :model-value="draft.exempt_root_ids.includes(Number(root.id))" :aria-label="root.path" :data-testid="'privacy-exempt-' + root.id" :disabled="saving || !Number.isSafeInteger(Number(root.id)) || Number(root.id) <= 0" @update:model-value="setExemptRoot(root.id, $event === true)" />
            <span>{{ root.path }}</span>
          </label>
          <div>
            <UButton type="submit" data-testid="privacy-save" :disabled="saving">{{ saving ? '保存中…' : '保存设置' }}</UButton>
          </div>
        </div>
      </form>
      <p v-else-if="loading">正在读取隐私设置…</p>
      <section>
        <h2>敏感文件主动排除</h2>
        <div class="card heading">
          <div>
            <strong>按文件名排除</strong>
            <p>在索引规则中查看已配置的排除规则。</p>
          </div>
          <UButton type="button" trailing-icon="i-heroicons-arrow-right" @click="emit('showRules')">查看规则和文件</UButton>
        </div>
      </section>
    </template>
    <template v-else>
      <section><h2>应用隐私</h2><p>按实际接入的处理位置展示。当前资料处理均在本机完成。</p></section>
      <div class="metrics"><div class="card local"><strong>本机</strong><p>{{ localFeatures.length }} 项已接入能力</p></div><div class="card cloud"><strong>官方云</strong><p>0 项 · 本机版本未启用</p></div><div class="card external"><strong>第三方</strong><p>0 项 · 未配置外部服务</p></div></div>
      <section class="card"><h2>本机处理</h2><div v-for="feature in localFeatures" :key="feature" class="heading"><span>{{ feature }}</span><small>设备内处理</small></div></section>
      <section class="card"><h2>AI 模型与联网服务</h2><p>图片识别、语义检索、语音转写和语言模型问答使用本机组件。问答只允许配置本机回环模型端点。未启用官方云库、远程隧道或第三方云端模型。</p></section>
      <section class="card"><h2>应用更新与诊断</h2><p>CLI 和 Skills 随本项目版本提供，Skills 安装和更新均在本机进行。调用日志保留操作、时间、应用、耗时、状态和文档 ID。隐私记录保留隐藏数量与类型，不保存敏感值和原始会话。</p><p>应用监控需要显式开启。目录例外影响自动隐藏，不影响索引排除规则。</p></section>
    </template>
  </div>
</template>
<style scoped>
.privacy-workspace { display: grid; gap: 20px; max-width: 1100px; color: var(--ui-text); }
h2, h3, p { margin: 0; }
h2 { font-size: 18px; }
h3 { font-size: 14px; }
p, small { color: var(--ui-text-muted); font-size: 14px; line-height: 1.6; }
section > p, form > p { margin-top: 6px; }
.tabs { display: flex; width: max-content; max-width: 100%; background: var(--ui-bg-muted); border-radius: var(--ui-radius); padding: 4px; gap: 2px; flex-wrap: wrap; }
.card { border: 1px solid var(--ui-border); border-radius: var(--ui-radius); padding: 20px; background: var(--ui-bg); display: grid; gap: 10px; }
.hero { display: flex; align-items: center; gap: 20px; background: color-mix(in srgb, var(--ui-success) 5%, var(--ui-bg)); flex-wrap: wrap; }
.hero p { margin-top: 5px; }
.shield { font-size: 40px; color: var(--ui-success); flex: none; }
.metrics { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.metrics strong { font-size: 22px; }
.metrics span, .metrics small { color: var(--ui-text-muted); }
.heading { display: flex; align-items: center; justify-content: space-between; gap: 16px; }
.event { display: flex; justify-content: space-between; gap: 12px; border-top: 1px solid var(--ui-border); padding-top: 12px; }
.event time { color: var(--ui-text-muted); font-size: 13px; white-space: nowrap; }
.form-card { margin-top: 12px; gap: 14px; }
.switch-row, .type-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.switch-row small { display: block; }
.type-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
.type-row { padding: 12px; border-radius: var(--ui-radius); background: var(--ui-bg-muted); }
.type-row.selected { background: color-mix(in srgb, var(--ui-success) 10%, var(--ui-bg)); }
.root-row { display: flex; align-items: center; gap: 9px; overflow-wrap: anywhere; }
.privacy-trend { display: flex; align-items: flex-end; gap: 5px; overflow: auto; min-height: 96px; }
.privacy-trend > div { flex: 1; min-width: 18px; text-align: center; }
.privacy-trend span { display: block; background: var(--ui-primary); min-width: 8px; border-radius: var(--ui-radius) var(--ui-radius) 0 0; }
.privacy-trend small { font-size: 9px; white-space: nowrap; }
.local { border-top: 3px solid var(--ui-success); }
.cloud { border-top: 3px solid var(--ui-info); }
.external { border-top: 3px solid var(--ui-warning); }
@media(max-width: 650px) { .type-grid { grid-template-columns: 1fr; } .event { flex-direction: column; } }
</style>
