<script setup lang="ts">
interface Library {
  id: number
  name: string
  slug: string
}

interface AccessScope {
  enabled: boolean
  library_ids: number[]
  notes_write_enabled: boolean
}

interface AccessSettings extends AccessScope {
  token_configured: boolean
}

interface CallLog {
  id: number
  at: string
  operation: "search" | "read" | "note_save" | "outline" | "grep" | "list_libraries" | "list" | "explore" | "find_paths"
  status: number
  client?: string
  duration_ms?: number
  document_id?: number | null
  error?: string | null
}

const emit = defineEmits<{ showPrivacy: [] }>()
const props = defineProps<{ libraries: Library[] }>()
const endpoint = "/api/v1/agent"
const settings = ref<AccessSettings | null>(null)
const draft = ref<AccessScope>({ enabled: false, library_ids: [], notes_write_enabled: false })
const operationLabels: Record<CallLog["operation"], string> = {
  search: "搜索",
  read: "阅读",
  note_save: "保存笔记",
  outline: "查看大纲",
  grep: "定位正文",
  list_libraries: "列出知识库",
  list: "列出文档",
  explore: "查看集合概览",
  find_paths: "定位目录",
}
const logs = ref<CallLog[]>([])
const token = ref("")
const tab = ref<"overview" | "logs">("overview")
const operation = ref<"save" | "rotate" | null>(null)
const loading = ref(false)
const logsLoading = ref(false)
const error = ref("")
const logError = ref("")
const notice = ref("")
const liveLibraryIds = computed(() => new Set(props.libraries.map(({ id }) => id)))
const selectedIds = computed(() => draft.value.library_ids.filter((id) => liveLibraryIds.value.has(id)))
const activeLibraries = computed(() =>
  props.libraries.filter(({ id }) => settings.value?.library_ids.includes(id)),
)

interface Activity {
  days: number; date: string; settings: { record_logs: boolean; auto_update: boolean }
  total_calls: number; read_documents: number; failed_calls: number
  trend: { date: string; calls: number; documents: number }[]
  clients: { client: string; calls: number; last_at: string }[]
  recent_files: { document_id: number; title: string; client: string; at: string }[]
  records: CallLog[]; date_files: { document_id: number; title: string; client: string; at: string }[]; date_total: number; date_documents: number
}
interface Integration {
  mcp: { ready: boolean; config: unknown }
  cli: { ready: boolean; version: string; path: string }
  skills: { ready: boolean; version: string; path: string; installed: boolean }
  log_directory: string; local_only: boolean; update_source: string
}
const activity = ref<Activity | null>(null)
const integration = ref<Integration | null>(null)
const days = ref(7)
const date = ref(new Date().toISOString().slice(0, 10))
const clientFilter = ref("")
const toolFilter = ref("")
const toolSelection = computed({
  get: () => toolFilter.value || "__all__",
  set: (value: string) => { toolFilter.value = value === "__all__" ? "" : value },
})
const toolOptions = [{ label: "全部工具", value: "__all__" }, ...Object.entries(operationLabels).map(([value, label]) => ({ label, value }))]
const activitySettingsBusy = ref(false)
const recentTab = ref<"files" | "apps">("files")
const activityError = ref("")
const integrationError = ref("")
const integrationBusy = ref(false)
const copyNotice = ref("")
const showConfig = ref(false)
const chartPoints = computed(() => {
  const count = days.value === 1 ? 2 : days.value + 1
  return Array.from({ length: count }, (_, index) => {
    const date = new Date(); date.setUTCDate(date.getUTCDate() - count + 1 + index)
    const key = date.toISOString().slice(0, 10)
    return activity.value?.trend.find(point => point.date === key) ?? { date: key, calls: 0, documents: 0 }
  })
})
const maxCalls = computed(() => Math.max(1, ...activity.value?.trend.map(item => item.calls) ?? []))
const today = () => new Date().toISOString().slice(0, 10)
async function loadActivity() {
  try {
    activityError.value = ""
    const query = new URLSearchParams({ days: String(days.value), date: date.value })
    if (clientFilter.value) query.set("client", clientFilter.value)
    if (toolFilter.value) query.set("operation", toolFilter.value)
    activity.value = await $fetch<Activity>(endpoint + "/activity?" + query)
    logs.value = activity.value.records
  } catch { activityError.value = "无法读取调用统计。" }
}
async function loadIntegration() {
  try { integration.value = await $fetch<Integration>(endpoint + "/integration"); integrationError.value = "" }
  catch { integrationError.value = "无法读取集成状态。" }
}
async function integrationAction(action: string) {
  integrationBusy.value = true
  try {
    await $fetch(endpoint + "/integration/actions", { method: "POST", body: { action } })
    await loadIntegration()
  } catch { integrationError.value = "操作未完成，请检查本机服务和目录权限。" }
  finally { integrationBusy.value = false }
}
async function copyConfig() {
  if (!integration.value) return
  try { await navigator.clipboard.writeText(JSON.stringify(integration.value.mcp.config, null, 2)); copyNotice.value = "接入配置已复制，请填写本机访问令牌。" }
  catch { copyNotice.value = "浏览器未允许复制，可从下方选中配置手动复制。" }
}
async function saveActivitySetting(key: "record_logs" | "auto_update", enabled: boolean) {
  if (!activity.value || activitySettingsBusy.value || activity.value.settings[key] === enabled) return
  activitySettingsBusy.value = true
  const next = { ...activity.value.settings, [key]: enabled }
  try { await $fetch(endpoint + "/activity/settings", { method: "PUT", body: next }); await loadActivity() }
  catch { await loadActivity(); activityError.value = "无法保存高级设置。" }
  finally { activitySettingsBusy.value = false }
}
function setLibrary(id: number, enabled: boolean) {
  if (operation.value !== null) return
  const ids = draft.value.library_ids
  draft.value.library_ids = enabled ? [...new Set([...ids, id])] : ids.filter(value => value !== id)
}
function shiftDate(delta: number) {
  const value = new Date(date.value + "T00:00:00Z")
  value.setUTCDate(value.getUTCDate() + delta)
  date.value = value.toISOString().slice(0, 10)
}
watch([days, date, clientFilter, toolFilter], () => void loadActivity())
onMounted(() => { void loadActivity(); void loadIntegration() })

