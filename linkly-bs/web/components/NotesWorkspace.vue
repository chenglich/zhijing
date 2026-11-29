<script setup lang="ts">
interface Note {
  id: string
  body: string
  tags: string[]
  created_at: string | number
  updated_at: string | number
  source: string
  version: string
  path: string
}

interface EditDraft {
  id: string
  body: string
  version: string
}

type Sort = "latest" | "oldest" | "modified"
const endpoint = "/api/v1/notes"
const emit = defineEmits<{ changed: [] }>()
const notes = ref<Note[]>([])
const tagCounts = ref<Record<string, number>>({})
const latestNote = ref<Note | null>(null)
const query = ref("")
const tag = ref("")
const sort = ref<Sort>("latest")
const newBody = ref("")
const expanded = ref(false)
const draft = ref<EditDraft | null>(null)
const editor = ref<{ textareaRef: HTMLTextAreaElement | null }[]>([])
const composer = ref<{ textareaRef: HTMLTextAreaElement | null } | null>(null)
const searchBox = ref<{ inputRef: HTMLInputElement | null } | null>(null)
const activeEditor = ref<"new" | "edit" | null>(null)
const tagToken = ref<{ owner: "new" | "edit"; start: number; end: number; prefix: string } | null>(null)
const selectedTag = ref(-1)
const error = ref("")
const conflict = ref("")
const loading = ref(true)
const saving = ref(false)
let request = 0
let debounce: ReturnType<typeof setTimeout> | undefined

const ordered = computed(() => [...notes.value].sort((a, b) => {
  const date = sort.value === "modified" ? "updated_at" : "created_at"
  const delta = new Date(a[date]).getTime() - new Date(b[date]).getTime()
  return (sort.value === "oldest" ? -delta : delta) || a.id.localeCompare(b.id)
}))
const tags = computed(() => Object.keys(tagCounts.value).sort((a, b) =>
  (tagCounts.value[b] ?? 0) - (tagCounts.value[a] ?? 0) || a.localeCompare(b, "zh-CN")))
const suggestions = computed(() => {
  if (!tagToken.value) return []
  const prefix = tagToken.value.prefix
  const items = tags.value.filter((name) => name.toLocaleLowerCase().startsWith(prefix.toLocaleLowerCase())).slice(0, 8)
  if (prefix && !/^\d+$/.test(prefix) && !tags.value.includes(prefix)) items.push(prefix)
  return items
})

function restoreDrafts() {
  try {
    newBody.value = localStorage.getItem("linkly.notes.new") ?? ""
    const stored = localStorage.getItem("linkly.notes.edit")
    if (stored) {
      const restored = JSON.parse(stored) as EditDraft
      if (typeof restored.body === "string" && typeof restored.version === "string" && typeof restored.id === "string") {
        draft.value = restored
      }
    }
  } catch {
    // Storage can be unavailable in private browsing.
  }
}

function persistDraft(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
  } catch {
  }
}
watch(newBody, (value) => persistDraft("linkly.notes.new", value))
watch(draft, (value) => persistDraft("linkly.notes.edit", value ? JSON.stringify(value) : null), { deep: true })

async function load() {
  const current = ++request
  loading.value = true
  error.value = ""
  try {
    const result = await $fetch<Note[]>(endpoint, { query: { query: query.value.trim(), tag: tag.value } })
    if (current !== request) return
    notes.value = result
    if (!query.value.trim() && !tag.value) {
      const counts = new Map<string, number>()
      for (const note of result) {
        for (const name of note.tags) counts.set(name, (counts.get(name) ?? 0) + 1)
      }
      tagCounts.value = Object.fromEntries(counts)
    }
  } catch (cause) {
    if (current === request) error.value = describe(cause, "无法读取笔记。")
  } finally {
    if (current === request) loading.value = false
  }
}
watch([query, tag], () => {
  clearTimeout(debounce)
  debounce = setTimeout(load, 300)
})

function describe(cause: unknown, fallback: string) {
  return (cause as { data?: { message?: string } })?.data?.message ?? fallback
}

function beginEdit(note: Note) {
  if (draft.value || saving.value) return
  conflict.value = ""
  latestNote.value = null
  draft.value = { id: note.id, body: note.body, version: note.version }
  void nextTick(() => editor.value[0]?.textareaRef?.focus())
}

