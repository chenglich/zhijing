<script setup lang="ts">
import { zh_cn } from "@nuxt/ui/locale"
import type { Mention } from "~/types/chat"
interface Root {
  id: number | string;
  path: string;
  status: string;
}
interface IndexStatus {
  discovered: number;
  pending: number;
  processed: number;
  failed: number;
  paused: boolean;
}
interface Hit {
  id: number | string;
  title: string;
  path: string;
  kind: "filename" | "body" | "semantic";
  snippet: string;
}
interface Document {
  title: string;
  path: string;
  body: string;
  revision: number | string;
  processing: { status: string; error_code: string | null; page_count: number | null; ocr_count: number; cached_pages: number; truncated: boolean } | null;
}

const processingStatuses: Record<string, string> = { queued: "等待处理", paused: "已暂停", processing: "处理中", complete: "已完成", partial: "部分完成", failed: "处理失败" };
const processingErrors: Record<string, string> = { BATTERY_PAUSED: "资源策略暂缓增强处理", OCR_DISABLED: "OCR 未开启，部分页面待处理", OCR_PAGE_LIMIT: "部分页面超出 OCR 处理限制", ASR_DISABLED: "转写未开启", OUTPUT_LIMIT: "正文超过处理上限" };

const quickActions = [
  { id: "chat", title: "问答" },
  { id: "search", title: "找资料" },
] as const;
const mainNavigation = [
  { id: "home", title: "首页" },
  { id: "notes", title: "笔记" },
  { id: "clips", title: "剪藏" },
  { id: "creations", title: "作品" },
  { id: "sources", title: "资料库" },
] as const;
const utilityHover = ref("")
const utilityStatus = ref<{ agent: string; cli: string; mcp: string; skills: string; watch: number; protection: string; count: number }>({ agent: "正在读取", cli: "正在读取", mcp: "正在读取", skills: "正在读取", watch: 0, protection: "正在读取", count: 0 })
async function hoverUtility(id: string) {
  utilityHover.value = id
  if (id === "agent") {
    try {
      const value = await $fetch<{ cli: { ready: boolean }; mcp: { ready: boolean }; skills: { installed: boolean } }>("/api/v1/agent/integration")
      utilityStatus.value.cli = value.cli.ready ? "已就绪" : "未就绪"
      utilityStatus.value.mcp = value.mcp.ready ? "已就绪" : "未就绪"
      utilityStatus.value.skills = value.skills.installed ? "已就绪" : "未安装"
    } catch { utilityStatus.value.cli = "无法读取"; utilityStatus.value.mcp = "无法读取"; utilityStatus.value.skills = "无法读取" }
  } else if (id === "privacy") {
    try {
      const [settings, summary, watch] = await Promise.all([
        $fetch<{ enabled: boolean }>("/api/v1/privacy/settings"),
        $fetch<{ protected_calls: number }>("/api/v1/privacy/summary?days=7"),
        $fetch<{ apps: { enabled: boolean; available: boolean }[]; paused: boolean }>("/api/v1/privacy/watch/settings"),
      ])
      utilityStatus.value.protection = settings.enabled ? "保护中" : "已关闭"
      utilityStatus.value.count = summary.protected_calls
      utilityStatus.value.watch = watch.paused ? 0 : watch.apps.filter(item => item.enabled && item.available).length
    } catch { utilityStatus.value.protection = "无法读取" }
  }
}
const utilityActions = [
  { id: "account", title: "人员菜单" },
  { id: "index", title: "索引管理" },
  { id: "agent", title: "Agent 使用" },
  { id: "privacy", title: "隐私数据防护" },
  { id: "quota", title: "模型配额" },
] as const;
const pages = [...quickActions, ...mainNavigation, ...utilityActions];
type Page = (typeof pages)[number]["id"];

const page = ref<Page>("home");
const chatSessionId = ref<string | null>(null);
const chatInitialMentions = ref<Mention[]>([]);
const chatSeedKey = ref(0);
const chatHistoryKey = ref(0);
function newChat(mentions: Mention[] = []) {
  chatSessionId.value = null;
  chatInitialMentions.value = mentions;
  chatSeedKey.value++;
  page.value = "chat";
}
function selectChat(id: string) {
  chatSessionId.value = id;
  chatInitialMentions.value = [];
  chatSeedKey.value++;
  page.value = "chat";
}
function chatCreated(id: string) {
  chatSessionId.value = id;
  chatHistoryKey.value++;
}
function chatWithDocument(id: number | string) {
  const documentId = typeof id === "number" ? id : Number(id);
  if (Number.isSafeInteger(documentId) && documentId > 0) newChat([{kind: "document", id: documentId}]);
}
interface CitationPreview {
  status: "current" | "changed" | "unavailable";
  title: string; document_id: number; revision: number;
  start_line: number; end_line: number; body: string; message: string | null;
}
const citationPreview = ref<CitationPreview | null>(null);
const citationOpen = ref(false);
const citationBusy = ref(false);
const citationError = ref("");
let citationSequence = 0;
async function openCitation(id: string, kind: "citations" | "reads" = "citations") {
  const seq = ++citationSequence;
  citationPreview.value = null;
  citationError.value = "";
  citationOpen.value = true;
  citationBusy.value = true;
  try {
    const value = await $fetch<CitationPreview>(`/api/v1/chat/${kind}/${encodeURIComponent(id)}`);
    if (seq === citationSequence) citationPreview.value = value;
  } catch (cause) {
    if (seq === citationSequence) citationError.value = messageOf(cause);
  } finally {
    if (seq === citationSequence) citationBusy.value = false;
  }
}
const sourceInitialTab = ref<"sources" | "libraries">("sources");
const searchInput = ref<{ inputRef: HTMLInputElement | null } | null>(null);

