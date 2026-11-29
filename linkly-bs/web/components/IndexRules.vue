<script setup lang="ts">
interface Settings {
  revision: number
  disabled_types: string[]
  global: string[]
  roots: Record<string, string[]>
}

interface Preview {
  excluded: number
  restored: number
  samples: { path: string; reason: string }[]
  unavailable_roots?: number
  suspected_skipped?: number
  suspected_samples?: { path: string; reason: string }[]
}

const props = defineProps<{ roots: { id: number | string; path: string }[] }>()
const emit = defineEmits<{ changed: [] }>()
const endpoint = "/api/v1/index/rules"
const typeGroups = [
  {
    title: "文档",
    types: [
      { key: "pdf", title: "PDF", extensions: "pdf", available: true },
      { key: "word", title: "Word 文档", extensions: "docx · doc · rtf", available: true },
      { key: "text", title: "Markdown 与纯文本", extensions: "md · mdx · txt", available: true },
      { key: "html", title: "网页", extensions: "html · htm", available: true },
      { key: "epub", title: "电子书", extensions: "epub", available: true },
      { key: "spreadsheet", title: "表格", extensions: "xlsx · csv", available: true },
      { key: "slides", title: "演示文稿", extensions: "pptx", available: true },
    ],
  },
  {
    title: "图片与音视频",
    types: [
      { key: "image", title: "图片", extensions: "png · jpg · jpeg · bmp · webp", available: true },
      { key: "audio", title: "音频", extensions: "mp3 · wav · m4a · flac · aac · ogg", available: true },
      { key: "video", title: "视频", extensions: "mp4 · mov · mkv · webm", available: true },
    ],
  },
]
const scopes = computed(() => [
  { key: "global", title: "所有资料夹" },
  ...props.roots.map((root) => ({ key: String(root.id), title: root.path })),
])
const saved = ref<Settings | null>(null)
const draft = ref<Settings | null>(null)
const scope = ref("global")
let opener: HTMLElement | null = null
const input = ref("")
const busy = ref(false)
const pageError = ref("")
const draftError = ref("")
const preview = ref<Preview | null>(null)
const previewing = ref(false)
let previewRequest = 0

const suspected = computed(() => scope.value === "suspected")
const activeScope = computed(() => scopes.value.find((item) => item.key === scope.value))
const dirty = computed(() => JSON.stringify(saved.value) !== JSON.stringify(draft.value))

function patterns(settings: Settings, key: string) {
  return key === "global" ? settings.global : settings.roots[key] ?? []
}

function message(cause: unknown, fallback: string) {
  if (typeof cause === "object" && cause !== null && "data" in cause) {
    const data = cause.data
    if (typeof data === "object" && data !== null && "message" in data && typeof data.message === "string") return data.message
  }
  return fallback
}

async function load() {
  pageError.value = ""
  try {
    saved.value = await $fetch<Settings>(endpoint)
  } catch (cause) {
    pageError.value = message(cause, "无法读取索引规则。")
  }
}

async function save(settings: Settings, isDraft = false) {
  if (busy.value || (isDraft && (!preview.value || previewing.value))) return
  busy.value = true
  pageError.value = ""
  draftError.value = ""
  try {
    saved.value = await $fetch<Settings>(endpoint, { method: "PUT", body: settings })
    if (isDraft) close()
    emit("changed")
  } catch (cause) {
    const error = message(cause, "保存规则失败。")
    if (isDraft) draftError.value = error
    else pageError.value = error
  } finally {
    busy.value = false
  }
}

function toggle(key: string, enabled: boolean) {
  if (!saved.value || busy.value) return
  const keys = saved.value.disabled_types
  if (enabled === !keys.includes(key)) return
  const disabled = enabled ? keys.filter((item) => item !== key) : [...keys, key]
  void save({ ...saved.value, disabled_types: disabled })
}