function discardEdit() {
  draft.value = null
  conflict.value = ""
  latestNote.value = null
  tagToken.value = null
  void load()
}

async function store(kind: "new" | "edit") {
  const editing = kind === "edit" ? draft.value : null
  if (kind === "edit" && (!editing || conflict.value)) return
  const value = editing?.body ?? newBody.value
  if (!value.trim() || saving.value) return
  saving.value = true
  error.value = ""
  conflict.value = ""
  latestNote.value = null
  try {
    if (editing) {
      await $fetch(endpoint + "/" + encodeURIComponent(editing.id), {
        method: "PUT", body: { body: value, version: editing.version },
      })
      draft.value = null
    } else {
      await $fetch(endpoint, { method: "POST", body: { body: value } })
      newBody.value = ""
      if (query.value || tag.value) {
        query.value = ""
        tag.value = ""
      }
    }
    tagToken.value = null
    emit("changed")
    await load()
  } catch (cause) {
    const response = cause as { status?: number; statusCode?: number; response?: { status?: number } }
    if (editing && (response.statusCode ?? response.status ?? response.response?.status) === 409) {
      conflict.value = "该笔记已被其他窗口或外部编辑器修改。你的编辑草稿已保留。"
      try {
        latestNote.value = await $fetch<Note>(endpoint + "/" + encodeURIComponent(editing.id))
      } catch {
      }
    } else {
      error.value = describe(cause, "无法保存笔记。")
    }
  } finally {
    saving.value = false
  }
}

function useLatestVersion() {
  if (draft.value && latestNote.value?.id === draft.value.id) {
    draft.value.version = latestNote.value.version
    conflict.value = ""
    latestNote.value = null
  }
}

function editorElement(owner: "new" | "edit") {
  return owner === "new" ? composer.value?.textareaRef : editor.value[0]?.textareaRef
}

function replaceSelection(owner: "new" | "edit", start: number, end: number, replacement: string, cursor = start + replacement.length) {
  const input = editorElement(owner)
  if (!input) return
  const value = input.value.slice(0, start) + replacement + input.value.slice(end)
  if (owner === "new") newBody.value = value
  else if (draft.value) draft.value.body = value
  void nextTick(() => {
    input.focus()
    input.setSelectionRange(cursor, cursor)
    updateSuggestions(owner, input)
  })
}

function markup(owner: "new" | "edit", kind: "bold" | "strike" | "bullet" | "number" | "tag") {
  const input = editorElement(owner)
  if (!input) return
  const { selectionStart: start, selectionEnd: end } = input
  const selected = input.value.slice(start, end)
  if (kind === "tag") {
    const prefix = start > 0 && !/\s/.test(input.value.charAt(start - 1)) ? " #" : "#"
    replaceSelection(owner, start, end, prefix)
    return
  }
  if (kind === "bold" || kind === "strike") {
    const mark = kind === "bold" ? "**" : "~~"
    replaceSelection(owner, start, end, mark + selected + mark, selected ? undefined : start + mark.length)
    return
  }
  const first = input.value.lastIndexOf("\n", start - 1) + 1
  const next = input.value.indexOf("\n", end)
  const last = next < 0 ? input.value.length : next
  const replacement = input.value.slice(first, last).split("\n").map((line, index) =>
    (kind === "bullet" ? "- " : (index + 1) + ". ") + line.replace(/^\s*(?:[-*+] |\d+\. )/, "")).join("\n")
  replaceSelection(owner, first, last, replacement)
}