function navigateHome(destination: Page) {
  if (destination === "chat") { newChat(); return; }
  if (destination === "sources") sourceInitialTab.value = "sources";
  page.value = destination;
  if (destination === "search") void nextTick(() => searchInput.value?.inputRef?.focus());
}

function openLibraries() {
  sourceInitialTab.value = "libraries";
  page.value = "sources";
}
const pageBeforeIndex = ref<Page>("home");
const pageBeforeUtility = ref<Page>("home");
const indexInitialTab = ref<"status" | "rules">("status");
watch(page, (next, previous) => {
  if ((next === "agent" || next === "privacy") && previous !== "agent" && previous !== "privacy") pageBeforeUtility.value = previous;
  if (next === "index") {
    pageBeforeIndex.value = previous;
    if (previous !== "privacy") indexInitialTab.value = "status";
  }
});
const pageTitle = computed(() => pages.find((entry) => entry.id === page.value)?.title);
const sidebarOpen = ref(true);
watch(sidebarOpen, value => localStorage.setItem("linkly-sidebar-open", value ? "1" : "0"));
const roots = ref<Root[]>([]);
const status = ref<IndexStatus | null>(null);
const query = ref("");
const searchedQuery = ref("");
const searchRoot = ref<number | string | null>(null);
const searchType = ref("");
interface LibraryChoice { id: number; name: string; slug: string }
const libraries = ref<LibraryChoice[]>([]);
const searchLibrary = ref<number | null>(null);
const searchLibraryRemoved = computed(() =>
  searchLibrary.value !== null && !libraries.value.some(({ id }) => id === searchLibrary.value));

function openLibrarySearch(library: LibraryChoice) {
  if (!libraries.value.some(({ id }) => id === library.id)) libraries.value.push(library);
  searchRoot.value = null;
  searchLibrary.value = library.id;
  page.value = "search";
}

const searchTypes = [
  ["pdf", "PDF"],
  ["text", "Markdown 与纯文本"],
  ["word", "Word 文档"],
  ["spreadsheet", "表格"],
  ["slides", "演示文稿"],
  ["html", "网页"],
  ["epub", "电子书"],
  ["image", "图片"],
  ["audio", "音频"],
  ["video", "视频"],
];
const rootItems = computed(() => [{ label: "全部资料夹", value: "__all__" }, ...(searchRootRemoved.value && searchRoot.value !== null ? [{ label: "资料夹已移除", value: searchRoot.value, disabled: true }] : []), ...roots.value.map(root => ({ label: root.path, value: root.id }))]);
const libraryItems = computed(() => [{ label: "全部知识库", value: "__all__" }, ...(searchLibraryRemoved.value && searchLibrary.value !== null ? [{ label: "知识库已移除", value: searchLibrary.value, disabled: true }] : []), ...libraries.value.map(library => ({ label: `${library.name} · @${library.slug}`, value: library.id }))]);
const typeItems = computed(() => [{ label: "全部类型", value: "__all__" }, ...searchTypes.map(([value, label]) => ({ label: label ?? "", value: value ?? "" }))]);
const searchRootRemoved = computed(() => searchRoot.value !== null &&
  !roots.value.some((root) => root.id === searchRoot.value));
watch([searchRoot, searchType, searchLibrary], () => {
  hits.value = [];
  void search();
});
interface SearchMetadata { search_mode: string; semantic_status: string; semantic_coverage: { indexed: number; eligible: number } }
const searchMetadata = ref<SearchMetadata | null>(null);
const searchModes: Record<string, string> = { hybrid: "关键词与语义检索", keyword_fallback: "关键词检索（语义暂不可用）", keyword_only: "关键词检索" };
const semanticStatuses: Record<string, string> = { ready: "可用", partial: "部分完成", empty: "暂无可索引正文", disabled: "已关闭", unchecked: "尚未检查", engine_unavailable: "模型服务不可用", model_missing: "未找到模型", model_changed: "模型已变化", model_load_failed: "模型加载失败", invalid_output: "模型输出无效", configuration_changed: "模型配置已变化", annotations_only: "仅搜索批注", empty_query: "查询为空" };
const hits = ref<Hit[]>([]);
const document = ref<Document | null>(null);
const selectedId = ref<number | string | null>(null);
let readerTrigger: HTMLElement | null = null;
function restoreReaderFocus(event: Event) {
  event.preventDefault();
  readerTrigger?.focus();
  readerTrigger = null;
}
const readError = ref("");
const error = ref("");
const searchBusy = ref(false);
const actionBusy = ref(false);
const readBusy = ref(false);
let statusSequence = 0;
let searchSequence = 0;
let readSequence = 0;
let timer: ReturnType<typeof setInterval> | undefined;

function messageOf(cause: unknown): string {
  if (typeof cause === "object" && cause !== null && "data" in cause) {
    const data = cause.data;
    if (
      typeof data === "object" &&
      data !== null &&
      "message" in data &&
      typeof data.message === "string"
    )
      return data.message;
  }
  return "无法连接本机服务，请检查服务是否正在运行。";
}

