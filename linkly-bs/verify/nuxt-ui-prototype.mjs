import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { spawn } from 'node:child_process'
import { mkdtemp, realpath, mkdir, writeFile, readFile, copyFile, symlink, rm } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as delay } from 'node:timers/promises'
const project=fileURLToPath(new URL('../',import.meta.url)),web=join(project,'web')
const require=createRequire(resolve(process.env.LINKLY_VERIFY_DEPS??fileURLToPath(new URL('../../',import.meta.url)),'package.json'))
const {chromium}=require('playwright'),temp=await realpath(await mkdtemp(join(tmpdir(),'linkly-ui-probe-')))
const evidence=join(project,'.audit/nuxt-ui'),base='http://127.0.0.1:17869'
let service,browser
const run=(command,args,options={})=>new Promise((done,reject)=>{const child=spawn(command,args,{stdio:'inherit',...options});child.on('error',reject);child.on('close',code=>code===0?done():reject(new Error(`${command} exit ${code}`)))})
try{
 await symlink(join(web,'node_modules'),join(temp,'node_modules'),'dir');await symlink(join(web,'assets'),join(temp,'assets'),'dir')
 await writeFile(join(temp,'package.json'),'{}')
 await writeFile(join(temp,'nuxt.config.ts'),`export default defineNuxtConfig({extends:[${JSON.stringify(web)}],srcDir:'.',ssr:false,devtools:{enabled:false}})`)
 await copyFile(join(project,'verify/fixtures/nuxt-ui-app.vue'),join(temp,'app.vue'))
 await run(process.execPath,[join(web,'node_modules/nuxt/bin/nuxt.mjs'),'generate',temp],{env:{...process.env,PATH:'/opt/homebrew/opt/node@24/bin:'+process.env.PATH}})
 const child=spawn(join(project,'server/target/debug/linkly-server'),[],{env:{...process.env,LINKLY_PORT:'17869',LINKLY_DATA_DIR:join(temp,'data'),LINKLY_PUBLIC_DIR:join(temp,'.output/public')},stdio:'ignore'})
 service={child,done:new Promise(done=>child.once('close',done))}
 for(let n=0;n<150;n++){if(await fetch(base).then(r=>r.ok,()=>false))break;await delay(100)}
 browser=await chromium.launch({channel:process.env.LINKLY_VERIFY_CHANNEL||undefined,headless:true})
 const page=await browser.newPage({viewport:{width:1200,height:1100}}),errors=[],external=[],requests=[]
 page.on('pageerror',e=>errors.push(e.message));page.on('request',r=>requests.push(r.url()))
 await page.route('**/*',route=>{const url=new URL(route.request().url());if(!['127.0.0.1','localhost'].includes(url.hostname)&&!['data:','blob:'].includes(url.protocol)){external.push(url.href);return route.abort()}return route.continue()})
 await page.goto(base);await page.getByTestId('input').fill('contract')
 await page.getByTestId('select').click();await page.getByRole('option',{name:'Two',exact:true}).click()
 await page.getByTestId('checkbox').check();await page.getByTestId('switch').check()
 assert.equal(await page.getByTestId('values').innerText(),'contract two true true')
 await page.getByTestId('button').click();const dialog=page.getByRole('dialog',{name:'对话框',exact:true});await dialog.waitFor()
 await page.getByTestId('busy').click();await page.keyboard.press('Escape');assert.equal(await dialog.isVisible(),true)
 await page.getByTestId('busy').click();await page.keyboard.press('Escape');await dialog.waitFor({state:'hidden'})
 const focusReturned=await page.getByTestId('button').evaluate(e=>e===document.activeElement)
 await page.evaluate(()=>document.fonts.load('14px "Google Sans Variable"','Orange'))
 const styles=await page.evaluate(()=>{const css=getComputedStyle(document.documentElement),input=getComputedStyle(document.querySelector('[data-testid=input]'));return{font:input.fontFamily,radius:css.getPropertyValue('--ui-radius').trim(),letterSpacing:css.letterSpacing,primary:css.getPropertyValue('--ui-primary').trim(),bg:css.getPropertyValue('--ui-bg').trim(),button:document.querySelector('[data-testid=button]').className,input:document.querySelector('[data-testid=input]').className,fonts:[...document.fonts].filter(f=>f.family.includes('Google Sans')).map(f=>({family:f.family,status:f.status}))}})
 assert.match(styles.font,/Google Sans/);assert.ok(styles.fonts.some(f=>f.status==='loaded'));assert.deepEqual(errors,[]);assert.deepEqual(external,[])
 await page.screenshot({path:join(evidence,'prototype.png'),fullPage:true})
 await writeFile(join(evidence,'prototype.json'),JSON.stringify({verified:true,focusReturned,styles,external,requests,errors},null,2));console.log(JSON.stringify({verified:true,focusReturned,styles}))
}finally{if(browser)await browser.close();if(service){service.child.kill('SIGTERM');await service.done}await rm(temp,{recursive:true,force:true})}
