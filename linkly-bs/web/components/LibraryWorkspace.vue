<script setup lang="ts">
import type { Mention } from "~/types/chat"
interface LibraryConfig {
  name: string
  slug: string
  description?: string
  root_ids: number[]
  note_tag_groups: string[][]
}

interface Library extends LibraryConfig {
  id: number
  count: number
}

interface Entry {
  id: number
  title: string
  path: string
  status: string
  format: string
  modified_at?: number | null
  size?: number | null
  sources?: string[]
}

interface Listing {
  entries: Entry[]
  truncated: boolean
}

const props = defineProps<{
  roots: { id: number | string; path: string; status: string }[]
  indexStatus?: { discovered: number; paused: boolean } | null
}>()

const emit = defineEmits<{
  "chat-with": [mention: Mention]
  "show-sources": []
  "manage-roots": []
  "add-root": []
  "open-document": [id: number]
  "search-library": [library: Library]
  changed: []
}>()

const endpoint = "/api/v1/libraries"
const libraries = ref<Library[]>([])
const selectedId = ref<number | null>(null)
const selected = computed(() => libraries.value.find(({ id }) => id === selectedId.value))
const listing = ref<Listing | null>(null)
const error = ref("")
const entriesError = ref("")
const query = ref("")
const type = ref("")
const state = ref("")
const source = ref("")
const order = ref("modified")
const editorOpen = ref(false)
let editorTrigger: HTMLElement | null = null
const allValue = "__all__"
const typeSelection = computed({ get: () => type.value || allValue, set: (value: string) => { type.value = value === allValue ? "" : value } })
const stateSelection = computed({ get: () => state.value || allValue, set: (value: string) => { state.value = value === allValue ? "" : value } })
const sourceSelection = computed({ get: () => source.value || allValue, set: (value: string) => { source.value = value === allValue ? "" : value } })
const orderItems = [{ label: "修改时间", value: "modified" }, { label: "名称", value: "name" }]
const editingId = ref<number | null>(null)
const form = ref({ name: "", slug: "", description: "", roots: [] as number[], groups: [] as string[] })
const manualSlug = ref(false)
const formError = ref("")
const saving = ref(false)
const confirmingDelete = ref(false)
let entriesRequest = 0
let librariesRequest = 0
let refresh: ReturnType<typeof setInterval> | undefined

const types = {
  pdf: "PDF",
  text: "Markdown 与纯文本",
  word: "Word 文档",
  spreadsheet: "表格",
  slides: "演示文稿",
  html: "网页",
  epub: "电子书",
}

const sources = computed(() => [...new Set((listing.value?.entries ?? []).flatMap((entry) => entry.sources ?? []))].sort())
const entryStates = { ready: "就绪", pending: "待处理", failed: "无法解析" }
const typeItems = [{ label: "类型", value: allValue }, ...Object.entries(types).map(([value, label]) => ({ value, label }))]
const stateItems = [{ label: "状态", value: allValue }, ...Object.entries(entryStates).map(([value, label]) => ({ value, label }))]
const sourceItems = computed(() => [{ label: "来源", value: allValue }, ...sources.value.map((value) => ({ value, label: value }))])
function setRoot(id: number, checked: boolean) {
  form.value.roots = checked ? [...new Set([...form.value.roots, id])] : form.value.roots.filter((item) => item !== id)
}
const visible = computed(() => {
  const term = query.value.trim().toLocaleLowerCase()
  return (listing.value?.entries ?? [])
    .filter((entry) => !type.value || entry.format === type.value)
    .filter((entry) => !state.value || entry.status === state.value)
    .filter((entry) => !source.value || entry.sources?.includes(source.value))
    .filter((entry) => !term || entry.title.toLocaleLowerCase().includes(term))
    .sort((left, right) => {
      const names = left.title.localeCompare(right.title, "zh-CN")
      return order.value === "modified" ? (right.modified_at ?? 0) - (left.modified_at ?? 0) || names : names
    })
})

function message(cause: unknown, fallback: string) {
  return (cause as { data?: { message?: string } })?.data?.message ?? fallback
}

async function loadLibraries() {
  const request = ++librariesRequest
  try {
    const result = await $fetch<Library[]>(endpoint)
    if (request !== librariesRequest) return
    libraries.value = result
    error.value = ""
    if (!libraries.value.some(({ id }) => id === selectedId.value)) selectedId.value = libraries.value[0]?.id ?? null
  } catch (cause) {
    if (request === librariesRequest) error.value = message(cause, "无法读取知识库。")
  }
}