async function refreshStatus() {
  const sequence = ++statusSequence;
  try {
    const [nextRoots, nextStatus, nextLibraries] = await Promise.all([
      $fetch<Root[]>("/api/v1/roots"),
      $fetch<IndexStatus>("/api/v1/index/status"),
      page.value === "home" || page.value === "search"
        ? $fetch<LibraryChoice[]>("/api/v1/libraries").catch(() => null)
        : Promise.resolve(null),
    ]);
    if (sequence !== statusSequence) return;
    roots.value = nextRoots;
    status.value = nextStatus;
    if (nextLibraries) libraries.value = nextLibraries;
  } catch (cause) {
    if (sequence === statusSequence) error.value = messageOf(cause);
  }
}

async function toggleIndex() {
  if (!status.value || actionBusy.value) return;
  actionBusy.value = true;
  error.value = "";
  try {
    await $fetch("/api/v1/index/actions", {
      method: "POST",
      body: { action: status.value.paused ? "resume" : "pause" },
    });
    await refreshStatus();
  } catch (cause) {
    error.value = messageOf(cause);
  } finally {
    actionBusy.value = false;
  }
}

async function search(value = query.value, origin: "user" | "refresh" = "user") {
  const term = value.trim();
  if (!term) {
    searchSequence++;
    searchedQuery.value = "";
    searchMetadata.value = null;
    hits.value = [];
    searchBusy.value = false;
    return;
  }
  const sequence = ++searchSequence;
  searchBusy.value = true;
  error.value = "";
  try {
    const response = await $fetch<{ hits: Hit[] } & Partial<SearchMetadata>>("/api/v1/search", {
      method: "POST",
      headers: origin === "user" ? { "x-linkly-operation-id": crypto.randomUUID() } : {},
      body: {
        query: term,
        root_id: searchRoot.value,
        library_id: searchLibrary.value,
        format: searchType.value || null,
      },
    });
    if (sequence !== searchSequence) return;
    hits.value = response.hits;
    searchMetadata.value = response.search_mode && response.semantic_status && response.semantic_coverage
      ? { search_mode: response.search_mode, semantic_status: response.semantic_status, semantic_coverage: response.semantic_coverage }
      : null;
    searchedQuery.value = term;
  } catch (cause) {
    if (sequence === searchSequence) error.value = messageOf(cause);
  } finally {
    if (sequence === searchSequence) searchBusy.value = false;
  }
}

async function openDocument(id: Hit["id"]) {
  const sequence = ++readSequence;
  readerTrigger = globalThis.document.activeElement instanceof HTMLElement ? globalThis.document.activeElement : null;
  selectedId.value = id;
  document.value = null;
  readError.value = "";
  readBusy.value = true;
  try {
    const result = await $fetch<Document>(
      `/api/v1/documents/${encodeURIComponent(id)}/read`,
    );
    if (sequence === readSequence) document.value = result;
  } catch (cause) {
    if (sequence === readSequence) readError.value = messageOf(cause);
  } finally {
    if (sequence === readSequence) readBusy.value = false;
  }
}

function closeDocument() {
  readSequence++;
  selectedId.value = null;
  document.value = null;
  readBusy.value = false;
  readError.value = "";
}

function handleKey(event: KeyboardEvent) {
  if (event.key === "Escape" && selectedId.value !== null) closeDocument();
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return;
  const target = event.target;
  const editing = target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
  const key = event.key.toLowerCase();
  if (key === "0") { event.preventDefault(); page.value = "home"; }
  else if (key === "l") { event.preventDefault(); page.value = "search"; void nextTick(() => searchInput.value?.inputRef?.focus()); }
  else if (key === "b" && !editing) { event.preventDefault(); sidebarOpen.value = !sidebarOpen.value; }
  else if (event.shiftKey && key === "n") { event.preventDefault(); page.value = "notes"; }
  else if (key === "n" && !event.shiftKey) { event.preventDefault(); newChat(); }
}

onMounted(() => {
  sidebarOpen.value = localStorage.getItem("linkly-sidebar-open") !== "0";
  refreshStatus();
  window.addEventListener("keydown", handleKey);
  timer = setInterval(async () => {
    await refreshStatus();
    if (
      page.value === "search" &&
      searchedQuery.value &&
      searchedQuery.value === query.value.trim() &&
      !searchBusy.value
    )
      await search(searchedQuery.value, "refresh");
  }, 3000);
});
onUnmounted(() => {
  window.removeEventListener("keydown", handleKey);
  if (timer) clearInterval(timer);
});
</script>