function updateSuggestions(owner: "new" | "edit", input: HTMLTextAreaElement) {
  activeEditor.value = owner
  const end = input.selectionStart
  const match = input.value.slice(0, end).match(/(?:^|\s)#([\p{L}\p{N}_/-]{0,64})$/u)
  tagToken.value = match?.[1] !== undefined ? { owner, start: end - match[1].length - 1, end, prefix: match[1] } : null
  selectedTag.value = -1
}

function onEditorInput(owner: "new" | "edit", event: Event) {
  if (event.target instanceof HTMLTextAreaElement) updateSuggestions(owner, event.target)
}

function chooseTag(name: string) {
  const token = tagToken.value
  if (!token) return
  replaceSelection(token.owner, token.start, token.end, "#" + name + " ")
  tagToken.value = null
}

function keydown(event: KeyboardEvent, owner: "new" | "edit") {
  if (event.isComposing) return
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
    event.preventDefault()
    void store(owner)
    return
  }
  if (event.key === "Escape" && tagToken.value) {
    event.stopPropagation()
    tagToken.value = null
    return
  }
  if (tagToken.value?.owner === owner && suggestions.value.length) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault()
      const count = suggestions.value.length
      selectedTag.value = selectedTag.value < 0
        ? (event.key === "ArrowDown" ? 0 : count - 1)
        : (selectedTag.value + (event.key === "ArrowDown" ? 1 : count - 1)) % count
      return
    }
    if (event.key === "Enter" && selectedTag.value >= 0) {
      event.preventDefault()
      const choice = suggestions.value[selectedTag.value]
      if (choice !== undefined) chooseTag(choice)
      return
    }
  }
  if (event.key === "Enter" && !event.shiftKey) {
    const input = editorElement(owner)
    if (!input || input.selectionStart !== input.selectionEnd) return
    const end = input.selectionStart
    const current = input.value.slice(input.value.lastIndexOf("\n", end - 1) + 1, end)
    const item = current.match(/^(\s*)([-*+]|\d+\.)\s+\S/)
    if (!item || item[1] === undefined || item[2] === undefined) return
    event.preventDefault()
    const prefix = item[2].endsWith(".") ? (Number.parseInt(item[2]) + 1) + "." : item[2]
    replaceSelection(owner, end, end, "\n" + item[1] + prefix + " ")
  }
}

function searchShortcut(event: KeyboardEvent) {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
    event.preventDefault()
    searchBox.value?.inputRef?.focus()
  }
}

const toolbar = [
  { key: "bold", label: "加粗" },
  { key: "strike", label: "删除线" },
  { key: "bullet", label: "无序列表" },
  { key: "number", label: "有序列表" },
  { key: "tag", label: "插入标签" },
] as const

function displayTime(value: Note["created_at"]) {
  const date = new Date(value)
  return Number.isFinite(date.getTime()) ? date.toLocaleString("zh-CN") : ""
}

onMounted(() => {
  restoreDrafts()
  void load()
  window.addEventListener("keydown", searchShortcut)
})
onBeforeUnmount(() => {
  ++request
  clearTimeout(debounce)
  window.removeEventListener("keydown", searchShortcut)
})
</script>