function message(failure: unknown, fallback: string): string {
  if (failure && typeof failure === "object" && "data" in failure) {
    const data = failure.data
    if (data && typeof data === "object" && "message" in data && typeof data.message === "string") {
      return data.message
    }
  }
  return fallback
}

function applySettings(value: AccessSettings) {
  settings.value = value
  draft.value = {
    enabled: value.enabled,
    library_ids: [...value.library_ids],
    notes_write_enabled: value.notes_write_enabled,
  }
}

async function loadSettings() {
  loading.value = true
  error.value = ""
  try {
    applySettings(await $fetch<AccessSettings>(endpoint + "/settings"))
  } catch (failure) {
    error.value = message(failure, "无法读取 Agent 设置。")
  } finally {
    loading.value = false
  }
}

async function saveSettings() {
  if (operation.value !== null || (draft.value.enabled && selectedIds.value.length === 0)) return
  operation.value = "save"
  error.value = ""
  notice.value = ""
  try {
    applySettings(await $fetch<AccessSettings>(endpoint + "/settings", {
      method: "PUT",
      body: {
        enabled: draft.value.enabled,
        library_ids: selectedIds.value,
        notes_write_enabled: draft.value.notes_write_enabled,
      },
    }))
    notice.value = "访问设置已保存。"
  } catch (failure) {
    error.value = message(failure, "无法保存访问设置。")
  } finally {
    operation.value = null
  }
}

async function rotateToken() {
  if (operation.value !== null) return
  operation.value = "rotate"
  error.value = ""
  notice.value = ""
  token.value = ""
  try {
    const result = await $fetch<{ token: string }>(endpoint + "/token", { method: "POST" })
    token.value = result.token
    if (settings.value) settings.value.token_configured = true
    notice.value = "新令牌已生成。"
  } catch (failure) {
    error.value = message(failure, "无法生成令牌。")
  } finally {
    operation.value = null
  }
}

async function loadLogs() {
  if (logsLoading.value) return
  logsLoading.value = true
  logError.value = ""
  try {
    await loadActivity()
  } catch (failure) {
    logError.value = message(failure, "无法读取调用记录。")
  } finally {
    logsLoading.value = false
  }
}

function displayTime(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString("zh-CN", { hour12: false })
}

watch(tab, (next) => {
  if (next === "logs") {
    token.value = ""
    void loadLogs()
  }
})

onMounted(loadSettings)
</script>