<template>
  <UApp :locale="zh_cn">
  <div class="workspace">
    <aside v-if="sidebarOpen" class="sidebar" data-testid="workspace-sidebar">
      <nav aria-label="主导航">
        <div class="quick-actions" data-testid="shell-primary">
          <UButton
            v-for="entry in quickActions"
            :key="entry.id"
            type="button"
            :class="['nav-item', { active: page === entry.id }]"
            :variant="page === entry.id ? 'soft' : 'ghost'"
            :aria-label="entry.title"
            :aria-current="page === entry.id ? 'page' : undefined"
            @click="entry.id === 'chat' ? newChat() : page = entry.id"
          >
            <WorkspaceIcon :name="entry.id" />{{ entry.title }}
          </UButton>
        </div>
        <div class="main-navigation" data-testid="shell-sections">
          <UButton
            v-for="entry in mainNavigation"
            :key="entry.id"
            type="button"
            :class="['nav-item', { active: page === entry.id }]"
            :variant="page === entry.id ? 'soft' : 'ghost'"
            :aria-label="entry.title"
            :aria-current="page === entry.id ? 'page' : undefined"
            @click="page = entry.id"
          >
            <WorkspaceIcon :name="entry.id" />{{ entry.title }}
          </UButton>
        </div>
      </nav>
      <section class="history" aria-label="对话历史" data-testid="shell-history">
        <h2><WorkspaceIcon name="history" />对话历史</h2>
        <ChatHistory :active-id="chatSessionId" :refresh-key="chatHistoryKey" @select="selectChat" @new-chat="newChat()" />
      </section>
      <div class="utility-actions" aria-label="工作台工具" data-testid="shell-footer">
        <UButton
          variant="ghost"
          v-for="entry in utilityActions"
          :key="entry.id"
          type="button"
          :aria-label="entry.title"
          :title="entry.title"
          :class="{ active: page === entry.id }"
          @mouseenter="hoverUtility(entry.id)" @focus="hoverUtility(entry.id)" @mouseleave="utilityHover = ''" @blur="utilityHover = ''"
          @click="utilityHover = ''; page = entry.id"
        >
          <WorkspaceIcon :name="entry.id" />
          <span v-if="utilityHover === entry.id && entry.id === 'agent'" class="utility-popover" data-testid="agent-hover"><strong>Agent 使用</strong><small>查看 Agent 如何使用你的本地资料</small><span>可访问　本地 <i>局域网　远程</i></span><span>MCP <b>{{ utilityStatus.mcp }}</b></span><span>CLI <b>{{ utilityStatus.cli }}</b></span><span>Skills <b>{{ utilityStatus.skills }}</b></span><span>查看更多 <UIcon name="i-heroicons-arrow-right" aria-hidden="true" /></span></span>
          <span v-if="utilityHover === entry.id && entry.id === 'privacy'" class="utility-popover" data-testid="privacy-hover"><strong>隐私数据防护</strong><small>监控并保护 AI 读取本地隐私数据</small><span>主动提醒 <b>监控 {{ utilityStatus.watch }} 个应用</b></span><span>自动隐藏 <b>{{ utilityStatus.protection }}</b></span><span>近 7 天保护 <b>{{ utilityStatus.count }} 次</b></span><span>查看更多 <UIcon name="i-heroicons-arrow-right" aria-hidden="true" /></span></span>
        </UButton>
      </div>
    </aside>

    <main class="main">
      <header class="topbar">
        <div class="page-title">
          <UButton
            class="sidebar-toggle"
            type="button"
            :aria-label="sidebarOpen ? '收起侧栏' : '展开侧栏'"
            :aria-expanded="sidebarOpen"
            @click="sidebarOpen = !sidebarOpen"
          >
            <WorkspaceIcon name="sidebar" />
          </UButton>
          <UButton v-if="page === 'agent' || page === 'privacy'" variant="ghost" icon="i-heroicons-chevron-left" aria-label="返回" data-testid="workspace-back" @click="page = pageBeforeUtility"/>
          <strong>{{ pageTitle }}</strong>
        </div>
        <div class="status-pill">
          <span :class="['status-dot', { paused: status?.paused }]" />{{
            status
              ? status.paused
                ? "正文索引已暂停"
                : "本机服务运行中"
              : "正在连接"
          }}
        </div>
      </header>
      <div v-if="error" class="alert" role="alert">
        <span>{{ error }}</span
        ><UButton aria-label="关闭提示" @click="error = ''" icon="i-heroicons-x-mark" />
      </div>

      <div :class="['content', { 'chat-content': page === 'chat' }]">
        <HomeDashboard v-if="page === 'home'" @navigate="navigateHome" @open-libraries="openLibraries" />

        <ChatWorkspace v-else-if="page === 'chat'" :session-id="chatSessionId" :initial-mentions="chatInitialMentions" :seed-key="chatSeedKey" @session-created="chatCreated" @changed="chatHistoryKey++" @open-citation="openCitation" @open-read="openCitation($event, 'reads')" />

        <template v-else-if="page === 'search'">
          <div class="page-heading">
            <div>
              <h1>找资料</h1>
              <p>从本机资料中找到需要的内容。</p>
            </div>
            <UButton variant="outline" @click="page = 'sources'">
              管理资料来源 <UIcon name="i-heroicons-arrow-right" aria-hidden="true" />
            </UButton>
          </div>
          <form class="search-box" @submit.prevent="search()">
            <UIcon name="i-heroicons-magnifying-glass" class="search-icon" aria-hidden="true" /><UInput
              v-model="query"
              ref="searchInput"
              data-testid="search-input"
              aria-label="搜索文件名和正文"
              placeholder="搜索文件名或正文内容"
              autocomplete="off"
              class="search-input"
            /><UButton
              data-testid="search-submit"
              type="submit"
              
              :disabled="searchBusy"
            >
              {{ searchBusy ? "搜索中…" : "搜索" }}
            </UButton>
          </form>
          <div class="search-filters">
            <label>
              <span>搜索范围</span>
              <USelect :model-value="searchRoot ?? '__all__'" :items="rootItems" data-testid="search-root-filter" aria-label="搜索范围" @update:model-value="searchRoot = $event === '__all__' ? null : $event" />
            </label>
            <label>
              <span>知识库</span>
              <USelect :model-value="searchLibrary ?? '__all__'" :items="libraryItems" data-testid="search-library-filter" aria-label="知识库" @update:model-value="searchLibrary = typeof $event === 'number' ? $event : null" />
            </label>
            <label>
              <span>文件类型</span>
              <USelect :model-value="searchType || '__all__'" :items="typeItems" data-testid="search-type-filter" aria-label="文件类型" @update:model-value="searchType = $event === '__all__' ? '' : $event" />
            </label>
          </div>
          <div class="hint">
            可按资料夹和文件类型缩小范围 <span>·</span> 文件名可在正文处理前搜索
          </div>
          <section class="results-section">
            <div class="section-head">
              <div>
                <h2>{{ searchedQuery ? "搜索结果" : "你的资料" }}</h2>
                <p v-if="searchedQuery">“{{ searchedQuery }}” 的结果</p>
                <p v-if="searchedQuery && searchMetadata" data-testid="search-metadata">{{ searchModes[searchMetadata.search_mode] ?? searchMetadata.search_mode }} · 语义状态 {{ semanticStatuses[searchMetadata.semantic_status] ?? searchMetadata.semantic_status }} · 覆盖 {{ searchMetadata.semantic_coverage.indexed }} / {{ searchMetadata.semantic_coverage.eligible }}</p>
                <p v-else>添加目录后，即可搜索其中的资料</p>
              </div>
              <span v-if="searchedQuery" class="result-count"
                >{{ hits.length }} 条结果</span
              >
            </div>
            <div v-if="!searchedQuery" class="empty-state">
              <UIcon name="i-heroicons-magnifying-glass" class="empty-icon" aria-hidden="true" />
              <h3>从一次搜索开始</h3>
              <p>输入关键词，搜索文件名和文档正文。</p>
              <UButton
                v-if="!roots.length"
                variant="ghost"
                @click="page = 'sources'"
              >
                添加第一个目录 <UIcon name="i-heroicons-arrow-right" aria-hidden="true" />
              </UButton>
            </div>
            <div
              v-else-if="!hits.length && !searchBusy"
              data-testid="search-empty"
              class="empty-state"
            >
              <UIcon name="i-heroicons-magnifying-glass" class="empty-icon" aria-hidden="true" />
              <h3>没有找到相关资料</h3>
              <p>试试其他关键词，或检查正文索引进度。</p>
            </div>
            <div v-else class="results-list">
              <div v-for="hit in hits" :key="hit.id" class="result-with-actions">
              <UButton
                variant="ghost"
                class="result-row"
                data-testid="search-result"
                @click="openDocument(hit.id)"
              >
                <span class="file-icon">{{
                  hit.title.split(".").at(-1)?.toUpperCase()
                }}</span
                ><span class="result-content"
                  ><span class="result-top"
                    ><strong>{{ hit.title }}</strong
                    ><span :class="['match-tag', hit.kind]">{{
                      hit.kind === "filename" ? "文件名" : hit.kind === "semantic" ? "语义" : "正文"
                    }}</span></span
                  ><span class="file-path">{{ hit.path }}</span
                  ><span v-if="hit.snippet" class="snippet">{{
                    hit.snippet
                  }}</span></span
                ><UIcon name="i-heroicons-arrow-up-right" class="row-arrow" aria-hidden="true" />
              </UButton>
              <UButton variant="ghost" icon="i-heroicons-chat-bubble-left-right" data-testid="search-chat-document" :aria-label="`与${hit.title}对话`" @click="chatWithDocument(hit.id)">与此文件对话</UButton>
              </div>
            </div>
          </section>
        </template>

        <SourceBrowser
          v-else-if="page === 'sources'"
          :roots="roots"
          :initial-tab="sourceInitialTab"
          :index-status="status"
          @changed="refreshStatus"
          @open-document="openDocument"
          @search-library="openLibrarySearch"
          @chat-with="newChat([$event])"
        />

        <IndexManagement
          v-else-if="page === 'index'"
          :status="status"
          :action-busy="actionBusy"
          :initial-tab="indexInitialTab"
          :roots="roots"
          @toggle="toggleIndex"
          @changed="refreshStatus"
          @back="page = pageBeforeIndex"
        />

        <NotesWorkspace v-else-if="page === 'notes'" @changed="refreshStatus" />
        <AgentWorkspace v-else-if="page === 'agent'" :libraries="libraries" @show-privacy="page = 'privacy'" />
        <PrivacyWorkspace v-else-if="page === 'privacy'" :roots="roots" @show-rules="indexInitialTab = 'rules'; page = 'index'" />

        <section v-else class="empty-state pending-page">
          <h1>{{ pageTitle }}</h1>
          <p>此功能待接入。</p>
        </section>

        <section v-if="page === 'home'" class="index-card">
          <div class="index-heading">
            <div>
              <span class="index-symbol">◉</span
              ><span
                ><strong>索引状态</strong
                ><small>{{
                  status?.paused
                    ? "正文处理已暂停，文件名仍可搜索"
                    : "文件名和正文分别处理"
                }}</small></span
              >
            </div>
            <UButton
              variant="ghost"
              :data-testid="status?.paused ? 'resume-index' : 'pause-index'"
              :disabled="!status || actionBusy"
              @click="toggleIndex"
            >
              {{ status?.paused ? "恢复正文处理" : "暂停正文处理" }}
            </UButton>
          </div>
          <div class="metrics">
            <div>
              <strong>{{ status?.discovered ?? "—" }}</strong
              ><span>已发现</span>
            </div>
            <div>
              <strong>{{ status?.processed ?? "—" }}</strong
              ><span>正文已处理</span>
            </div>
            <div>
              <strong>{{ status?.pending ?? "—" }}</strong
              ><span>等待处理</span>
            </div>
            <div>
              <strong>{{ status?.failed ?? "—" }}</strong
              ><span>处理失败</span>
            </div>
          </div>
        </section>
      </div>
    </main>

    <USlideover :open="selectedId !== null" title="文档阅读" :ui="{ content: 'w-full sm:max-w-3xl', body: 'p-0' }" :content="{ onCloseAutoFocus: restoreReaderFocus }" @update:open="$event || closeDocument()">
      <template #close="{ ui }"><UButton :class="ui.close()" icon="i-heroicons-x-mark" color="neutral" variant="ghost" aria-label="关闭阅读" /></template>
      <template #body>
        <div v-if="readBusy" class="reader-message">正在加载文档…</div>
        <div v-else-if="readError" class="reader-message">
          <strong>正文暂不可用</strong>
          <p>{{ readError }}</p>
        </div>
        <article
          v-else-if="document"
          class="reader-body"
          data-testid="reader-body"
        >
          <h2>{{ document.title }}</h2>
          <p class="reader-path">{{ document.path }}</p>
          <div v-if="document.processing" class="processing-info" data-testid="reader-processing" role="status">
            <p>正文处理状态：{{ processingStatuses[document.processing.status] ?? document.processing.status }}<span v-if="document.processing.error_code"> · {{ processingErrors[document.processing.error_code] ?? document.processing.error_code }}</span></p>
            <p v-if="document.processing.page_count !== null">总页数 {{ document.processing.page_count }} · OCR {{ document.processing.ocr_count }} 页 · 缓存 {{ document.processing.cached_pages }} 页</p>
            <p v-if="document.processing.truncated">正文已截断，当前内容不完整。</p>
          </div>
          <DocumentText :title="document.title" :body="document.body" />
        </article>
      </template>
    </USlideover>
    <USlideover v-model:open="citationOpen" title="引用来源" :ui="{ content: 'w-full sm:max-w-3xl' }">
      <template #body>
        <section data-testid="chat-citation-preview">
          <p v-if="citationBusy" role="status">正在核对引用来源…</p>
          <p v-if="citationError" role="alert">{{ citationError }}</p>
          <template v-if="citationPreview">
            <h2>{{ citationPreview.title }}</h2>
            <p data-testid="chat-citation-status">{{ citationPreview.status === 'current' ? '当前版本' : citationPreview.status === 'changed' ? '来源版本已变化' : '来源当前不可用' }}</p>
            <p v-if="citationPreview.message">{{ citationPreview.message }}</p>
            <p>引用范围 {{ citationPreview.start_line }} 至 {{ citationPreview.end_line }} 行</p>
            <ol v-if="citationPreview.body" class="citation-lines" :start="citationPreview.start_line"><li v-for="(line, index) in citationPreview.body.split(/\r?\n/)" :key="index">{{ line || ' ' }}</li></ol>
          </template>
        </section>
      </template>
    </USlideover>
  </div>
  </UApp>