function open(key: string, event: MouseEvent) {
  if (!saved.value) return
  scope.value = key
  opener = event.currentTarget instanceof HTMLElement ? event.currentTarget : null
  draft.value = { ...saved.value, disabled_types: [...saved.value.disabled_types], global: [...saved.value.global], roots: Object.fromEntries(Object.entries(saved.value.roots).map(([id, values]) => [id, [...values]])) }
  input.value = ""
  draftError.value = ""
  preview.value = null
  void refreshPreview()
}

function close() {
  ++previewRequest
  draft.value = null
}

function restoreFocus(event: Event) {
  event.preventDefault()
  opener?.focus()
}

async function refreshPreview() {
  if (!draft.value) return
  const request = ++previewRequest
  previewing.value = true
  draftError.value = ""
  try {
    const result = await $fetch<Preview>(endpoint + "/preview", { method: "POST", body: draft.value })
    if (request === previewRequest) preview.value = result
  } catch (cause) {
    if (request === previewRequest) {
      preview.value = null
      draftError.value = message(cause, "无法预览规则影响。")
    }
  } finally {
    if (request === previewRequest) previewing.value = false
  }
}

function setPatterns(items: string[]) {
  if (!draft.value || busy.value) return
  if (scope.value === "global") draft.value.global = items
  else draft.value.roots[scope.value] = items
  void refreshPreview()
}

function add() {
  if (!draft.value || !input.value.trim() || busy.value) return
  setPatterns([...patterns(draft.value, scope.value), input.value])
  input.value = ""
}

onMounted(load)
</script>