<template>
  <div class="agent-workspace">
      <nav class="access-tabs" aria-label="Agent 使用页签">
        <UButton type="button" :variant="tab === 'overview' ? 'soft' : 'ghost'" :aria-current="tab === 'overview' ? 'page' : undefined" @click="tab = 'overview'">概览</UButton>
        <UButton type="button" :variant="tab === 'logs' ? 'soft' : 'ghost'" :aria-current="tab === 'logs' ? 'page' : undefined" data-testid="agent-logs" @click="tab = 'logs'">日志</UButton>
      </nav>

      <template v-if="tab === 'overview'">
        <p v-if="error" role="alert">{{ error }}</p>
        <p v-if="notice" role="status">{{ notice }}</p>
        <p v-if="loading" role="status">正在读取 Agent 设置…</p>
        <UButton v-else-if="!settings" type="button" @click="loadSettings">重新读取设置</UButton>
        <template v-else>
          <p v-if="activityError" role="alert">{{ activityError }} <UButton @click="loadActivity">重试</UButton></p>
          <section class="access-card status-overview" data-testid="agent-overview-status">
            <h2>状态</h2>
            <div class="overview-grid">
              <div><h3>运行状态</h3><p><span :class="['status-dot', { online: settings.enabled }]" />{{ settings.enabled ? '运行中' : '已停止' }}</p><p>外部 AI 应用按授权范围读取本机资料。</p><UButton :disabled="operation !== null" @click="draft.enabled = !settings.enabled; saveSettings()">{{ settings.enabled ? '停止' : '启动' }}</UButton></div>
              <div><h3>可访问范围</h3><strong>仅本地</strong><p>本地 <span class="muted">局域网　远程</span></p><p>服务仅监听回环地址。</p></div>
            </div>
          </section>
          <section class="access-card" data-testid="agent-activity">
            <div class="log-heading"><h2>调用趋势</h2><div class="range"><UButton v-for="value in [1, 7, 30]" :key="value" :variant="days === value ? 'soft' : 'ghost'" :aria-pressed="days === value" @click="days = value">{{ value === 1 ? '24 小时' : value + ' 天' }}</UButton></div></div>
            <div class="stat-row"><div><strong>{{ activity?.total_calls ?? '—' }}</strong><span>次调用</span></div><div><strong>{{ activity?.read_documents ?? '—' }}</strong><span>份文档读取</span></div><div><strong>{{ activity?.failed_calls ?? '—' }}</strong><span>次失败</span></div></div>
            <div v-if="activity" class="trend" aria-label="调用趋势图"><div v-for="point in chartPoints" :key="point.date" :title="point.date + ' · ' + point.calls + ' 次'" class="trend-column"><div :style="{ height: Math.max(2, point.calls / maxCalls * 88) + 'px' }" /><small>{{ point.date.slice(5) }}</small></div></div><p>统计时间使用 UTC，按实际调用记录计算。</p>
          </section>
          <section class="access-card recent-access"><div class="log-heading"><h2>最近访问</h2><div class="range"><UButton :variant="recentTab === 'files' ? 'soft' : 'ghost'" :aria-pressed="recentTab === 'files'" @click="recentTab = 'files'">文件</UButton><UButton :variant="recentTab === 'apps' ? 'soft' : 'ghost'" :aria-pressed="recentTab === 'apps'" @click="recentTab = 'apps'">AI 应用</UButton></div></div>
            <template v-if="recentTab === 'files'"><p v-if="!activity?.recent_files.length">暂无文档读取记录。</p><div v-for="file in activity?.recent_files" :key="file.document_id + file.at" class="recent-row"><span>{{ file.title }}</span><small>{{ file.client }} · {{ displayTime(file.at) }}</small></div></template>
            <template v-else><p v-if="!activity?.clients.length">暂无 AI 应用调用记录。</p><div v-for="client in activity?.clients" :key="client.client" class="recent-row"><span>{{ client.client }}</span><small>{{ displayTime(client.last_at) }}</small></div></template>
          </section>
          <section class="access-card app-stats"><div class="log-heading"><h2>AI 应用使用统计</h2><div class="range"><UButton v-for="value in [1, 7, 30]" :key="value" :variant="days === value ? 'soft' : 'ghost'" :aria-pressed="days === value" @click="days = value">{{ value === 1 ? "24 小时" : value + " 天" }}</UButton></div></div><p v-if="!activity?.clients.length">所选时间范围没有调用。</p><div v-for="client in activity?.clients" :key="client.client" class="client-stat"><span>{{ client.client }}</span><UProgress :max="Math.max(1, activity?.total_calls ?? 1)" :model-value="client.calls" :aria-label="client.client + '调用次数'" /><strong>{{ client.calls }}</strong></div></section>
          <h2>管理</h2>
          <form class="access-card" @submit.prevent="saveSettings">
            <h2>允许本机访问</h2>
            <p data-testid="agent-status">{{ settings.enabled ? "访问已启用" : "访问已关闭" }}</p>
            <label class="check-row">
              <USwitch v-model="draft.enabled" aria-label="启用本机 Agent 访问" data-testid="agent-enabled" :disabled="operation !== null" />
              <span>启用本机 Agent 访问</span>
            </label>
            <fieldset :disabled="operation !== null">
              <legend>允许访问的知识库</legend>
              <p v-if="!libraries.length">还没有本地知识库。可在「资料库」中创建。</p>
              <label v-for="library in libraries" :key="library.id" class="check-row">
                <UCheckbox :model-value="draft.library_ids.includes(library.id)" :aria-label="library.name" :disabled="operation !== null" :data-testid="'agent-library-' + library.id" @update:model-value="setLibrary(library.id, $event === true)" />
                <span>{{ library.name }} <small>@{{ library.slug }}</small></span>
              </label>
            </fieldset>
            <label class="check-row">
              <USwitch v-model="draft.notes_write_enabled" aria-label="允许保存授权库内的笔记" data-testid="agent-notes-write" :disabled="operation !== null" />
              <span>允许保存授权库内的笔记</span>
            </label>
            <div class="recent-row"><span>允许局域网访问</span><span class="muted">已关闭 · 本机版本</span><USwitch disabled aria-label="允许局域网访问" /></div><div class="recent-row"><span>允许远程访问（公网）</span><span class="muted">未连接 · 本机版本</span><USwitch disabled aria-label="允许远程访问" /></div>
            <p>新建笔记须满足授权库的笔记标签组。编辑须基于完整正文及最新版本。</p>
            <p v-if="draft.enabled && !selectedIds.length">启用前请选择至少一个仍存在的知识库。</p>
            <p v-if="settings.enabled">当前授权：{{ activeLibraries.map(({ name }) => name).join("、") || "无可访问的知识库" }}</p>
            <div><UButton type="submit" data-testid="agent-save" :disabled="operation !== null || (draft.enabled && !selectedIds.length)">保存访问设置</UButton></div>
          </form>

          <section class="access-card"><h2>隐私数据防护</h2><p>自动隐藏敏感数据，管理应用会话提醒和文件夹例外。</p><UButton @click="emit('showPrivacy')">打开隐私数据防护</UButton></section>
          <section class="access-card">
            <h2>集成</h2>
            <p v-if="integrationError" role="alert">{{ integrationError }} <UButton @click="loadIntegration">重试</UButton></p>
            <p v-if="integration">MCP {{ integration.mcp.ready ? "已就绪" : "未就绪" }} · CLI {{ integration.cli.ready ? "已就绪" : "未就绪" }} · Skills {{ integration.skills.installed ? "已安装" : "未安装" }}</p>
            <UButton data-testid="agent-view-config" :disabled="!integration" @click="showConfig = !showConfig">{{ showConfig ? "收起 MCP 接入配置" : "查看 MCP 接入配置" }}</UButton><UButton v-if="showConfig" data-testid="agent-copy-config" @click="copyConfig">复制配置</UButton>
            <pre v-if="integration && showConfig" class="config" data-testid="agent-mcp-config">{{ JSON.stringify(integration.mcp.config, null, 2) }}</pre><p v-if="copyNotice" role="status">{{ copyNotice }}</p>
            <h3>访问令牌</h3>
            <p>CLI 与 MCP 从 <code>LINKLY_AGENT_TOKEN</code> 读取本机访问令牌。</p>
            <p>在项目目录运行 <code>node tools/linkly.mjs --help</code> 查看命令。MCP 客户端使用同一脚本的 <code>mcp</code> 子命令。</p>
            <p v-if="settings.token_configured">已配置令牌。生成新令牌会使旧令牌失效。</p>
            <div>
              <UButton type="button" data-testid="agent-rotate-token" :disabled="operation !== null" @click="rotateToken">
                {{ settings.token_configured ? "轮换令牌" : "生成令牌" }}
              </UButton>
            </div>
            <template v-if="token">
              <label class="token-label">新令牌
                <UInput v-model="token" type="text" readonly autocomplete="off" spellcheck="false" data-testid="agent-token" />
              </label>
              <p>请复制并妥善保存。离开此页面后将不再显示。</p>
              <div><UButton type="button" @click="token = ''">隐藏令牌</UButton></div>
            </template>
          </section>
          <section class="access-card" data-testid="agent-advanced"><h2>高级</h2>
            <template v-if="integration"><div class="recent-row"><span>本机 CLI · {{ integration.cli.version }}</span><small>{{ integration.cli.ready ? '已就绪' : '未就绪' }}</small></div><div class="recent-row"><span>本机 Skills · {{ integration.skills.version }}</span><small>{{ integration.skills.installed ? '已安装' : '未安装' }}</small></div><p>{{ integration.update_source }}</p>
            <div class="range"><UButton data-testid="agent-skills-install" :disabled="integrationBusy" @click="integrationAction(integration.skills.installed ? 'update' : 'install')">{{ integration.skills.installed ? '更新 Skills' : '安装 Skills' }}</UButton><UButton :disabled="integrationBusy || !integration.skills.installed" @click="integrationAction('open-directory')">打开目录</UButton><UButton data-testid="agent-skills-uninstall" :disabled="integrationBusy || !integration.skills.installed" @click="integrationAction('uninstall')">卸载 Skills</UButton></div></template>
            <label class="check-row"><USwitch aria-label="随本项目版本更新本机 Skills" :model-value="activity?.settings.auto_update ?? false" :disabled="!activity || activitySettingsBusy" @update:model-value="saveActivitySetting('auto_update', $event)" />随本项目版本更新本机 Skills</label>
            <label class="check-row"><USwitch aria-label="记录访问日志" data-testid="agent-record-logs" :model-value="activity?.settings.record_logs ?? false" :disabled="!activity || activitySettingsBusy" @update:model-value="saveActivitySetting('record_logs', $event)" />记录访问日志</label><p>日志保留 40 天。关闭后停止新增记录，既有记录仍可查看。</p>
          </section>
        </template>
      </template>

      <section v-else class="access-card">
        <div class="log-heading">
          <h2>调用记录</h2><div class="range"><UButton aria-label="前一天" icon="i-heroicons-chevron-left" @click="shiftDate(-1)" /><UInput v-model="date" aria-label="日志日期" data-testid="agent-log-date" type="date" :max="today()" /><span v-if="date === today()">今天</span><UButton aria-label="后一天" icon="i-heroicons-chevron-right" :disabled="date >= today()" @click="shiftDate(1)" /></div>
          <UButton type="button" :disabled="logsLoading" @click="loadLogs">刷新</UButton>
        </div>
        <div class="range"><label>应用 <UInput v-model.lazy="clientFilter" aria-label="应用" data-testid="agent-log-client" placeholder="全部应用" /></label><label>工具 <USelect v-model="toolSelection" :items="toolOptions" aria-label="工具" data-testid="agent-log-tool" /></label><UButton @click="integrationAction('open-logs')">打开日志目录</UButton></div><p>UTC 日期 · {{ activity?.date_total ?? 0 }} 条访问记录 · {{ activity?.date_documents ?? 0 }} 份文档。记录列表最多显示 500 条，汇总不受此限制。</p>
        <p v-if="activityError" role="alert">{{ activityError }}</p>
        <p v-if="logError" role="alert">{{ logError }}</p>
        <p v-else-if="logsLoading" role="status">正在读取调用记录…</p>
        <p v-else-if="!logs.length">暂无调用记录。</p>
        <table v-else>
          <thead><tr><th scope="col">时间</th><th scope="col">应用</th><th scope="col">操作</th><th scope="col">结果</th><th scope="col">耗时</th><th scope="col">文档</th></tr></thead>
          <tbody>
            <tr v-for="log in logs" :key="log.id" data-testid="agent-log-row">
              <td>{{ displayTime(log.at) }}</td>
              <td>{{ log.client || "未识别应用" }}</td>
              <td>{{ operationLabels[log.operation] ?? log.operation }}</td>
              <td>{{ log.status >= 200 && log.status < 300 ? "成功" : "未成功" }} · {{ log.status }}<small v-if="log.error" class="log-failure">{{ log.error }}</small></td>
              <td>{{ log.duration_ms ?? 0 }} ms</td><td>{{ log.document_id ?? "—" }}</td>
            </tr>
          </tbody>
        </table>
        <h3>被读取的文档</h3><p v-if="!activity?.date_files.length">暂无文档读取记录。</p><div v-for="file in activity?.date_files" :key="file.document_id + file.at" class="recent-row"><span>{{ file.title }}</span><small>{{ file.client }} · {{ displayTime(file.at) }}</small></div>
      </section>
  </div>