async function loadEntries() {
  const request = ++entriesRequest
  if (selectedId.value === null) return
  try {
    const result = await $fetch<Listing>(endpoint + "/" + selectedId.value + "/entries")
    if (request === entriesRequest) {
      listing.value = result
      entriesError.value = ""
    }
  } catch (cause) {
    if (request === entriesRequest) {
      listing.value = null
      entriesError.value = message(cause, "无法读取库内文档。")
    }
  }
}

watch(selectedId, () => {
  listing.value = null
  entriesError.value = ""
  query.value = ""
  state.value = ""
  source.value = ""
  type.value = ""
  void loadEntries()
})

function automaticSlug() {
  if (manualSlug.value) return
  const base = form.value.name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "")
  form.value.slug = (base.length >= 6 ? base : base ? "library-" + base : "library-" + Date.now().toString(36)).slice(0, 60).replace(/-$/, "")
}

function openEditor(library?: Library) {
  editingId.value = library?.id ?? null
  form.value = {
    name: library?.name ?? "",
    slug: library?.slug ?? "",
    description: library?.description ?? "",
    roots: library ? library.root_ids.filter((id) => props.roots.some((root) => Number(root.id) === id)) : [],
    groups: library?.note_tag_groups.map((group) => group.join("，")) ?? [],
  }
  manualSlug.value = !!library
  formError.value = ""
  confirmingDelete.value = false
  if (document.activeElement instanceof HTMLElement) editorTrigger = document.activeElement
  editorOpen.value = true
}