</template>

<style>

* {
  box-sizing: border-box;
}
body {
  margin: 0;
}



.workspace {
  display: flex;
  min-height: 100vh;
}
.sidebar {
  position: sticky;
  top: 0;
  width: 244px;
  height: 100vh;
  flex: none;
  display: flex;
  flex-direction: column;
  padding-top: 50px;
}
.sidebar nav {
  padding: 0 8px 12px;
}
.quick-actions,
.main-navigation {
  display: grid;
  gap: 4px;
}
.quick-actions {
  grid-template-columns: repeat(2, minmax(0, 1fr));
  margin-bottom: 12px;
}
.nav-item {
  min-height: 34px;
  display: flex;
  align-items: center;
  gap: 8px;
  text-align: left;
  font-size: 14px;
  font-weight: 550;
}
.quick-actions .nav-item {
  justify-content: center;
  font-size: 13px;
  white-space: nowrap;
}

.nav-item svg,
.utility-actions svg,
.history svg,
.sidebar-toggle svg,
.guidance-steps svg {
  width: 18px;
  height: 18px;
  flex: none;
}
.history {
  flex: 1;
  min-height: 0;
  padding: 10px 20px;
  color: var(--ui-text-muted);
  border-top: 1px solid var(--ui-border);
}
.history h2 {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  font-weight: 500;
}
.history p {
  margin-top: 12px;
  font-size: 12px;
}
.utility-actions {
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 6px 8px;
  border-top: 1px solid var(--ui-border);
}
.utility-actions button,
.sidebar-toggle {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
}
.utility-actions button:first-child {
  margin-right: auto;
}
.status-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--ui-bg-muted);
  display: inline-block;
}
.main {
  flex: 1;
  min-width: 0;
  margin: 5px 5px 5px 0;
  background: var(--ui-bg-muted);
  border: 1px solid var(--ui-border);
  border-radius: var(--ui-radius);
}
.workspace:has(.sidebar-toggle[aria-expanded="false"]) .main {
  margin-left: 5px;
}
.topbar {
  height: 48px;
  border-bottom: 1px solid var(--ui-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 14px;
}
.page-title {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 14px;
}

.status-pill {
  display: flex;
  gap: 8px;
  align-items: center;
  border: 1px solid var(--ui-border);
  background: var(--ui-bg-muted);
  border-radius: var(--ui-radius);
  padding: 7px 11px;
  color: var(--ui-text-muted);
  font-size: 11px;
}
.status-dot.paused {
  background: var(--ui-bg-muted);
}
.chat-content { max-width: none; }
.result-with-actions { display: flex; align-items: center; gap: 8px; min-width: 0; }
.result-with-actions .result-row { flex: 1; min-width: 0; }
.citation-lines { font-family: var(--font-mono); white-space: pre-wrap; overflow-wrap: anywhere; padding-left: 48px; }
.citation-lines li { padding-left: 10px; }
.history { overflow-y: auto; }
.content.chat-content { max-width: none; padding: 16px; }
@media (max-width: 720px) { .result-with-actions { flex-wrap: wrap; } }
.content {
  max-width: 1080px;
  margin: auto;
  padding: 25px 30px 56px;
}
.home-guidance {
  padding: 18px;
  border: 1px solid var(--ui-border);
  border-radius: var(--ui-radius);
  background: var(--ui-bg-muted);
}
.home-section {
  margin-top: 22px;
}
.home-section-heading {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  margin-bottom: 12px;
}
.home-section-heading h1,
.home-section-heading h2 {
  font-size: 16px;
}
.home-section-heading p,
.home-data-card p {
  margin-top: 6px;
  color: var(--ui-text-muted);
  font-size: 12px;
}
.guidance-steps,
.asset-cards,
.usage-cards {
  display: grid;
  gap: 8px;
}
.guidance-steps {
  grid-template-columns: repeat(5, minmax(0, 1fr));
}

.guidance-steps strong,
.home-data-card h3 {
  font-size: 13px;
}
.guidance-steps span,
.asset-cards span {
  color: var(--ui-text-muted);
  font-size: 12px;
}
.asset-cards {
  grid-template-columns: repeat(4, minmax(0, 1fr));
}
.asset-cards strong {
  font-size: 18px;
}
.home-section > .home-data-card {
  margin-top: 8px;
}
.home-data-card {
  min-height: 70px;
  gap: 0;
}
.usage-cards {
  grid-template-columns: 2fr 1fr 1fr;
}
.pending-page h1 {
  font-size: 18px;
  color: var(--ui-text-muted);
}
.page-heading {
  display: flex;
  justify-content: space-between;
  align-items: end;
  gap: 24px;
  margin-bottom: 30px;
}
.eyebrow {
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.14em;
  color: var(--ui-text-muted);
  margin-bottom: 12px;
}
h1,
h2,
h3,
p {
  margin: 0;
}
h1 {
  font-size: 30px;
  letter-spacing: -0.035em;
  font-weight: 700;
}
h2 {
  font-size: 16px;
  font-weight: 700;
  letter-spacing: -0.01em;
}
.page-heading p {
  font-size: 14px;
  color: var(--ui-text-muted);
  margin-top: 10px;
}
.secondary span {
  margin-left: 12px;
}
.search-box {
  height: 68px;
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 10px 10px 10px 20px;
  background: var(--ui-bg);
  border: 1px solid var(--ui-border);
  box-shadow: 0 8px 24px var(--ui-bg-muted);
  border-radius: var(--ui-radius);
}
.search-input { flex: 1; min-width: 0; }
.search-icon {
  font-size: 29px;
  line-height: 1;
  color: var(--ui-text-muted);
}


.search-filters {
  display: flex;
  flex-wrap: wrap;
  gap: 10px 18px;
  margin-top: 14px;
}
.search-filters label {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  font-size: 13px;
}

.hint {
  font-size: 11px;
  color: var(--ui-text-muted);
  margin: 13px 3px 0;
}
.hint span {
  margin: 0 6px;
}
.results-section,
.sources-section {
  margin-top: 48px;
}
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 16px;
}
.section-head p,
.card p {
  color: var(--ui-text-muted);
  font-size: 12px;
  margin-top: 7px;
}
.result-count {
  font-size: 12px;
  color: var(--ui-text-muted);
}
.empty-state {
  border: 1px dashed var(--ui-bg-muted);
  background: var(--ui-bg-muted);
  border-radius: var(--ui-radius);
  padding: 48px 20px;
  text-align: center;
  color: var(--ui-text-muted);
}
.empty-state.compact {
  padding: 36px;
}
.empty-icon {
  margin: auto auto 14px;
  display: grid;
  place-items: center;
  background: var(--ui-bg-muted);
  width: 46px;
  height: 46px;
  border-radius: var(--ui-radius);
  color: var(--ui-text-muted);
  font-size: 25px;
}
.empty-state h3 {
  font-size: 14px;
  color: var(--ui-text-muted);
  font-weight: 600;
}
.empty-state p {
  font-size: 12px;
  margin-top: 8px;
}
.results-list,
.card {
  background: var(--ui-bg);
  border: 1px solid var(--ui-border);
  border-radius: var(--ui-radius);
  overflow: hidden;
}
.result-row {
  width: 100%;
  display: flex;
  text-align: left;
  align-items: start;
  gap: 14px;
}
.result-row:last-child {
  border-bottom: 0;
}