</template>

<style scoped>
.agent-workspace { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 16px; }
.agent-workspace > * { grid-column: 1 / -1; }
.agent-workspace h2, .agent-workspace p { margin: 0; }
.agent-workspace p, small { color: var(--ui-text-muted); }
.access-tabs, .log-heading { display: flex; gap: 8px; align-items: center; }
.access-tabs { justify-self: start; padding: 4px; background: var(--ui-bg-muted); border-radius: var(--ui-radius); flex-wrap: wrap; }
.access-card { display: grid; gap: 12px; padding: 16px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); min-width: 0; }
fieldset { border: 1px solid var(--ui-border); border-radius: var(--ui-radius); min-width: 0; padding: 12px; }
fieldset p { padding: 5px 0 8px; }
.check-row { display: flex; align-items: center; gap: 8px; padding-block: 4px; }
.token-label { display: grid; gap: 6px; }
.log-heading { justify-content: space-between; flex-wrap: wrap; }
table { width: 100%; border-collapse: collapse; text-align: start; }
th, td { padding: 8px; border-bottom: 1px solid var(--ui-border); text-align: start; }
.overview-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 24px; }
.overview-grid > div { display: grid; gap: 8px; }
h3 { font-size: 14px; margin: 0; }
.status-dot { display: inline-block; width: 8px; height: 8px; border-radius: 50%; background: var(--ui-text-dimmed); margin-right: 6px; }
.status-dot.online { background: var(--ui-success); }
.muted { color: var(--ui-text-dimmed); }
.range { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.range label { display: flex; gap: 6px; align-items: center; }
.stat-row { display: flex; gap: 36px; }
.stat-row > div { display: grid; gap: 4px; }
.stat-row strong { font-size: 27px; }
.stat-row span { font-size: 12px; color: var(--ui-text-muted); }
.trend { display: flex; align-items: flex-end; gap: 5px; min-height: 112px; overflow: auto; }
.trend-column { flex: 1; min-width: 20px; text-align: center; }
.trend-column > div { background: var(--ui-primary); min-width: 9px; border-radius: var(--ui-radius) var(--ui-radius) 0 0; }
.trend-column small { font-size: 9px; white-space: nowrap; }
.recent-row { display: flex; justify-content: space-between; gap: 12px; padding: 8px 0; border-bottom: 1px solid var(--ui-border); }
.recent-row span { overflow-wrap: anywhere; }
.client-stat { display: grid; grid-template-columns: 140px 1fr 40px; gap: 12px; align-items: center; }
.config { font-size: 11px; white-space: pre-wrap; overflow-wrap: anywhere; background: var(--ui-bg-muted); padding: 12px; }
.agent-workspace > .status-overview, .agent-workspace > .recent-access { grid-column: 1 / 3; }
.agent-workspace > [data-testid=agent-activity], .agent-workspace > .app-stats { grid-column: 3 / 5; }
.status-overview .overview-grid > div { padding: 16px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.status-overview .overview-grid > div:first-child { background: color-mix(in srgb, var(--ui-success) 10%, var(--ui-bg)); }
.log-failure { display: block; color: var(--ui-error); margin-top: 4px; }
@media(max-width: 1100px) { .agent-workspace > .status-overview, .agent-workspace > [data-testid=agent-activity] { grid-column: 1 / -1; } }
@media(max-width: 800px) { .agent-workspace > .recent-access, .agent-workspace > .app-stats { grid-column: 1 / -1; } }
@media(max-width: 700px) { .overview-grid { grid-template-columns: 1fr; } .stat-row { gap: 18px; } .recent-row { flex-direction: column; } .client-stat { grid-template-columns: minmax(80px, 1fr) 1fr 40px; } }
</style>