async function save() {
  const name = form.value.name.trim()
  const slug = form.value.slug.trim()
  if (!name || !/^[a-z0-9][a-z0-9-]{4,58}[a-z0-9]$/.test(slug)) {
    formError.value = "填写库标题，并使用 6–60 位小写字母、数字或连字符作为库标识，首尾须为字母或数字。"
    return
  }

  saving.value = true
  formError.value = ""
  const id = editingId.value
  try {
    const body: LibraryConfig = {
      name,
      slug,
      description: form.value.description.trim(),
      root_ids: form.value.roots,
      note_tag_groups: form.value.groups
        .map((group) => group.split(/[,，]/).map((tag) => tag.trim().replace(/^#/, "")).filter(Boolean))
        .filter((group) => group.length > 0),
    }
    const library = await $fetch<Library>(id ? endpoint + "/" + id : endpoint, {
      method: id ? "PUT" : "POST",
      body,
    })
    ++librariesRequest
    libraries.value = libraries.value.some((item) => item.id === library.id)
      ? libraries.value.map((item) => item.id === library.id ? library : item)
      : [...libraries.value, library]
    selectedId.value = library.id
    editorOpen.value = false
    emit("changed")
    await loadEntries()
  } catch (cause) {
    formError.value = message(cause, "无法保存知识库。")
  } finally {
    saving.value = false
  }
}

async function deleteLibrary() {
  const id = editingId.value
  if (id === null) return
  saving.value = true
  try {
    await $fetch(endpoint + "/" + id, { method: "DELETE" })
    editorOpen.value = false
    await loadLibraries()
    emit("changed")
  } catch (cause) {
    formError.value = message(cause, "无法删除知识库。")
  } finally {
    saving.value = false
  }
}

onMounted(() => {
  void loadLibraries()
  refresh = setInterval(async () => {
    if (saving.value || editorOpen.value) return
    await loadLibraries()
    await loadEntries()
  }, 3500)
})
onUnmounted(() => clearInterval(refresh))
</script>

<template>
  <aside class="library-panel">
    <header class="panel-title">
      <strong>资料库</strong>
      <div>
        <UButton type="button" title="管理资料来源" aria-label="管理资料来源" @click="emit('manage-roots')" icon="i-heroicons-bars-3" />
        <UButton type="button" title="添加新目录" aria-label="添加新目录" @click="emit('add-root')" icon="i-heroicons-plus" />
      </div>
    </header>
    <div class="tabs" role="group" aria-label="资料库页签">
      <UButton type="button" variant="ghost" aria-pressed="false" @click="emit('show-sources')">资料</UButton>
      <UButton type="button" variant="soft" aria-pressed="true">库</UButton>
    </div>
    <section class="library-tree">
      <div class="panel-title">
        <h2>我的库</h2>
        <UButton type="button" aria-label="新建库" title="新建库" data-testid="library-create-open" @click="openEditor()" icon="i-heroicons-plus" />
      </div>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-else-if="!libraries.length">还没有创建库</p>
      <UButton v-for="library in libraries" :key="library.id" type="button" variant="ghost" class="library-row"
        :color="selectedId === library.id ? 'primary' : 'neutral'" :aria-current="selectedId === library.id ? 'true' : undefined" @click="selectedId = library.id">
        <span>{{ library.name }}</span><small>{{ library.count }}</small>
      </UButton>
      <h2>已连接的云端库</h2>
      <p>云端库尚未接入</p>
    </section>
    <footer class="panel-footer">
      <span>{{ indexStatus?.discovered ?? "—" }} 个文档</span>
      <span>{{ indexStatus?.paused ? "正文已暂停" : indexStatus ? "索引服务运行中" : "索引状态未知" }}</span>
    </footer>
  </aside>

  <section class="library-content" aria-label="库内容">
    <template v-if="selected">
      <header class="library-heading">
        <div class="library-identity">
          <UIcon class="library-icon" name="i-heroicons-book-open" aria-hidden="true" />
          <h2>{{ selected.name }}</h2>
          <small>@{{ selected.slug }}</small>
        </div>
        <UButton type="button" title="库设置" aria-label="库设置" data-testid="library-settings" @click="openEditor(selected)" icon="i-heroicons-cog-6-tooth" />
      </header>
      <div class="library-tools">
        <USelect v-model="order" :items="orderItems" aria-label="库内排序" />
        <USelect v-model="typeSelection" :items="typeItems" aria-label="库内类型" />
        <USelect v-model="stateSelection" :items="stateItems" aria-label="库内状态" />
        <USelect v-model="sourceSelection" :items="sourceItems" aria-label="库内来源" />
        <UInput v-model="query" type="search" placeholder="在此搜索" aria-label="筛选库内文件名" />
        <UButton data-testid="library-chat" @click="emit('chat-with', {kind: 'library', id: selected.id})">与此库对话</UButton>
        <UButton type="button" data-testid="library-search" @click="emit('search-library', selected)">搜索库内正文</UButton>
      </div>
      <div class="library-table">
        <table>
          <thead><tr><th>名称</th><th>来源</th><th>修改</th><th>大小</th></tr></thead>
          <tbody>
            <tr v-for="entry in visible" :key="entry.id">
              <td><UButton type="button" data-testid="library-entry" :title="entry.path" @click="emit('open-document', entry.id)">{{ entry.title }}</UButton><UButton variant="ghost" icon="i-heroicons-chat-bubble-left-right" data-testid="library-chat-document" :aria-label="`与${entry.title}对话`" @click="emit('chat-with', {kind: 'document', id: entry.id})" /></td>
              <td :title="entry.path">{{ entry.sources?.join('、') || entry.path.split(/[\\/]/).at(-2) || '—' }}</td>
              <td>{{ entry.modified_at == null ? '—' : new Date(entry.modified_at).toLocaleDateString('zh-CN') }}</td>
              <td>{{ entry.size == null ? '—' : entry.size < 1024 ? entry.size + ' B' : (entry.size / 1024).toFixed(1) + ' KB' }}</td>
            </tr>
          </tbody>
        </table>
        <p v-if="entriesError" class="empty" role="alert">{{ entriesError }}</p>
        <p v-else-if="!listing" class="empty" role="status">正在读取库内文档…</p>
        <p v-else-if="!visible.length" class="empty">{{ listing.entries.length ? "没有匹配的资料" : "这个库里还没有已索引的文件。" }}</p>
      </div>
      <footer class="content-footer">
        <span>{{ selected.root_ids.length }} 个目录 · {{ visible.length }} 个文档</span>
        <span v-if="listing?.truncated">仅显示部分结果</span>
        <span class="cloud-state">未推到云端</span>
      </footer>
    </template>
    <p v-else class="empty">创建库后可按资料夹和笔记标签组织文档。</p>
  </section>

  <UModal :open="editorOpen" :title="editingId === null ? '创建库' : '库设置'" :dismissible="!saving" :close="!saving" @update:open="(open) => { if (!saving) editorOpen = open }" @after:leave="editorTrigger?.focus()">
    <template #body>
    <form class="library-editor" @submit.prevent="save">
      <label>库标题 <UInput v-model="form.name" data-testid="library-title" maxlength="100" required @update:model-value="automaticSlug" /></label>
      <label>库标识 <UInput v-model="form.slug" data-testid="library-slug" maxlength="60" required @update:model-value="manualSlug = true" /></label>
      <label>描述 <UTextarea v-model="form.description" :rows="2" /></label>
      <fieldset v-if="editingId !== null">
        <legend>资料夹来源</legend>
        <p v-if="!roots.length">先在资料页添加资料夹。</p>
        <UCheckbox v-for="root in roots" :key="root.id" :model-value="form.roots.includes(Number(root.id))" :label="root.path" :aria-label="root.path" data-testid="library-root" @update:model-value="(checked) => setRoot(Number(root.id), checked === true)" />
      </fieldset>
      <fieldset v-if="editingId !== null">
        <legend>笔记标签来源</legend>
        <p>同组标签需全部匹配，不同组满足任意一组即可。</p>
        <div v-for="(_, index) in form.groups" :key="index" class="tag-group">
          <UInput v-model="form.groups[index]" :aria-label="'标签组 ' + (index + 1)" placeholder="例如 项目/测试，验收" data-testid="library-tag-group" />
          <UButton type="button" :aria-label="'移除标签组 ' + (index + 1)" @click="form.groups.splice(index, 1)">移除</UButton>
        </div>
        <UButton type="button" data-testid="library-add-tag-group" @click="form.groups.push('')">添加标签组</UButton>
      </fieldset>
      <p v-if="formError" role="alert">{{ formError }}</p>
      <footer>
        <UButton v-if="editingId !== null && !confirmingDelete" color="error" type="button" :disabled="saving" @click="confirmingDelete = true">删除库</UButton>
        <template v-if="confirmingDelete">
          <span>已索引的文件仍保留。</span>
          <UButton color="error" type="button" :disabled="saving" @click="deleteLibrary">确认删除库</UButton>
        </template>
        <UButton type="button" :disabled="saving" @click="editorOpen = false">取消</UButton>
        <UButton type="submit" color="primary" data-testid="library-save" :disabled="saving">保存</UButton>
      </footer>
    </form>
    </template>
  </UModal>
</template>

<style scoped>
.library-panel, .library-content { min-width: 0; display: flex; flex-direction: column; }
.library-panel { border-right: 1px solid var(--ui-border); }
.panel-title, .library-heading, footer, .tag-group { display: flex; align-items: center; gap: 8px; }
.panel-title, .library-heading { justify-content: space-between; }
.panel-title { min-height: 42px; padding: 4px 10px; }
.tabs { display: grid; grid-template-columns: 1fr 1fr; gap: 3px; margin: 0 8px 7px; }
.library-tree { flex: 1; padding: 4px 8px; }
.panel-footer, .content-footer { border-top: 1px solid var(--ui-border); }
.panel-footer { justify-content: space-between; }
.cloud-state { margin-left: auto; }
.library-tree h2, .library-tree p { font-size: 13px; margin: 7px 4px; }
.library-tree p, small, .empty, footer { color: var(--ui-text-muted); }
.library-row { width: 100%; justify-content: space-between; text-align: start; margin-bottom: 3px; overflow-wrap: anywhere; }
.library-heading { padding: 10px 14px; border-bottom: 1px solid var(--ui-border); }
.library-heading h2 { margin: 0; font-size: 16px; }
.library-identity { display: flex; align-items: center; flex-wrap: wrap; gap: 7px; }
.library-icon { background: var(--ui-primary); color: var(--ui-text-inverted); padding: 3px 6px; border-radius: var(--ui-radius); }
.library-tools { display: flex; flex-wrap: wrap; gap: 6px; padding: 9px 14px; }
.library-table { flex: 1; overflow-x: auto; }
table { width: 100%; table-layout: fixed; border-collapse: collapse; text-align: start; font-size: 13px; }
th, td { padding: 8px 10px; border-bottom: 1px solid var(--ui-border); overflow-wrap: anywhere; text-align: start; }
th:first-child { width: 40%; }
th:nth-child(2) { width: 28%; }
.empty { padding: 24px 12px; text-align: center; }
.library-table:has(.empty) { display: flex; flex-direction: column; }
.library-table .empty { margin: auto; }
footer { flex-wrap: wrap; padding: 9px 14px; font-size: 12px; }
.library-editor, fieldset { display: grid; gap: 10px; }
.library-editor label { display: grid; gap: 4px; }
.tag-group { align-items: center; }
fieldset { border: 1px solid var(--ui-border); }
fieldset p { color: var(--ui-text-muted); font-size: 13px; margin: 0; }
.library-editor footer { justify-content: flex-end; padding: 4px; }
@media (max-width: 680px) { .library-panel { border-right: 0; border-bottom: 1px solid var(--ui-border); } }
</style>
