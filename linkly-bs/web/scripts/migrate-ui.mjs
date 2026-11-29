import { readFile, writeFile } from 'node:fs/promises'
import { resolve, relative, isAbsolute } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parse } from '@vue/compiler-sfc'
const web = fileURLToPath(new URL('../', import.meta.url))
const dryRun = process.argv.includes('--check')
const report = []
for (const input of process.argv.slice(2).filter(value => value !== '--check')) {
  const file = resolve(process.cwd(), input), location = relative(web, file)
  if (location.startsWith('..') || isAbsolute(location) || !location.endsWith('.vue')) throw new Error(`迁移范围必须是 web 内的 Vue 文件：${input}`)
  const source = await readFile(file, 'utf8'), { descriptor, errors } = parse(source)
  if (errors.length) throw new Error(`${input}: ${errors.join(', ')}`)
  if (!descriptor.template) continue
  const template = descriptor.template
  let count = 0
  const content = template.content.replace(/(<\/?)(button)(?=[\s>])/g, (_, prefix) => { count++; return `${prefix}UButton` })
  const target = source.slice(0, template.loc.start.offset) + content + source.slice(template.loc.end.offset)
  if (!dryRun && target !== source) await writeFile(file, target)
  report.push({ file: location, changedTags: count, written: !dryRun && target !== source })
}
console.log(JSON.stringify(report, null, 2))
