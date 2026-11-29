<script setup lang="ts">
import type { Mention } from "~/types/chat"
interface Root {
  id: number | string
  path: string
  status: string
}

interface Entry {
  name: string
  path: string
  kind: "directory" | "file"
  modified_at: number | null
  size: number | null
  status: "pending" | "ready" | "failed" | null
  id: number | null
}

interface Listing {
  entries: Entry[]
  truncated: boolean
}

const props = defineProps<{
  roots: Root[]
  initialTab?: "sources" | "libraries"
  indexStatus?: { discovered: number; paused: boolean } | null
}>()

const emit = defineEmits<{
  "chat-with": [mention: Mention]
  changed: []
  "open-document": [id: number]
  "search-library": [library: { id: number; name: string; slug: string }]
}>()

function chatEntry(entry?: Entry) {
  if (!root.value) return;
  const rootId = Number(root.value.id);
  if (!Number.isSafeInteger(rootId) || rootId <= 0) return;
  if (entry?.kind === 'file') {
    if (entry.id !== null) emit('chat-with', { kind: 'document', id: entry.id });
  } else emit('chat-with', { kind: 'folder', root_id: rootId, relative_path: entry?.path ?? relativePath.value });
}
const tab = ref<"sources" | "libraries">(props.initialTab ?? "sources")
const selectedId = ref<Root["id"] | null>(null)
const relativePath = ref("")
const listing = ref<Listing | null>(null)
const listingError = ref("")
const loading = ref(false)
const query = ref("")
const sort = ref<"name" | "modified" | "size">("name")
const directoriesFirst = ref(true)
const typeFilter = ref("")
const stateFilter = ref("")
const modal = ref<"manage" | "add" | null>(null)
let modalTrigger: HTMLElement | null = null
const allValue = "__all__"
const typeSelection = computed({ get: () => typeFilter.value || allValue, set: (value: string) => { typeFilter.value = value === allValue ? "" : value } })
const stateSelection = computed({ get: () => stateFilter.value || allValue, set: (value: string) => { stateFilter.value = value === allValue ? "" : value } })
const sortItems = [{ label: "名称", value: "name" }, { label: "修改时间", value: "modified" }, { label: "大小", value: "size" }]
const typeItems = [{ label: "类型", value: allValue }, ...Object.entries({ ".md": "Markdown", ".mdx": "MDX", ".txt": "TXT", ".pdf": "PDF", ".docx,.doc,.rtf": "Word 文档", ".xlsx": "XLSX", ".csv": "CSV", ".pptx": "PPTX", ".html,.htm": "网页", ".epub": "EPUB", ".png,.jpg,.jpeg,.bmp,.webp": "图片" }).map(([value, label]) => ({ value, label }))]
const stateItems = [{ label: "全部状态", value: allValue }, ...Object.entries({ pending: "待处理", ready: "就绪", failed: "无法解析" }).map(([value, label]) => ({ value, label }))]
const sourcePath = ref("")
const modalError = ref("")
const busy = ref(false)

const statusText = { pending: "待处理", ready: "就绪", failed: "无法解析" }
const collator = new Intl.Collator("zh-CN", { numeric: true, sensitivity: "base" })
const root = computed(() => props.roots.find((item) => item.id === selectedId.value))
const crumbs = computed(() => {
  const parts = relativePath.value.split("/").filter(Boolean)
  return parts.map((name, index) => ({ name, path: parts.slice(0, index + 1).join("/") }))
})
const allEntries = computed(() => listing.value?.entries ?? [])
const childDirectories = computed(() => allEntries.value.filter((entry) => entry.kind === "directory"))
const entries = computed(() => {
  const keyword = query.value.trim().toLocaleLowerCase()
  return allEntries.value
    .filter((entry) => entry.name.toLocaleLowerCase().includes(keyword))
    .filter((entry) => !typeFilter.value || (entry.kind === "file" && typeFilter.value.split(",").some((extension) => entry.name.toLocaleLowerCase().endsWith(extension))))
    .filter((entry) => !stateFilter.value || (entry.kind === "file" && (entry.status ?? "pending") === stateFilter.value))
    .sort((left, right) => {
      if (directoriesFirst.value && left.kind !== right.kind) return left.kind === "directory" ? -1 : 1
      const nameOrder = collator.compare(left.name, right.name)
      if (sort.value === "modified") return (right.modified_at ?? 0) - (left.modified_at ?? 0) || nameOrder
      if (sort.value === "size") return (right.size ?? 0) - (left.size ?? 0) || nameOrder
      return nameOrder
    })
})
const directoryCount = computed(() => entries.value.filter((entry) => entry.kind === "directory").length)

