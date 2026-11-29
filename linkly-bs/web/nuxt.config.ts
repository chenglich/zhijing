import { icons as heroicons } from '@iconify-json/heroicons'

export default defineNuxtConfig({
  srcDir: '.',
  ssr: false,
  modules: ['@nuxt/ui'],
  css: ['~/assets/css/main.css'],
  ui: { fonts: false },
  icon: {
    provider: 'none',
    fallbackToApi: false,
    clientBundle: { icons: [...Object.keys(heroicons.icons), ...Object.keys(heroicons.aliases || {})].map(name => `heroicons:${name}`), sizeLimitKb: 2048 },
  },
  devtools: { enabled: false },
  compatibilityDate: "2025-05-15",
  app: {
    head: {
      title: "Linkly 本地工作台",
      htmlAttrs: { lang: "zh-CN" },
      meta: [
        { name: "viewport", content: "width=device-width, initial-scale=1" },
      ],
    },
  },
});
