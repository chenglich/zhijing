<script setup lang="ts">
const icons = {
  chat: 'i-heroicons-chat-bubble-left-right',
  search: 'i-heroicons-magnifying-glass',
  home: 'i-heroicons-home',
  notes: 'i-heroicons-pencil-square',
  clips: 'i-heroicons-bookmark',
  creations: 'i-heroicons-photo',
  sources: 'i-heroicons-folder',
  history: 'i-heroicons-clock',
  account: 'i-heroicons-user-circle',
  index: 'i-heroicons-check-circle',
  agent: 'i-heroicons-cpu-chip',
  privacy: 'i-heroicons-shield-check',
  quota: 'i-heroicons-chart-bar',
  sidebar: 'i-heroicons-view-columns',
} as const

defineProps<{ name: keyof typeof icons }>()
</script>

<template>
  <UIcon :name="icons[name]" aria-hidden="true" />
</template>