function rootName(path: string) {
  return path.split(/[\\/]+/).filter(Boolean).at(-1) ?? path
}

function message(cause: unknown) {
  const response = cause as { data?: { message?: string }; message?: string }
  return response?.data?.message || response?.message || "本机服务暂不可用。"
}

let lastRequest = 0
async function loadEntries(background = false) {
  const request = ++lastRequest
  if (!root.value || tab.value !== "sources") return
  if (!background) {
    listing.value = null
    listingError.value = ""
    loading.value = true
  }
  try {
    const response = await $fetch<Listing>(`/api/v1/roots/${encodeURIComponent(root.value.id)}/entries`, {
      query: { path: relativePath.value },
    })
    if (request === lastRequest) {
      listing.value = response
      listingError.value = ""
    }
  } catch (cause) {
    if (request === lastRequest) {
      listing.value = null
      listingError.value = message(cause)
    }
  } finally {
    if (request === lastRequest) loading.value = false
  }
}

function selectFolder(id: Root["id"], path = "") {
  selectedId.value = id
  relativePath.value = path
  query.value = ""
  typeFilter.value = ""
  stateFilter.value = ""
}

function openFolder(id: Root["id"], path = "") {
  tab.value = "sources"
  selectFolder(id, path)
}

watch(() => props.roots, (roots) => {
  if (!roots.some((item) => item.id === selectedId.value)) {
    selectFolder(roots[0]?.id ?? "", "")
  }
}, { immediate: true })

watch([() => root.value?.id, relativePath, tab], () => loadEntries(), { immediate: true })
let refreshTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  refreshTimer = setInterval(() => {
    if (!loading.value && modal.value === null) void loadEntries(true)
  }, 3000)
})
onUnmounted(() => clearInterval(refreshTimer))

function showModal(kind: "manage" | "add") {
  if (modal.value === null && document.activeElement instanceof HTMLElement) modalTrigger = document.activeElement
  modalError.value = ""
  sourcePath.value = ""
  modal.value = kind
}

function closeModal() {
  if (busy.value) return
  modal.value = null
}

async function addRoot() {
  if (!sourcePath.value.trim() || busy.value) return
  modalError.value = ""
  busy.value = true
  try {
    const added = await $fetch<Root>("/api/v1/roots", {
      method: "POST",
      body: { path: sourcePath.value.trim() },
    })
    openFolder(added.id)
    emit("changed")
    busy.value = false
    closeModal()
  } catch (cause) {
    modalError.value = message(cause)
  } finally {
    busy.value = false
  }
}

async function removeRoot(id: Root["id"]) {
  if (busy.value) return
  modalError.value = ""
  busy.value = true
  try {
    await $fetch(`/api/v1/roots/${encodeURIComponent(id)}`, { method: "DELETE" })
    emit("changed")
  } catch (cause) {
    modalError.value = message(cause)
  } finally {
    busy.value = false
  }
}

function activate(entry: Entry) {
  if (entry.kind === "directory" && root.value) openFolder(root.value.id, entry.path)
  if (entry.kind === "file" && entry.id !== null) emit("open-document", entry.id)
}

function sizeLabel(size: number | null) {
  if (size === null) return "—"
  if (size < 1024) return `${size} B`
  if (size < 1024 ** 2) return `${(size / 1024).toFixed(1)} KB`
  return `${(size / 1024 ** 2).toFixed(1)} MB`
}
</script>

