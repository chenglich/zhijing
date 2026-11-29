import { icons as heroicons } from '@iconify-json/heroicons'
import process from 'node:process'

export default defineNuxtConfig({
  srcDir: '.',
  ssr: false,
  telemetry: false,
  modules: ['@nuxt/ui'],
  css: ['~/assets/css/main.css'],
  ui: { fonts: false },
  icon: {
    provider: 'none',
    fallbackToApi: false,
    clientBundle: { icons: [...Object.keys(heroicons.icons), ...Object.keys(heroicons.aliases || {})].map(name => `heroicons:${name}`), sizeLimitKb: 2048 },
  },
  devtools: { enabled: false },
  devServer: { host: '127.0.0.1' },
  nitro: {
    devProxy: {
      '/api': {
        target: `http://127.0.0.1:${process.env.LINKLY_PORT || '17862'}/api`,
        changeOrigin: true,
      },
    },
  },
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