<template>
  <section class="notes-workspace">
    <div class="notes-toolbar">
      <label>搜索笔记 <UInput ref="searchBox" v-model="query" type="search" placeholder="搜索笔记正文" /></label>
      <label>标签 <USelect :model-value="tag || '__all__'" :items="[{ label: '全部标签', value: '__all__' }, ...tags.map(name => ({ label: '#' + name, value: name }))]" aria-label="筛选笔记标签" @update:model-value="tag = $event === '__all__' ? '' : $event" /></label>
      <label>排序 <USelect v-model="sort" :items="[{ label: '最新创建', value: 'latest' }, { label: '最早创建', value: 'oldest' }, { label: '最新编辑', value: 'modified' }]" aria-label="笔记排序" /></label>
    </div>
    <p v-if="error" class="notice" role="alert">{{ error }} <UButton @click="load">刷新</UButton></p>
    <p v-if="loading && !notes.length" role="status">正在读取笔记…</p>
    <p v-else-if="!notes.length" class="empty">暂无符合条件的笔记。</p>

    <div class="notes-list" aria-label="笔记时间线">
      <article v-for="note in ordered" :key="note.id" class="note-card" data-testid="note-card">
        <header>
          <time>{{ displayTime(note.created_at) }}</time>
          <UButton v-if="draft?.id !== note.id" type="button" data-testid="note-edit" :disabled="!!draft || saving" @click="beginEdit(note)">编辑</UButton>
        </header>
        <template v-if="draft?.id === note.id">
          <UTextarea
            ref="editor"
            v-model="draft.body" data-testid="note-body" aria-label="笔记正文" :rows="5" :disabled="saving"
            @input="onEditorInput('edit', $event)"
            @click="onEditorInput('edit', $event)"
            @keydown="keydown($event, 'edit')"
          />
          <div v-if="activeEditor === 'edit' && suggestions.length" class="suggestions" aria-label="标签候选">
            <UButton v-for="(name, index) in suggestions" :key="name" type="button" :variant="index === selectedTag ? 'soft' : 'ghost'" @click="chooseTag(name)">#{{ name }}</UButton>
          </div>
          <div class="edit-actions">
            <UButton v-for="tool in toolbar" :key="tool.key" type="button" :disabled="saving" @click="markup('edit', tool.key)">{{ tool.label }}</UButton>
            <span></span>
            <UButton type="button" :disabled="saving" @click="discardEdit">取消</UButton>
            <UButton type="button" data-testid="note-save" :disabled="saving || !draft.body.trim() || !!conflict" @click="store('edit')">保存</UButton>
          </div>
          <div v-if="conflict" class="notice" role="alert">
            <p>{{ conflict }}</p>
            <details v-if="latestNote">
              <summary>查看最新正文</summary>
              <pre>{{ latestNote.body }}</pre>
              <UButton type="button" @click="useLatestVersion">保留草稿，基于最新版本继续编辑</UButton>
            </details>
          </div>
        </template>
        <template v-else>
          <p class="note-content">{{ note.body }}</p>
          <div v-if="note.tags.length" class="note-tags">
            <UButton v-for="name in note.tags" :key="name" type="button" @click="tag = name">#{{ name }}</UButton>
          </div>
        </template>
      </article>
    </div>
    <p v-if="draft && !ordered.some((note) => note.id === draft?.id) && !loading" class="notice">
      有一篇待编辑笔记不在当前筛选结果中。
      <UButton type="button" @click="query = ''; tag = ''">清除筛选</UButton>
      <UButton type="button" @click="discardEdit">放弃编辑草稿</UButton>
    </p>
    <section class="compose" aria-label="新建笔记">
      <div class="compose-heading"><strong>记一条笔记</strong><UButton type="button" :aria-expanded="expanded" @click="expanded = !expanded">{{ expanded ? "收起" : "展开" }}</UButton></div>
      <UTextarea
        ref="composer" v-model="newBody" data-testid="notes-new-body" aria-label="新笔记正文"
        placeholder="记点什么…输入 # 选择标签" :rows="expanded ? 12 : 3" :disabled="saving"
        @input="onEditorInput('new', $event)"
        @click="onEditorInput('new', $event)"
        @keydown="keydown($event, 'new')"
      />
      <div v-if="activeEditor === 'new' && suggestions.length" class="suggestions" aria-label="标签候选">
        <UButton v-for="(name, index) in suggestions" :key="name" type="button" :variant="index === selectedTag ? 'soft' : 'ghost'" @click="chooseTag(name)">#{{ name }}</UButton>
      </div>
      <div class="edit-actions">
        <UButton v-for="tool in toolbar" :key="tool.key" type="button" :disabled="saving" @click="markup('new', tool.key)">{{ tool.label }}</UButton>
        <span></span>
        <UButton type="button" data-testid="notes-create" :disabled="saving || !newBody.trim()" @click="store('new')">发布笔记</UButton>
      </div>
    </section>
  </section>
</template>

<style scoped>
.notes-workspace, .notes-list { display: grid; gap: 14px; }
.notes-toolbar, .edit-actions, .compose-heading, header, .note-tags, .suggestions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.notes-toolbar { padding-bottom: 8px; border-bottom: 1px solid var(--ui-border); }
.notes-toolbar label { display: flex; align-items: center; gap: 6px; }
.notes-toolbar label:first-child { flex: 1 1 180px; }
.note-card, .compose { padding: 14px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); background: var(--ui-bg); }
header, .compose-heading { justify-content: space-between; }
header time { color: var(--ui-text-muted); font-size: 12px; }
.note-content, pre { white-space: pre-wrap; overflow-wrap: anywhere; }
.note-content { margin: 10px 0; line-height: 1.6; }
.compose { position: sticky; bottom: 10px; box-shadow: 0 5px 18px var(--ui-border); }
.compose, .note-card:has(textarea) { display: grid; gap: 9px; }
.edit-actions span { flex: 1; }
.notice { padding: 9px; background: var(--ui-bg-elevated); border-radius: var(--ui-radius); color: var(--ui-text); }
.empty { text-align: center; padding: 30px 12px; color: var(--ui-text-muted); }
</style>
