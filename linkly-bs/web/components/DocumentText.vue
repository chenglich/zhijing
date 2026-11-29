<script setup lang="ts">
const props = defineProps<{ title: string; body: string }>()
const pageSize = 200
const pageStart = ref(0)
const selectedLine = ref<number | null>(null)
const lineList = ref<HTMLElement | null>(null)
const lines = computed(() => props.body.split(/\r\n?|\n/))
const visible = computed(() => lines.value.slice(pageStart.value, pageStart.value + pageSize))

const outline = computed(() => {
  if (!/\.mdx?$/i.test(props.title)) return []
  const headings: { line: number; depth: number; title: string }[] = []
  let fence: string | null = null
  for (const [line, text] of lines.value.entries()) {
    const marker = text.match(/^ {0,3}(`{3,}|~{3,})(.*)$/)
    if (fence) {
      if (marker?.[1] && marker[2] !== undefined && marker[1][0] === fence[0] && marker[1].length >= fence.length && !marker[2].trim()) fence = null
      continue
    }
    if (marker?.[1]) {
      fence = marker[1]
      continue
    }
    const heading = text.match(/^ {0,3}(#{1,6})\s+(.+?)\s*$/)
    if (!heading?.[1] || heading[2] === undefined) continue
    headings.push({ line, depth: heading[1].length, title: heading[2].replace(/\s+#+$/, "") })
  }
  return headings
})

async function goTo(line: number) {
  if (line < 0 || line >= lines.value.length) return
  pageStart.value = Math.floor(line / pageSize) * pageSize
  selectedLine.value = line
  await nextTick()
  lineList.value?.querySelector('[data-line="' + line + '"]')?.scrollIntoView({ block: "nearest" })
}
</script>

<template>
  <div class="document-text">
    <details v-if="outline.length" open>
      <summary>大纲</summary>
      <nav aria-label="文档大纲">
        <UButton
          variant="ghost"
          v-for="heading in outline"
          :key="heading.line"
          type="button"
          :style="{ paddingInlineStart: ((heading.depth - 1) * 12 + 6) + 'px' }"
          @click="goTo(heading.line)"
        >{{ heading.title }}</UButton>
      </nav>
    </details>
    <div v-if="lines.length > pageSize" class="line-navigation" aria-label="正文分页">
      <UButton :disabled="pageStart === 0" @click="goTo(pageStart - pageSize)">上一页</UButton>
      <span>第 {{ pageStart + 1 }}–{{ pageStart + visible.length }} 行，共 {{ lines.length }} 行</span>
      <UButton :disabled="pageStart + pageSize >= lines.length" @click="goTo(pageStart + pageSize)">下一页</UButton>
    </div>
    <div ref="lineList" class="document-lines" aria-label="文档正文">
      <div v-for="(line, offset) in visible" :key="pageStart + offset" :data-line="pageStart + offset"
        :class="{ selected: selectedLine === pageStart + offset }">
        <span aria-hidden="true">{{ pageStart + offset + 1 }}</span><code>{{ line }}</code>
      </div>
    </div>
  </div>
</template>

<style scoped>
.document-text { margin-top: 20px; }
details { padding: 8px; margin-bottom: 14px; border: 1px solid var(--ui-border); border-radius: var(--ui-radius); }
summary { cursor: pointer; }
nav { display: grid; max-height: 180px; overflow: auto; margin-top: 6px; }
nav button { text-align: start; overflow-wrap: anywhere; }
.selected { background: var(--ui-bg-elevated); }
.line-navigation { display: flex; justify-content: space-between; align-items: center; gap: 6px; margin: 8px 0; font-size: 12px; }
.document-lines > div { display: grid; grid-template-columns: 3em minmax(0, 1fr); gap: 10px; min-height: 1.6em; }
.document-lines span { color: var(--ui-text-muted); text-align: end; font-variant-numeric: tabular-nums; user-select: none; }
.document-lines code { white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