.file-icon,
.folder-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 38px;
  height: 42px;
  border-radius: var(--ui-radius);
  background: var(--ui-bg-muted);
  color: var(--ui-text-muted);
  font-size: 13px;
  font-weight: 700;
}
.result-content {
  flex: 1;
  min-width: 0;
  display: grid;
  gap: 6px;
}
.result-top {
  display: flex;
  align-items: center;
  gap: 10px;
}
.result-top strong {
  font-size: 13px;
  overflow-wrap: anywhere;
}
.match-tag {
  border-radius: var(--ui-radius);
  background: var(--ui-bg-muted);
  color: var(--ui-text-muted);
  font-size: 10px;
  padding: 3px 6px;
}
.match-tag.body {
  background: var(--ui-bg-muted);
  color: var(--ui-text-muted);
}
.file-path,
.snippet {
  font-size: 11px;
  color: var(--ui-text-muted);
  overflow-wrap: anywhere;
}
.snippet {
  font-size: 12px;
  color: var(--ui-text-muted);
  line-height: 1.6;
}
.row-arrow {
  color: var(--ui-text-muted);
  font-size: 16px;
}
.index-card {
  margin-top: 40px;
  border: 1px solid var(--ui-border);
  background: var(--ui-bg-muted);
  border-radius: var(--ui-radius);
  padding: 20px 22px;
}
.index-heading,
.index-heading > div {
  display: flex;
  align-items: center;
  gap: 10px;
}
.index-heading {
  justify-content: space-between;
}
.index-heading strong,
.index-heading small {
  display: block;
}
.index-heading strong {
  font-size: 13px;
}
.index-heading small {
  font-size: 11px;
  font-weight: 400;
  color: var(--ui-text-muted);
  margin-top: 5px;
}
.index-symbol {
  color: var(--ui-text-muted);
  font-size: 20px;
}
.metrics {
  display: flex;
  margin-top: 20px;
}
.metrics > div {
  width: 25%;
  border-right: 1px solid var(--ui-border);
  padding-left: 20px;
}
.metrics > div:first-child {
  padding-left: 0;
}
.metrics > div:last-child {
  border: 0;
}
.metrics strong,
.metrics span {
  display: block;
}
.metrics strong {
  font-size: 20px;
  color: var(--ui-text-muted);
}
.metrics span {
  font-size: 11px;
  color: var(--ui-text-muted);
  margin-top: 5px;
}
.add-card {
  padding: 22px;
}
.path-form {
  margin-top: 20px;
  display: flex;
  gap: 10px;
}

