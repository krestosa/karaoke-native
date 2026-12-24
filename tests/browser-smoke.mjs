import {spawn} from 'node:child_process';
import {mkdtemp,readFile,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import assert from 'node:assert/strict';

const exe=resolve(process.argv[2]||'target/release/karaoke-native.exe');
const chrome=process.argv[3];
if(!chrome)throw new Error('Supply a Chromium executable path.');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function until(fn,ms=10000){const end=Date.now()+ms;let last;while(Date.now()<end){try{const v=await fn();if(v)return v;}catch(e){last=e;}await sleep(100);}throw last||new Error('Timed out');}
const profile=await mkdtemp(join(tmpdir(),'karaoke-browser-'));
let server,browser,cdp,serverOut='',serverErr='',browserErr='';
const wav=join(profile,'test-tone.wav');
const sampleCount=48000*4,pcm=Buffer.alloc(44+sampleCount*2);
pcm.write('RIFF',0);pcm.writeUInt32LE(pcm.length-8,4);pcm.write('WAVEfmt ',8);pcm.writeUInt32LE(16,16);pcm.writeUInt16LE(1,20);pcm.writeUInt16LE(1,22);pcm.writeUInt32LE(48000,24);pcm.writeUInt32LE(96000,28);pcm.writeUInt16LE(2,32);pcm.writeUInt16LE(16,34);pcm.write('data',36);pcm.writeUInt32LE(sampleCount*2,40);for(let i=0;i<sampleCount;i++)pcm.writeInt16LE(Math.round(9000*Math.sin(i*2*Math.PI*440/48000)),44+i*2);
await writeFile(wav,pcm);
try{
  server=spawn(exe,['--web-test-server-fast'],{windowsHide:true,stdio:['pipe','pipe','pipe']});
  server.stdout.on('data',b=>serverOut+=b);server.stderr.on('data',b=>serverErr+=b);
  const line=await until(()=>serverOut.match(/URL=(https:\/\/\S+)/),10000);
  const url=new URL(line[1]);
  browser=spawn(chrome,['--headless=new','--remote-debugging-port=0','--no-first-run','--no-default-browser-check','--disable-background-networking','--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream','--use-file-for-fake-audio-capture='+wav,'--user-data-dir='+profile,'about:blank'],{windowsHide:true,stdio:['ignore','ignore','pipe']});
  browser.stderr.on('data',b=>browserErr+=b);
  const port=await until(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split(/\r?\n/)[0]),15000);
  const target=await until(async()=>{const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();return pages.find(t=>t.type==='page');});
  cdp=new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res,rej)=>{cdp.onopen=res;cdp.onerror=rej;});
  const pending=new Map();let id=0;
  cdp.onmessage=e=>{const m=JSON.parse(e.data);if(m.id&&pending.has(m.id)){const [res,rej]=pending.get(m.id);pending.delete(m.id);m.error?rej(Error(m.error.message)):res(m.result);}};
  const call=(method,params={})=>new Promise((res,rej)=>{const n=++id;pending.set(n,[res,rej]);cdp.send(JSON.stringify({id:n,method,params}));});
  const evaluate=async expression=>{const r=await call('Runtime.evaluate',{expression,returnByValue:true,userGesture:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.text);return r.result.value;};
  await call('Page.enable');await call('Runtime.enable');
  // Grant ordinary browser permissions in the temporary test profile only.
  try{await call('Browser.setPermission',{permission:{name:'local-network'},setting:'granted',origin:url.origin});}
  catch(e){console.log('Granular permission: '+e.message);try{await call('Browser.grantPermissions',{permissions:['localNetworkAccess'],origin:url.origin});}catch(e){console.log('Permission grant: '+e.message);}}
  await call('Page.navigate',{url:url.href});
  await until(()=>evaluate("document.readyState==='complete' && !!document.getElementById('start')"),10000);
  assert.equal(await evaluate('window.isSecureContext'),true);
  assert.equal(await evaluate("typeof navigator.mediaDevices.getUserMedia"),'function');
  await evaluate("document.getElementById('start').click()");
  try{await until(()=>evaluate("document.getElementById('status').textContent==='En directo' && parseFloat(document.getElementById('level').style.width)>25"),20000);}catch(e){throw Error('Browser failed: '+await evaluate("document.getElementById('hint').textContent")+' | '+browserErr.slice(-1000));}
  await sleep(700);
  assert.equal(await evaluate("document.getElementById('status').textContent"),'En directo');
  assert.equal(await evaluate("new URLSearchParams(location.hash.slice(1)).get('frame')"),'240');
  assert(await evaluate("document.querySelector('script[src*=mic]').src.includes('v=019')"),'New web version unavailable');
  const stats=await evaluate("document.getElementById('stats').textContent");
  console.log('Browser link: '+stats);
  const level=await evaluate("document.getElementById('db').textContent");
  server.stdin.write('\n');
  await until(()=>serverOut.includes('PEERS='),10000);
  const result=serverOut.match(/PEERS=(\d+) FRAMES=(\d+) FILTERED=([\d.eE+-]+) ERRORS=(\d+)/);
  assert(result&&Number(result[1])===1&&Number(result[2])>4800&&Number(result[3])>0&&Number(result[4])===0,'No valid audio at receiver: '+(result?result[0]:'missing counters')+' meter='+level);
  const counters=serverOut.match(/RECEIVED=(\d+) MISSING=(\d+) LATE=(\d+) UNDERRUNS=(\d+) DROPPED=(\d+) JITTER_MS=(\d+) OUTPUT_MS=(\d+) PLAYED=(\d+) GAP_MAX_MS=(\d+)/);
  assert(counters&&Number(counters[1])>50&&Number(counters[4])===0&&Number(counters[5])===0&&Number(counters[6])<=30&&Number(counters[8])>0,'Bad low-latency counters: '+(counters?.[0]??'missing'));
  console.log(counters[0]);
  await until(()=>evaluate("document.getElementById('status').textContent==='Sin conectar'"),5000);
  console.log('Chromium: secure context, permission, AudioWorklet, LAN WS/AES-GCM, synthetic capture, meter '+level+', server '+result[0]+', disconnect OK');
}finally{
  if(cdp)cdp.close();if(browser&&!browser.killed)browser.kill();if(server&&!server.killed){server.stdin.end();server.kill();}
  await sleep(500);await rm(profile,{recursive:true,force:true,maxRetries:4,retryDelay:300}).catch(()=>{});
}