<template>
  <section class="source-browser" aria-label="资料库">
    <aside v-if="tab === 'sources'" class="source-panel">
      <div class="panel-heading">
        <strong>资料库</strong>
        <div class="inline">
          <UButton type="button" class="icon-button" title="管理资料来源" aria-label="管理资料来源" data-testid="manage-roots" @click="showModal('manage')" icon="i-heroicons-bars-3" />
          <UButton type="button" class="icon-button" title="添加新目录" aria-label="添加新目录" data-testid="add-root-open" @click="showModal('add')" icon="i-heroicons-plus" />
        </div>
      </div>
      <div class="source-tabs" role="group" aria-label="资料库页签">
        <UButton type="button" :variant="tab === 'sources' ? 'soft' : 'ghost'" :aria-pressed="tab === 'sources'" @click="tab = 'sources'">资料</UButton>
        <UButton type="button" variant="ghost" :aria-pressed="false" @click="tab = 'libraries'">库</UButton>
      </div>
      <div class="source-tree">
        <h2>资料夹</h2>
        <p v-if="!roots.length" class="tree-empty">尚未添加目录</p>
        <div v-for="item in roots" :key="item.id" class="tree-group">
          <UButton
            type="button" variant="ghost" class="tree-row" :color="item.id === selectedId && !relativePath ? 'primary' : 'neutral'"
            :title="item.path" @click="openFolder(item.id)"
          >
            <UIcon :name="item.id === selectedId ? 'i-heroicons-chevron-down' : 'i-heroicons-chevron-right'" aria-hidden="true" />
            <span class="folder-icon" aria-hidden="true" />
            <span class="crop">{{ rootName(item.path) }}</span>
          </UButton>
          <template v-if="item.id === selectedId">
            <UButton v-for="(crumb, i) in crumbs" :key="crumb.path" type="button" variant="ghost" class="tree-row"
              :color="i === crumbs.length - 1 ? 'primary' : 'neutral'" :style="{ paddingInlineStart: `${22 + i * 12}px` }"
              @click="openFolder(item.id, crumb.path)"
            ><UIcon name="i-heroicons-chevron-down" aria-hidden="true" /><span class="folder-icon" aria-hidden="true" /><span class="crop">{{ crumb.name }}</span></UButton>
            <UButton v-for="child in childDirectories" :key="child.path" type="button" variant="ghost" class="tree-row"
              :style="{ paddingInlineStart: `${22 + crumbs.length * 12}px` }" @click="openFolder(item.id, child.path)"
            ><UIcon name="i-heroicons-chevron-right" aria-hidden="true" /><span class="folder-icon" aria-hidden="true" /><span class="crop">{{ child.name }}</span></UButton>
          </template>
        </div>
      </div>
      <footer class="source-footer">
        <span>{{ indexStatus?.discovered ?? "—" }} 个文档</span>
        <span>{{ indexStatus ? (indexStatus.paused ? "正文已暂停" : roots.length ? "监控中" : "无监控目录") : "索引状态未知" }}</span>
      </footer>
    </aside>

    <section v-if="tab === 'sources'" class="source-contents" aria-label="目录内容">
      <nav v-if="root" class="path-trail" aria-label="目录路径">
        <UButton type="button" @click="openFolder(root.id)">{{ rootName(root.path) }}</UButton>
        <template v-for="crumb in crumbs" :key="crumb.path">
          <UIcon name="i-heroicons-chevron-right" aria-hidden="true" /><UButton type="button" @click="openFolder(root.id, crumb.path)">{{ crumb.name }}</UButton>
        </template>
      </nav>
      <div class="source-tools">
        <USelect v-model="sort" :items="sortItems" aria-label="排序" :disabled="!root" />
        <UButton type="button" :variant="directoriesFirst ? 'soft' : 'outline'" :aria-pressed="directoriesFirst" :disabled="!root" @click="directoriesFirst = !directoriesFirst">目录在前</UButton>
        <USelect v-model="typeSelection" :items="typeItems" aria-label="筛选类型" :disabled="!root" />
        <USelect v-model="stateSelection" :items="stateItems" aria-label="筛选状态" :disabled="!root" />
        <UButton :disabled="!root" data-testid="source-chat-folder" @click="chatEntry()">与此目录对话</UButton>
        <UInput v-model="query" class="directory-search" type="search" aria-label="在此搜索" placeholder="在此搜索" :disabled="!root" />
      </div>
      <div class="source-table">
        <table>
          <thead><tr><th scope="col">名称</th><th scope="col">修改</th><th scope="col">大小</th></tr></thead>
          <tbody>
            <tr v-for="entry in entries" :key="entry.path">
              <td>
                <UButton type="button" variant="ghost" class="entry-button" :disabled="entry.kind === 'file' && entry.id === null"
                  :title="entry.name" data-testid="source-entry" @click="activate(entry)"
                >
                  <span :class="entry.kind === 'directory' ? 'folder-icon' : 'file-glyph'" aria-hidden="true" />
                  <span class="crop">{{ entry.name }}</span>
                  <small v-if="entry.kind === 'file' && entry.status !== 'ready'">{{ statusText[entry.status ?? "pending"] }}</small>
                </UButton>
                <UButton variant="ghost" icon="i-heroicons-chat-bubble-left-right" :disabled="entry.kind === 'file' && entry.id === null" :aria-label="`与${entry.name}对话`" data-testid="source-chat-entry" @click="chatEntry(entry)" />
              </td>
              <td>{{ entry.modified_at === null ? "—" : new Date(entry.modified_at).toLocaleDateString("zh-CN") }}</td>
              <td>{{ sizeLabel(entry.size) }}</td>
            </tr>
          </tbody>
        </table>
        <p v-if="listingError" class="source-empty" role="alert">{{ listingError }}</p>
        <p v-else-if="loading" class="source-empty" role="status">正在读取目录…</p>
        <div v-else-if="!root" class="source-empty">
          <p>添加目录后可以浏览本机资料。</p>
          <UButton type="button" @click="showModal('add')">添加目录</UButton>
        </div>
        <p v-else-if="!entries.length" class="source-empty">{{ allEntries.length ? "没有匹配的资料" : "此目录没有可浏览的资料" }}</p>
      </div>
      <footer class="source-footer" aria-live="polite">
        <span>{{ directoryCount }} 个目录 · {{ entries.length - directoryCount }} 个文档</span>
        <span v-if="listing?.truncated">目录项目较多，仅显示部分结果</span>
      </footer>
    </section>
    <LibraryWorkspace
      v-else :roots="roots" :index-status="indexStatus"
      @show-sources="tab = 'sources'" @manage-roots="showModal('manage')" @add-root="showModal('add')"
      @open-document="emit('open-document', $event)" @search-library="emit('search-library', $event)"
      @changed="emit('changed')" @chat-with="emit('chat-with', $event)"
    />

    <UModal :open="modal !== null" :title="modal === 'manage' ? '管理资料来源' : '添加新目录'" :dismissible="!busy" :close="!busy" @update:open="(open) => { if (!open) closeModal() }" @after:leave="modalTrigger?.focus()">
      <template #body>
      <div v-if="modal === 'manage'" class="dialog-body">
        <p>以下目录中的文件将被本机服务索引。</p>
        <UButton type="button" class="dialog-add" :disabled="busy" @click="showModal('add')">添加新目录</UButton>
        <p v-if="!roots.length">尚未添加目录</p>
        <ul v-else class="source-list">
          <li v-for="item in roots" :key="item.id">
            <div><span>{{ item.path }}</span><small>{{ item.status === "ready" ? "已授权" : "暂不可访问" }}</small></div>
            <UButton type="button" :disabled="busy" @click="openFolder(item.id); closeModal()">打开</UButton>
            <UButton type="button" :aria-label="`移除 ${item.path}`" :disabled="busy" @click="removeRoot(item.id)">移除</UButton>
          </li>
        </ul>
        <p v-if="modalError" role="alert">{{ modalError }}</p>
      </div>
      <form v-if="modal === 'add'" class="dialog-body" @submit.prevent="addRoot">
        <p>输入本机目录的绝对路径。该目录及其子目录中的受支持文件将被索引。</p>
        <label for="source-path">目录路径</label>
        <UInput id="source-path" v-model="sourcePath" name="path" placeholder="/Users/…/Documents" data-testid="root-path" :disabled="busy" required autofocus />
        <p v-if="modalError" role="alert">{{ modalError }}</p>
        <div class="dialog-actions">
          <UButton type="button" :disabled="busy" @click="closeModal">取消</UButton>
          <UButton type="submit" data-testid="add-root" :disabled="busy || !sourcePath.trim()">{{ busy ? "添加中…" : "添加目录" }}</UButton>
        </div>
      </form>
      </template>
    </UModal>
  </section>