<template>
  <section class="rules-page">
    <p v-if="pageError" role="alert">{{ pageError }} <UButton @click="load">重新读取</UButton></p>
    <template v-if="saved">
      <section>
        <h2>文件类型</h2>
        <p>关闭后，该类型退出索引和统计，原件保留。</p>
        <div class="rule-card">
          <div v-for="group in typeGroups" :key="group.title" class="type-group">
            <h3>{{ group.title }}</h3>
            <label v-for="type in group.types" :key="type.key" class="rule-row">
              <span><strong>{{ type.title }}</strong><small>{{ type.extensions }}</small></span>
              <span class="type-action">
                <small v-if="!type.available">待接入</small>
                <USwitch :aria-label="type.title" :model-value="type.available && !saved.disabled_types.includes(type.key)" :disabled="busy || !type.available" @update:model-value="toggle(type.key, $event)" />
              </span>
            </label>
          </div>
        </div>
      </section>
      <section>
        <h2>排除规则</h2>
        <p>规则路径相对于各资料夹。全局规则应用于每个资料夹。</p>
        <div class="rule-card">
          <div v-for="item in scopes" :key="item.key" class="rule-row">
            <span><strong>{{ item.title }}</strong><small>{{ patterns(saved, item.key).length }} 条规则</small></span>
            <UButton type="button" :aria-label="'添加规则 ' + item.title" @click="open(item.key, $event)">添加规则</UButton>
          </div>
        </div>
      </section>
      <section>
        <h2>内置规则</h2>
        <div class="rule-card">
          <p>跳过隐藏路径、常见系统和同步软件目录、临时文件、应用数据目录、符号链接和当前未支持的文件格式。</p>
          <p>资料夹内的 <code>.ignore</code> 按所在目录生效。登记目录内的 Git 仓库也读取分层的 <code>.gitignore</code>。</p>
        </div>
      </section>
      <section>
        <h2>疑似密码文件</h2>
        <p>根据文件名判定。需要恢复某个文件时，可在对应资料夹添加 !文件名。</p>
        <div class="rule-card rule-row">
          <span>密码、密钥和恢复码</span>
          <UButton type="button" @click="open('suspected', $event)">查看被跳过的文件</UButton>
        </div>
      </section>
    </template>
    <p v-else-if="!pageError" role="status">正在读取规则…</p>

    <UModal :open="!!draft" :title="suspected ? '疑似密码文件' : '排除规则 · ' + activeScope?.title" :description="suspected ? '根据文件名判定被跳过的文件' : scope === 'global' ? '对每个资料夹都生效' : '仅对当前资料夹生效'" :dismissible="!busy" :close="!busy" :content="{ onCloseAutoFocus: restoreFocus }" :ui="{ content: 'sm:max-w-xl' }" @update:open="!$event && !busy && close()">
      <template #body>
        <div v-if="draft" class="rule-dialog-body">
          <div v-if="!suspected" class="rule-card">
            <p v-if="!patterns(draft, scope).length">还没有规则。</p>
            <div v-for="(pattern, index) in patterns(draft, scope)" :key="index" class="rule-row">
              <code>{{ pattern }}</code>
              <UButton type="button" :aria-label="'移除规则 ' + pattern" :disabled="busy" @click="setPatterns(patterns(draft, scope).filter((_, position) => position !== index))">移除</UButton>
            </div>
            <form @submit.prevent="add">
              <UInput v-model="input" class="rule-input" aria-label="规则" placeholder="例如 *.pdf 或 草稿/" :disabled="busy" />
              <UButton type="submit" :disabled="!input.trim() || busy">添加</UButton>
            </form>
          </div>
          <p v-if="!suspected">支持通配符，尾部 / 表示目录，! 开头表示例外。</p>
          <p v-if="draftError" role="alert">{{ draftError }}</p>
          <section aria-label="规则预览" aria-live="polite">
            <h3>{{ suspected ? "被跳过的文件" : "影响预览" }}</h3>
            <p v-if="previewing">正在计算…</p>
            <template v-else-if="preview">
              <p v-if="suspected" data-testid="suspected-count">共跳过 {{ preview.suspected_skipped ?? 0 }} 个文件</p>
              <p v-else data-testid="rule-preview">新增排除 {{ preview.excluded }} 个 · 恢复 {{ preview.restored }} 个</p>
              <p v-if="preview.unavailable_roots">另有 {{ preview.unavailable_roots }} 个资料夹暂不可访问，未计入预览。</p>
              <ul v-if="(suspected ? preview.suspected_samples : preview.samples)?.length">
                <li v-for="item in suspected ? preview.suspected_samples : preview.samples" :key="item.path"><strong>{{ item.path }}</strong><small>{{ item.reason }}</small></li>
              </ul>
            </template>
          </section>
          <footer v-if="!suspected">
            <p>{{ dirty ? "规则尚未保存" : "规则没有改动" }}</p>
            <UButton type="button" :disabled="busy" @click="close">取消</UButton>
            <UButton type="button" :disabled="!dirty || !preview || previewing || busy" @click="save(draft, true)">保存</UButton>
          </footer>
        </div>
      </template>
    </UModal>
  </section>
</template>

<style scoped>
.rules-page { display: grid; gap: 22px; }
.rules-page h2, .rules-page h3 { margin: 0; font-size: 1rem; }
.rules-page p, small { color: var(--ui-text-muted); margin: 5px 0; }
.rule-card { margin-top: 10px; padding: 12px 16px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
.rule-row, footer, form { display: flex; align-items: center; gap: 12px; }
.rule-row { justify-content: space-between; }
.rule-row + .rule-row { margin-top: 10px; }
.type-group + .type-group { margin-top: 18px; }
.type-group h3 { color: var(--ui-text-muted); margin-bottom: 8px; }
.type-action { display: flex; align-items: center; gap: 8px; }
.rule-row strong, code, li strong { overflow-wrap: anywhere; }
small { display: block; }
.rule-input { min-width: 0; flex: 1; }
.rule-dialog-body { display: grid; gap: 12px; }
ul { max-height: 180px; overflow: auto; padding-left: 20px; overflow-wrap: anywhere; }
footer { margin-top: 14px; }
footer p { flex: 1; }
</style>
