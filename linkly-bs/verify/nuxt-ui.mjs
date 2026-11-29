import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { mkdtemp, mkdir, writeFile, readFile, realpath, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
const project=fileURLToPath(new URL('../',import.meta.url)),base='http://127.0.0.1:17868'
const require=createRequire(resolve(process.env.LINKLY_VERIFY_DEPS??fileURLToPath(new URL('../../',import.meta.url)),'package.json'))
const {chromium}=require('playwright'),temp=await realpath(await mkdtemp(join(tmpdir(),'linkly-ui-')))
const evidence=join(project,'.audit/nuxt-ui/evidence'),cases=[],screenshots=[],errors=[],external=[],requests=[]
const result={verified:false,startedAt:new Date().toISOString(),cases,screenshots,errors,external,limitations:['用户主题已取代原版配色和字体，保留原版功能与布局要素，不进行原版像素一致性宣称。','Google Sans不含中文，中文使用系统字体回退。']}
const paletteSource=await readFile(join(project,'web/node_modules/tailwindcss/theme.css'),'utf8')
const palette=Object.fromEntries(['orange-500','fuchsia-500','zinc-50','zinc-100'].map(name=>{const match=paletteSource.match(new RegExp('--color-'+name+':\\s*([^;]+);'));assert.ok(match,name);return[name,match[1]]}))
let service,browser,page,root,library
const hash=b=>createHash('sha256').update(b).digest('hex')
await mkdir(evidence,{recursive:true})
async function until(fn,label,timeout=30000){let cause;const end=Date.now()+timeout;do{try{return await fn()}catch(e){cause=e;await delay(120)}}while(Date.now()<end);throw new Error(label,{cause})}
async function api(path,body,method=body===undefined?'GET':'POST'){const r=await fetch(base+path,{method,headers:{Origin:base,'content-type':'application/json'},...(body===undefined?{}:{body:JSON.stringify(body)})});const t=await r.text();assert.ok(r.ok,`${path} ${r.status} ${t}`);return t?JSON.parse(t):null}
async function shot(name){for(const id of ['home-guide','home-assets','home-usage'])if(await page.getByTestId(id).count())await until(async()=>assert.equal(await page.getByTestId(id).getAttribute('aria-busy'),'false'),'截图前等待当前数据');const file=name+'.png';await page.screenshot({path:join(evidence,file),fullPage:true,animations:'disabled'});const value={file,sha256:hash(await readFile(join(evidence,file)))};screenshots.push(value);return value}
async function check(id,name,fn){const row={id,name,status:'running'};cases.push(row);console.log(`验收 ${id} ${name}`);try{row.evidence=await fn();row.status='passed'}catch(e){row.status='failed';row.error=e.stack;row.cause=e.cause?.stack;throw e}finally{row.screenshot=await shot(id);await writeFile(join(evidence,'result.json'),JSON.stringify(result,null,2))}}
async function nav(name){const expand=page.getByRole('button',{name:'展开侧栏',exact:true});if(await expand.count())await expand.click();await page.getByRole('navigation',{name:'主导航'}).getByRole('button',{name,exact:true}).click()}
async function tool(name){await page.getByTestId('shell-footer').getByRole('button',{name,exact:true}).click()}
async function styles(){return page.evaluate(palette=>{const swatch=document.createElement('span');document.body.append(swatch);const color=value=>{swatch.style.color=value;return getComputedStyle(swatch).color};const root=getComputedStyle(document.documentElement),body=getComputedStyle(document.body);const value={font:body.fontFamily,letterSpacing:root.letterSpacing,radius:root.getPropertyValue('--ui-radius').trim(),primary:color(root.getPropertyValue('--ui-primary').trim()),secondary:color(root.getPropertyValue('--ui-secondary').trim()),orange500:color(palette['orange-500']),fuchsia500:color(palette['fuchsia-500']),zinc50:color(palette['zinc-50']),zinc100:color(palette['zinc-100']),bg:color(root.getPropertyValue('--ui-bg').trim()),bgMuted:color(root.getPropertyValue('--ui-bg-muted').trim()),textInverted:color(root.getPropertyValue('--ui-text-inverted').trim()),textHighlighted:color(root.getPropertyValue('--ui-text-highlighted').trim()),bgInverted:color(root.getPropertyValue('--ui-bg-inverted').trim()),borderInverted:color(root.getPropertyValue('--ui-border-inverted').trim())};swatch.remove();return value},palette)}
try{
 assert.equal(await fetch(base).then(()=>true,()=>false),false,'验收端口应空闲')
 const child=spawn(join(project,'server/target/debug/linkly-server'),[],{env:{...process.env,LINKLY_PORT:'17868',LINKLY_DATA_DIR:join(temp,'data'),LINKLY_PUBLIC_DIR:join(project,'web/.output/public'),LINKLY_WATCH_FIXTURE_DIR:join(temp,'watch')},stdio:'ignore'})
 service={child,done:new Promise(done=>child.once('close',done))}
 await until(async()=>assert.equal((await fetch(base)).status,200),'服务启动')
 await mkdir(join(temp,'source'));await mkdir(join(temp,'extra'))
 await writeFile(join(temp,'source/guide.md'),'# Theme fixture\nnuxtuithemeorchid35291\n');await writeFile(join(temp,'source/table.csv'),'name,value\norange,9\n')
 root=await api('/api/v1/roots',{path:join(temp,'source')});await api('/api/v1/notes',{body:'# 视觉验收笔记\n#themefixture\n用于字体与组件验证。'})
 browser=await chromium.launch({channel:process.env.LINKLY_VERIFY_CHANNEL||undefined,headless:true});page=await browser.newPage({viewport:{width:1440,height:1100}})
 page.on('pageerror',e=>errors.push(e.message));page.on('request',r=>requests.push(r.url()))
 await page.route('**/*',route=>{const u=new URL(route.request().url());if(!['127.0.0.1','localhost'].includes(u.hostname)&&!['data:','blob:'].includes(u.protocol)){external.push(u.href);return route.abort()}return route.continue()})
 await page.goto(base)
 await check('01-theme-light','分享主题的浅色参数、字体与默认控件',async()=>{
  await page.getByTestId('home-assets').locator('.asset-cards').waitFor()
  await page.evaluate(()=>{document.documentElement.classList.remove('dark');document.documentElement.classList.add('light')})
  await page.evaluate(()=>document.fonts.load('14px "Google Sans Variable"','Orange Fuchsia Zinc'))
  const v=await styles();assert.match(v.font,/Google Sans/);assert.equal(v.primary,v.orange500);assert.equal(v.secondary,v.fuchsia500);assert.equal(v.bg,v.zinc50);assert.equal(v.bgMuted,v.zinc100);assert.equal(v.textInverted,v.zinc50);assert.ok(['.5rem','0.5rem'].includes(v.radius));assert.equal(v.letterSpacing,'-0.16px')
  await nav('找资料');const input=page.getByTestId('search-input');await input.waitFor();assert.match(await input.getAttribute('class'),/bg-elevated/)
  assert.match(await page.getByTestId('search-submit').getAttribute('class'),/ring/)
  await nav('首页');return v
 })
 await check('02-theme-dark','分享主题的深色覆写与页面可读性',async()=>{
  await page.evaluate(()=>{document.documentElement.classList.remove('light');document.documentElement.classList.add('dark')})
  const v=await styles();assert.notEqual(v.bg,v.zinc50,'深色模式不能保留浅色背景');assert.notEqual(v.bgMuted,v.zinc100,'深色次级背景不能被浅色覆写');assert.equal(v.textHighlighted,v.zinc50);assert.equal(v.bgInverted,v.zinc50);assert.equal(v.borderInverted,v.zinc50)
  await shot('home-dark');await nav('笔记');await page.getByLabel('笔记时间线').waitFor();await shot('notes-dark')
  await page.evaluate(()=>{document.documentElement.classList.remove('dark');document.documentElement.classList.add('light')});return v
 })
 await check('03-source-modal','来源弹层保存期间禁止关闭并归还焦点',async()=>{
  await nav('资料库');await page.getByTestId('add-root-open').click();const modal=page.getByRole('dialog',{name:'添加新目录',exact:true});await modal.waitFor();await page.getByTestId('root-path').fill(join(temp,'extra'))
  let release,enteredResolve;const held=new Promise(r=>release=r),entered=new Promise(r=>enteredResolve=r)
  await page.route('**/api/v1/roots',async route=>{if(route.request().method()!=='POST')return route.continue();const response=await route.fetch();enteredResolve();await held;await route.fulfill({response})})
  await page.getByTestId('add-root').click();await entered;await page.keyboard.press('Escape');assert.equal(await modal.isVisible(),true);await page.mouse.click(5,5);assert.equal(await modal.isVisible(),true)
  release();await modal.waitFor({state:'hidden'});await page.unroute('**/api/v1/roots')
  await until(async()=>assert.equal(await page.getByTestId('add-root-open').evaluate(e=>document.activeElement===e),true),'来源弹层焦点归还')
  await page.getByTestId('manage-roots').click();await page.getByRole('dialog',{name:'管理资料来源',exact:true}).waitFor();await shot('sources-manage');await page.keyboard.press('Escape');return{escapeBlockedDuringSave:true,overlayBlockedDuringSave:true,focusReturned:true}
 })
 await check('04-library-editor','库标识、多选数字ID和标签组保持业务语义',async()=>{
  await page.getByRole('group',{name:'资料库页签'}).getByRole('button',{name:'库',exact:true}).click();await page.getByTestId('library-create-open').click()
  await page.getByRole('dialog',{name:'创建库',exact:true}).waitFor();await page.getByTestId('library-title').fill('Theme workspace')
  assert.equal(await page.getByTestId('library-slug').inputValue(),'theme-workspace');await page.getByTestId('library-slug').fill('manual-theme');await page.getByTestId('library-title').fill('Changed title');assert.equal(await page.getByTestId('library-slug').inputValue(),'manual-theme')
  await page.getByTestId('library-save').click();await page.getByRole('dialog').waitFor({state:'hidden'});library=(await api('/api/v1/libraries')).find(x=>x.slug==='manual-theme');assert.ok(library)
  await page.getByTestId('library-settings').click();await page.getByRole('dialog',{name:'库设置',exact:true}).waitFor();await page.getByRole('checkbox',{name:join(temp,'source'),exact:true}).check();await page.getByTestId('library-add-tag-group').click();await page.getByTestId('library-tag-group').fill('themefixture');await shot('library-settings')
  await page.getByTestId('library-save').click();await page.getByRole('dialog').waitFor({state:'hidden'});const saved=(await api('/api/v1/libraries')).find(x=>x.id===library.id)
  assert.deepEqual(saved.root_ids,[root.id]);assert.ok(saved.root_ids.every(x=>typeof x==='number'));assert.deepEqual(saved.note_tag_groups,[['themefixture']]);return saved
 })
 await check('05-index-pages','索引四页签、规则和重建弹层全部采用主题',async()=>{
  await tool('索引管理');const tabs=page.getByRole('navigation',{name:'索引管理页签'})
  for(const [label,name]of[['索引','index-status'],['规则','index-rules'],['无法解析','index-failures'],['高级','index-advanced']]){await tabs.getByRole('button',{name:label,exact:true}).click();await shot(name)}
  await page.getByRole('button',{name:'重建…',exact:true}).click();await page.getByRole('dialog',{name:'完全重建索引',exact:true}).waitFor();await shot('rebuild-confirm');await page.getByRole('dialog').getByRole('button',{name:'取消',exact:true}).click()
  await tabs.getByRole('button',{name:'规则',exact:true}).click();await page.getByRole('button',{name:/^添加规则 /}).first().click();await page.getByRole('dialog').waitFor();await shot('rule-dialog');await page.getByRole('dialog').getByRole('button',{name:'取消',exact:true}).click();return{tabs:4,dialogs:2}
 })
 await check('06-agent-privacy','Agent与隐私全部页签及工具状态',async()=>{
  await tool('Agent 使用');await page.getByTestId('agent-activity').waitFor();await shot('agent-overview');await page.getByTestId('agent-logs').click();await shot('agent-logs')
  await tool('隐私数据防护');for(const[label,name]of[['概览','privacy-overview'],['事件','privacy-events'],['设置','privacy-settings'],['应用隐私','privacy-apps']]){await page.getByRole('button',{name:label,exact:true}).click();await shot(name)}
  return{agentViews:2,privacyViews:4}
 })
 await check('07-reader-narrow-offline','阅读弹层、窄窗与本地图标字体无公网依赖',async()=>{
  await nav('找资料');await page.getByTestId('search-input').fill('nuxtuithemeorchid35291');await page.getByTestId('search-submit').click();const hit=page.getByTestId('search-result').filter({hasText:'guide.md'});await hit.waitFor();await hit.click();await page.getByTestId('reader-body').waitFor();await until(async()=>{const box=await page.getByRole('dialog',{name:'文档阅读',exact:true}).boundingBox();assert.ok(box&&box.width>=700&&box.x>=0&&box.x+box.width<=1441)},'阅读面板完全进入视口');await shot('reader');await page.keyboard.press('Escape');await page.getByTestId('reader-body').waitFor({state:'hidden'})
  await nav('首页');await page.setViewportSize({width:390,height:844});await page.getByTestId('home-usage').scrollIntoViewIfNeeded();assert.equal(await page.locator('.main').evaluate(e=>e.scrollWidth<=e.clientWidth),true);await shot('home-narrow')
  await page.setViewportSize({width:1440,height:1100});await nav('笔记');await shot('notes-light')
  const loaded=await page.evaluate(()=>[...document.fonts].some(f=>f.family.includes('Google Sans')&&f.status==='loaded'));assert.equal(loaded,true);assert.ok(requests.some(u=>/\.woff2(?:\?|$)/.test(u)));assert.deepEqual(external,[]);assert.deepEqual(errors,[])
  return{externalRequests:external,loadedGoogleSans:true,fontRequests:requests.filter(u=>u.includes('.woff2')).length}
 })
 result.verified=true;result.finishedAt=new Date().toISOString();result.environment={node:process.version,frontendEntrySha256:hash(await readFile(join(project,'web/.output/public/index.html'))),binarySha256:hash(await readFile(join(project,'server/target/debug/linkly-server')))}
 await writeFile(join(evidence,'result.json'),JSON.stringify(result,null,2));console.log('Nuxt UI全页面、主题、弹层与离线专项通过')
}finally{if(browser)await browser.close();if(service){service.child.kill('SIGTERM');await service.done}await rm(temp,{recursive:true,force:true})}