</template>

<style scoped>
.source-browser { display: grid; grid-template-columns: minmax(180px, 240px) minmax(0, 1fr); min-height: min(690px, max(430px, calc(100dvh - 80px))); color: var(--ui-text); background: var(--ui-bg); }
.source-panel, .source-contents { display: flex; flex-direction: column; min-width: 0; }
.source-panel { border-right: 1px solid var(--ui-border); }
.panel-heading, .inline, .source-footer, .source-tools, .path-trail, .source-list li { display: flex; align-items: center; gap: 8px; }
.panel-heading { min-height: 42px; justify-content: space-between; padding: 4px 10px; }
.source-tabs { display: grid; grid-template-columns: 1fr 1fr; gap: 3px; margin: 0 8px 7px; }
.source-tree { flex: 1; min-height: 140px; overflow: auto; padding: 6px 8px; }
.source-tree h2, .tree-empty { margin: 6px; color: var(--ui-text-muted); font-size: .82rem; font-weight: 500; }
.tree-row { width: 100%; justify-content: flex-start; white-space: nowrap; }
.folder-icon, .file-glyph { display: inline-block; flex: none; width: 14px; height: 11px; border-radius: var(--ui-radius); background: var(--ui-primary); }
.file-glyph { width: 10px; height: 13px; background: var(--ui-text-muted); }
.crop { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.path-trail, .source-tools { flex-wrap: wrap; padding: 8px 12px; }
.path-trail { min-height: 42px; font-weight: 600; }
.source-tools { min-height: 40px; padding-top: 0; font-size: .86rem; }
.directory-search { min-width: 140px; width: 170px; margin-inline-start: auto; }
.source-table { flex: 1; overflow: auto; }
.source-table table { table-layout: fixed; width: 100%; border-collapse: collapse; }
.source-table tbody tr:hover { background: var(--ui-bg-muted); }
.source-table th, .source-table td { overflow: hidden; text-overflow: ellipsis; text-align: left; white-space: nowrap; padding: 5px 12px; }
.source-table th { border-bottom: 1px solid var(--ui-border); color: var(--ui-text-muted); font-size: .82rem; font-weight: 500; }
.source-table th:first-child { width: 57%; }
.source-table th:last-child, .source-table td:last-child { text-align: right; }
.source-table td:not(:first-child), .entry-button small, .source-list small { color: var(--ui-text-muted); font-size: .85rem; }
.entry-button { max-width: 100%; }
.source-footer { justify-content: space-between; min-height: 34px; padding: 5px 10px; border-top: 1px solid var(--ui-border); color: var(--ui-text-muted); font-size: .78rem; }
.source-empty { margin: 0; padding: 28px 14px; color: var(--ui-text-muted); text-align: center; }
.dialog-body { font-size: .9rem; }
.dialog-body label { display: block; margin-block: 8px; }
.dialog-actions { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 0 0; }
.source-list { padding: 0; margin: 12px 0 0; list-style: none; }
.source-list li { justify-content: space-between; border-top: 1px solid var(--ui-border); padding: 8px 0; }
.source-list li div { flex: 1; overflow-wrap: anywhere; }
.source-list small { display: block; }
@media (max-width: 680px) { .source-browser { grid-template-columns: minmax(0, 1fr); } .source-panel { border-right: 0; border-bottom: 1px solid var(--ui-border); } }
</style>
