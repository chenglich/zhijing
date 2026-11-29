import { readdir, readFile, writeFile } from 'node:fs/promises'
import { resolve, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { spawnSync } from 'node:child_process'
import { inflateRawSync } from 'node:zlib'
import { isDeepStrictEqual } from 'node:util'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'
import { parse as parseSfc } from '@vue/compiler-sfc'
import { parse as parseScript } from '@babel/parser'
import postcss from 'postcss'
import selectorParser from 'postcss-selector-parser'

const web = fileURLToPath(new URL('../', import.meta.url))
const forbiddenTags = new Set(['button', 'input', 'textarea', 'select', 'dialog'])
const legacyClasses = new Set(['button', 'text-button', 'icon-button', 'primary', 'secondary', 'danger'])
const skinProperties = /^(background|color|border|outline|box-shadow|font|padding|appearance|accent-color)/
const hexColor = /#[\da-f]{3,8}\b/i
const colorFunction = /\b(?:rgba?|hsla?|oklch|oklab|lab|lch)\s*\(/i
const namedColor = /\b(?:white|black|red|blue|green|gray|grey|purple|pink|orange|yellow|silver|navy|teal|maroon|lime|aqua|fuchsia)\b/i
const issues = [], inventory = []
function issue(file, line, message, target = issues) { target.push({ file, line, message }) }
function walk(node, visit) { if (!node || typeof node !== 'object') return; visit(node); for (const [key, value] of Object.entries(node)) { if (['loc', 'tokens', 'comments', 'extra'].includes(key)) continue; if (Array.isArray(value)) value.forEach(item => walk(item, visit)); else if (value && typeof value === 'object') walk(value, visit) } }
function cssCheck(file, source, target) {
  let root
  try { root = postcss.parse(source) } catch (error) { issue(file, 1, error.message, target); return }
  root.walkDecls(decl => {
    if (['font-family', 'font'].includes(decl.prop) && !/var\(--font-|monospace|inherit/.test(decl.value)) issue(file, decl.source.start.line, '界面字体必须继承主题，正文代码可保留等宽字体', target)
    if (decl.important) issue(file, decl.source.start.line, '禁止用 !important 覆盖 Nuxt UI', target)
    if (/var\(--color-/.test(decl.value)) issue(file, decl.source.start.line, '业务样式使用 --ui-* 语义变量，不直接绑定 Tailwind 调色板', target)
    if (hexColor.test(decl.value) || colorFunction.test(decl.value) || (/^(?:background|color|border|outline|box-shadow|fill|stroke)/.test(decl.prop) && namedColor.test(decl.value))) issue(file, decl.source.start.line, `颜色必须来自主题语义变量：${decl.prop}: ${decl.value}`, target)
    if (decl.prop === 'border-radius' && !/var\(/.test(decl.value) && !/^(?:0|50%|100%|9999px|inherit)$/.test(decl.value)) issue(file, decl.source.start.line, `非圆形圆角必须使用 --ui-radius：${decl.value}`, target)
    if (!skinProperties.test(decl.prop)) return
    if (decl.parent.type !== 'rule') return
    let legacy = false
    try { selectorParser(selectors => { selectors.walkTags(tag => { if (forbiddenTags.has(tag.value)) legacy = true }); selectors.walkClasses(name => { if (legacyClasses.has(name.value)) legacy = true }) }).processSync(decl.parent.selector) } catch { issue(file, decl.source.start.line, `无法解析选择器 ${decl.parent.selector}`, target) }
    if (legacy) issue(file, decl.source.start.line, `移除旧原生控件皮肤，使用 Nuxt UI 配置：${decl.parent.selector} { ${decl.prop} }`, target)
  })
  root.walkAtRules(rule => { if (rule.name === 'import' && /https?:|\/\//.test(rule.params)) issue(file, rule.source.start.line, '禁止运行时公网样式或字体', target) })
}
function vueCheck(file, source, target = issues) {
  const { descriptor, errors } = parseSfc(source)
  for (const error of errors) issue(file, 1, String(error), target)
  const tags = {}
  if (descriptor.template?.ast) walk(descriptor.template.ast, node => {
    if (node.type !== 1) return
    tags[node.tag] = (tags[node.tag] || 0) + 1
    const line = node.loc?.start.line ?? 1
    if (forbiddenTags.has(node.tag)) issue(file, line, `通用控件必须使用 Nuxt UI，发现 <${node.tag}>`, target)
    for (const prop of node.props || []) {
      const content = prop.type === 6 ? prop.value?.content : prop.exp?.content
      if ((prop.name === 'class' || prop.arg?.content === 'class') && content && /(?:text|bg|border|ring|outline|fill|stroke|shadow)-(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-\d+|\[#[\da-f]{3,8}\]/i.test(content)) issue(file, line, '类名使用主题语义色，不直接绑定调色板或硬编码颜色', target)
      if ((prop.name === 'style' || prop.arg?.content === 'style') && content && (hexColor.test(content) || colorFunction.test(content))) issue(file, line, '动态样式颜色必须来自主题变量', target)
      if (prop.type === 6 && prop.name === 'role' && prop.value?.content === 'dialog') issue(file, line, '使用 UModal 或 USlideover，不手写 role=dialog 弹层', target)
      if (node.tag === 'component' && ((prop.type === 6 && prop.name === 'is' && forbiddenTags.has(prop.value?.content)) || (prop.type === 7 && prop.arg?.content === 'is' && /['"](?:button|input|select|textarea|dialog)['"]/.test(prop.exp?.content ?? '')))) issue(file, line, '禁止通过动态组件绕过通用控件要求', target)
    }
  })
  for (const style of descriptor.styles) { const local = []; cssCheck(file, style.content, local); target.push(...local.map(entry => ({ ...entry, line: entry.line + style.loc.start.line - 1 }))) }
  for (const script of [descriptor.script, descriptor.scriptSetup].filter(Boolean)) { const local = []; scriptCheck(file, script.content, local); target.push(...local.map(entry => ({ ...entry, line: entry.line + script.loc.start.line - 1 }))) }
  return tags
}
function scriptCheck(file, source, target) {
  try { const ast = parseScript(source, { sourceType: 'module', plugins: ['typescript'] }); walk(ast, node => {
    if (node.type === 'TemplateElement' && (hexColor.test(node.value.raw) || colorFunction.test(node.value.raw))) issue(file, node.loc?.start.line ?? 1, '模板字符串颜色必须来自主题变量', target)
    if (node.type === 'StringLiteral' && (/^#[\da-f]{3,8}$/i.test(node.value) || /^(?:rgb|hsl|oklch|oklab)\(/.test(node.value))) issue(file, node.loc?.start.line ?? 1, `脚本颜色必须来自主题变量：${node.value}`, target)
    if (node.type === 'CallExpression' && node.callee.type === 'MemberExpression' && ['showModal', 'alert', 'confirm', 'prompt'].includes(node.callee.property.name)) issue(file, node.loc?.start.line ?? 1, '使用 Nuxt UI 受控弹层，不使用原生对话框', target)
    if (node.type === 'ImportDeclaration' && /^(?:element-plus|primevue|vuetify|shadcn|reka-ui|@headlessui)/.test(node.source.value)) issue(file, node.loc?.start.line ?? 1, '直接使用已选 Nuxt UI，不混用另一套控件库', target)
  }) } catch (error) { issue(file, 1, `脚本解析失败：${error.message}`, target) }
}
async function discover(dir) {
  const result = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.') || ['node_modules', 'scripts', 'design', 'public'].includes(entry.name)) continue
    const file = resolve(dir, entry.name)
    if (entry.isDirectory()) result.push(...await discover(file))
    else if (entry.isFile() && /\.(?:vue|css|ts|js)$/.test(entry.name)) result.push(file)
  }
  return result.sort()
}
function selfTest() {
  const bad = [], good = []
  vueCheck('bad.vue', '<template><button>错误</button><component is="select"/><div role="dialog"/></template><style>.field input{background:#fff;border-radius:5px}</style>', bad)
  vueCheck('good.vue', '<template><UButton>保存</UButton><UInput/><USelect/><UModal/></template><style>.panel{background:var(--ui-bg);border-radius:var(--ui-radius);display:grid}</style>', good)
  if (bad.length < 5 || good.length) throw new Error('UI规范自测失败')
  console.log(JSON.stringify({ selfTest: 'passed', rejectedViolations: bad.length }))
}
selfTest()
if (process.argv.includes('--self-test')) process.exit(0)
for (const file of await discover(web)) {
  const name = relative(web, file), source = await readFile(file, 'utf8')
  if (/\.vue$/.test(name)) {
    if (/^components\/(?:.*\/)?U[A-Z][^/]*\.vue$/.test(name)) issue(name, 1, '禁止本地组件冒充 Nuxt UI 的 U 前缀组件')
    inventory.push({ file: name, tags: vueCheck(name, source) })
  } else if (/\.css$/.test(name)) {
    if (name === 'assets/css/theme.generated.css') continue
    cssCheck(name, source, issues)
  } else if (!['nuxt.config.ts', 'app.config.ts'].includes(name)) scriptCheck(name, source, issues)
}
const theme = JSON.parse(await readFile(resolve(web, 'design/theme.json'), 'utf8'))
const themeSource = JSON.parse(await readFile(resolve(web, 'design/theme-source.json'), 'utf8'))
try {
  const encoded = new URL(themeSource.url).searchParams.get('doc')
  const original = JSON.parse(inflateRawSync(Buffer.from(encoded, 'base64url')).toString())
  if (!isDeepStrictEqual(theme, original)) issue('design/theme.json', 1, '主题参数必须与用户分享链接一致；修改视觉基线须同步真实来源')
} catch { issue('design/theme-source.json', 1, '无法验证主题来源链接') }
const themeResult = spawnSync(process.execPath, [resolve(web, 'scripts/generate-theme.mjs'), '--check'], { cwd: web, encoding: 'utf8' })
if (themeResult.status !== 0) issue('design/theme.json', 1, `主题派生文件不一致：${themeResult.stderr || themeResult.stdout}`)
const config = await readFile(resolve(web, 'nuxt.config.ts'), 'utf8'), app = await readFile(resolve(web, 'app.vue'), 'utf8'), appConfig = await readFile(resolve(web, 'app.config.ts'), 'utf8')
if (!/['"]@nuxt\/ui['"]/.test(config)) issue('nuxt.config.ts', 1, '必须注册 @nuxt/ui')
if (!/<UApp(?:\s|>)/.test(app)) issue('app.vue', 1, '根应用必须使用 UApp')
if (!/design\/theme\.json/.test(appConfig)) issue('app.config.ts', 1, '全局主题必须从单一 theme.json 派生')
function verifyConfigDerivation(source, input) {
  const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, esModuleInterop: true } }).outputText
  const exports = {}
  runInNewContext(compiled, { exports, defineAppConfig: value => value, require: name => {
    if (name !== './design/theme.json') throw new Error(`不支持的主题配置依赖 ${name}`)
    return input
  } }, { timeout: 1000 })
  const ui = JSON.parse(JSON.stringify(exports.default.ui))
  if (!isDeepStrictEqual(ui.colors, input.colors)) throw new Error('colors 必须从主题派生')
  if (ui.button?.defaultVariants?.variant !== input.style.defaults.variants.buttons) throw new Error('按钮默认 variant 必须从主题派生')
  for (const name of ['input', 'inputDate', 'inputTime', 'inputMenu', 'inputNumber', 'inputTags', 'pinInput', 'select', 'selectMenu', 'textarea']) {
    if (ui[name]?.defaultVariants?.variant !== input.style.defaults.variants.inputs) throw new Error(`${name} 默认 variant 必须从主题派生`)
  }
}
try {
  verifyConfigDerivation(appConfig, theme)
  const probe = structuredClone(theme)
  probe.colors = { primary: 'probe-primary', secondary: 'probe-secondary', neutral: 'probe-neutral' }
  probe.style.defaults.variants = { buttons: 'probe-button', inputs: 'probe-input' }
  verifyConfigDerivation(appConfig, probe)
} catch (error) { issue('app.config.ts', 1, `主题派生检查失败：${error.message}`) }

const outputIndex = process.argv.indexOf('--report')
if (outputIndex >= 0) await writeFile(resolve(process.argv[outputIndex + 1]), JSON.stringify({ passed: !issues.length, inventory, issues }, null, 2))
if (issues.length) { console.error(JSON.stringify({ passed: false, issues }, null, 2)); process.exit(1) }
console.log(JSON.stringify({ passed: true, vueFiles: inventory.length, components: inventory.reduce((sum, file) => sum + Object.entries(file.tags).filter(([tag]) => tag.startsWith('U')).reduce((count, [, n]) => count + n, 0), 0) }))