.root-row {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 15px 18px;
  border-bottom: 1px solid var(--ui-border);
}
.root-row:last-child {
  border: 0;
}
.folder-icon {
  width: 36px;
  height: 36px;
  font-size: 18px;
}
.root-path {
  font-size: 13px;
  flex: 1;
  overflow-wrap: anywhere;
}
.root-status {
  color: var(--ui-text-muted);
  font-size: 11px;
}
.alert {
  margin: 14px 44px 0;
  background: var(--ui-bg-muted);
  border: 1px solid var(--ui-border);
  border-radius: var(--ui-radius);
  padding: 12px 14px;
  color: var(--ui-text-muted);
  font-size: 13px;
  display: flex;
  justify-content: space-between;
  gap: 12px;
}
.reader-body {
  padding: 42px;
  overflow: auto;
}
.reader-body h2 {
  font-size: 24px;
  overflow-wrap: anywhere;
}
.processing-info { margin: 12px 0; padding: 10px 12px; background: var(--ui-bg-muted); border-radius: var(--ui-radius); color: var(--ui-text-muted); font-size: 13px; }
.processing-info p { margin: 4px 0; }
.reader-path {
  font-size: 12px;
  color: var(--ui-text-muted);
  overflow-wrap: anywhere;
  margin-top: 12px;
}
.reader-body pre {
  margin-top: 36px;
  font: 14px/1.8 var(--font-mono);
  color: var(--ui-text-muted);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.reader-message {
  padding: 42px;
  color: var(--ui-text-muted);
  font-size: 14px;
}
.reader-message p {
  margin-top: 10px;
  font-size: 12px;
}
@media (max-width: 850px) {
  .guidance-steps {
    grid-template-columns: repeat(auto-fit, minmax(105px, 1fr));
  }
}
@media (max-width: 720px) {
  .sidebar {
    width: 62px;
    padding-top: 20px;
  }
  .quick-actions,
  .utility-actions {
    display: grid;
    grid-template-columns: 1fr;
  }
  .utility-actions {
    justify-items: center;
  }
  .utility-actions button:first-child {
    margin-right: 0;
  }
  .nav-item,
  .quick-actions .nav-item {
    font-size: 0;
    gap: 0;
    justify-content: center;
  }
  .history {
    visibility: hidden;
  }
  .asset-cards,
  .usage-cards {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .topbar {
    padding: 0 20px;
  }
  .content {
    padding: 36px 20px;
  }
  .page-heading {
    align-items: start;
  }
  .page-heading 
  .metrics > div {
    padding-left: 10px;
  }
  .reader-body {
    padding: 28px;
  }
  .alert {
    margin: 12px 20px 0;
  }
}
@media (max-width: 430px) {
  .status-pill {
    font-size: 0;
    padding: 9px;
  }
  .metrics {
    flex-wrap: wrap;
    gap: 14px 0;
  }
  .metrics > div {
    width: 50%;
  }
  .metrics > div:nth-child(2) {
    border: 0;
  }
  .metrics > div:nth-child(3) {
    padding-left: 0;
  }
  .path-form {
    flex-direction: column;
  }
}
.utility-actions .utility-popover{position:absolute;bottom:44px;left:-65px;z-index:60;width:270px;display:grid;gap:12px;padding:18px;background:var(--ui-bg-muted);color:var(--ui-text-muted);text-align:left;border:1px solid var(--ui-border);border-radius: var(--ui-radius);box-shadow:0 8px 28px var(--ui-bg-muted);pointer-events:none;font-size:13px;font-weight:400}.utility-popover>span{display:flex;justify-content:space-between;gap:12px}.utility-popover small,.utility-popover i{color:var(--ui-text-muted);font-size:11px;font-style:normal}.utility-popover b{font-size:12px;font-weight:500;color:var(--ui-text-muted)}

</style>
