import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, writeFile, readFile, appendFile } from 'node:fs/promises'
import { COMMITTED_PDFS, mixedScannedNativePdf, nativePdf, requirePdfTools, srt, syntheticWav } from './fixtures/synthetic-media.mjs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
import { DatabaseSync } from 'node:sqlite'
const project = fileURLToPath(new URL('../', import.meta.url))
const dir = join(project, '.audit/pdf-timeout', new Date().toISOString().replaceAll(':','-'))
const data=join(dir,'data'), src=join(dir,'sources'), host=join(dir,'host.json'), port=17869, base=`http://127.0.0.1:${port}`
await mkdir(data,{recursive:true}); await mkdir(src); await writeFile(host,JSON.stringify({power:'battery',idle_seconds:121}))
if(await fetch(base).then(()=>true,()=>false)) throw Error('端口已占用')
const binary=join(project,'server/target/debug/linkly-server')
const child=spawn(binary,[],{env:{...process.env,LINKLY_PORT:String(port),LINKLY_DATA_DIR:data,LINKLY_PUBLIC_DIR:join(project,'web/.output/public'),LINKLY_SYSTEM_STATE_FIXTURE:host,LINKLY_WATCH_FIXTURE_DIR:join(dir,'watch')},stdio:['ignore','pipe','pipe']})
child.stdout.on('data',b=>appendFile(join(dir,'server.log'),b)); child.stderr.on('data',b=>appendFile(join(dir,'server.log'),b))
const result={verified:false,rounds:[],startedAt:new Date().toISOString()}
// 样本在本次运行目录内合成，不读取任何 .audit 私人材料；运行目录整体保留供复核，可随时删除。
requirePdfTools()
// 本专项只验证调度与超时，不做识别断言，因此音频用无语音信号即可（不产生、也不校验转写文本）。
const samples={scanned:mixedScannedNativePdf(),short:COMMITTED_PDFS['short-native.pdf'](),audio:syntheticWav(2),subtitle:srt('batterysubtitlequince46218')}
result.samples=Object.fromEntries(Object.entries(samples).map(([name,value])=>[name,{bytes:Buffer.byteLength(value),sha256:createHash('sha256').update(value).digest('hex')}]))
const log=async x=>appendFile(join(dir,'observations.jsonl'),JSON.stringify({at:new Date().toISOString(),...x})+'\n')
async function req(path,body,method=body===undefined?'GET':'POST'){const r=await fetch(base+path,{method,headers:{Origin:base,'content-type':'application/json'},...(body===undefined?{}:{body:JSON.stringify(body)})}); const value=await r.json();if(!r.ok)throw Error(`${path} ${r.status} ${JSON.stringify(value)}`);return value}
async function until(fn,ms=20000){const end=Date.now()+ms;let err;while(Date.now()<end){try{return await fn()}catch(e){err=e;await delay(100)}}throw err}
try {
 await until(async()=>req('/api/v1/index/status')); await req('/api/v1/models/embedding',{enabled:false},'PUT')
 let st=await req('/api/v1/index/strategy');await req('/api/v1/index/strategy',{...st.settings,battery_saver:true},'PUT'); await until(async()=>{let v=await req('/api/v1/index/strategy');if(!v.runtime.enhancements_paused)throw Error('await battery');return v})
 let enh=await req('/api/v1/index/enhancements');await req('/api/v1/index/enhancements',{...enh,ocr_enabled:true,audio_transcription:true,video_transcription:true},'PUT');await req('/api/v1/roots',{path:src})
 for(let i=0;i<20;i++){
  const pre=String(i).padStart(2,'0');const p=join(src,`${pre}_zzz_strategy_native.pdf`);const token='batterynativepapaya46287 '.repeat(15)
  await writeFile(join(src,`${pre}_aaa_strategy_scanned.pdf`),samples.scanned);await writeFile(join(src,`${pre}_aab_strategy_audio.wav`),samples.audio);await writeFile(join(src,`${pre}_zzz_strategy_text.txt`),'batterytextdurian57391\n');await writeFile(p,nativePdf(token));await writeFile(join(src,`${pre}_zzz_strategy_subtitle.mp4`),samples.short);await writeFile(join(src,`${pre}_zzz_strategy_subtitle.srt`),samples.subtitle)
  await log({round:i,event:'created',hash:createHash('sha256').update(await readFile(p)).digest('hex')})
  let previous='';let end=Date.now()+30000;let done=false
  while(Date.now()<end){let db=new DatabaseSync(join(data,'linkly.sqlite3'),{readOnly:true});let row;try{row=db.prepare('SELECT d.id,d.state,d.revision,d.source_hash,length(d.body) body_length,m.status,m.error_code,m.cached_pages FROM documents d LEFT JOIN extraction_meta m ON m.document_id=d.id WHERE d.path=?').get(p);if(row){row.pages=db.prepare('SELECT page,method,length(body) body_length FROM extraction_pages WHERE document_id=?').all(row.id)}}finally{db.close()}
   let s=JSON.stringify(row);if(s!==previous){await log({round:i,event:'db',row});previous=s}if(row?.status==='complete'&&row.state==='ready'){let doc=await req(`/api/v1/documents/${row.id}/read`);if(!doc.body.includes('batterynativepapaya46287')) throw Error('正文缺失 token');done=true;break}if(row?.state==='failed')break;await delay(100)
  }
  await log({round:i,event:'end',done});result.rounds.push({round:i,done});if(!done)throw Error(`PDF第${i}轮未在等待期内完成`)
 }
 result.verified=result.rounds.length===20&&result.rounds.every(r=>r.done)
} catch(error) {result.error=error.stack;await log({event:'error',error:error.stack});process.exitCode=1} finally {result.finishedAt=new Date().toISOString();await writeFile(join(dir,'result.json'),JSON.stringify(result,null,2));child.kill('SIGTERM');await Promise.race([new Promise(r=>child.once('close',r)),delay(3000)]);console.log(dir)}
