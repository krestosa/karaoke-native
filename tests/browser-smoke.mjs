import {spawn} from 'node:child_process';
import {mkdtemp,readFile,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {createHash,X509Certificate} from 'node:crypto';
import tls from 'node:tls';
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
  server=spawn(exe,['--web-test-server'],{windowsHide:true,stdio:['pipe','pipe','pipe']});
  server.stdout.on('data',b=>serverOut+=b);server.stderr.on('data',b=>serverErr+=b);
  const line=await until(()=>serverOut.match(/URL=(https:\/\/\S+) CERT=(http:\/\/\S+)/),10000);
  const url=new URL(line[1]);const certUrl=line[2];
  const cert=Buffer.from(await (await fetch(certUrl)).arrayBuffer());
  const root=new X509Certificate(cert);assert(root.ca);
  const pin=await new Promise((res,rej)=>{
    const sock=tls.connect({host:url.hostname,port:Number(url.port),ca:root.toString(),rejectUnauthorized:true},()=>{
      assert(sock.authorized);const leaf=new X509Certificate(sock.getPeerCertificate().raw);
      res(createHash('sha256').update(leaf.publicKey.export({type:'spki',format:'der'})).digest('base64'));sock.end();
    });sock.on('error',rej);
  });
  // Isolated automation profile accepts ONLY the freshly verified test leaf SPKI.
  // No changes to the user's browser, certificate store or Windows settings.
  browser=spawn(chrome,['--headless=new','--remote-debugging-port=0','--no-first-run','--no-default-browser-check','--disable-background-networking','--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream','--use-file-for-fake-audio-capture='+wav,'--ignore-certificate-errors-spki-list='+pin,'--user-data-dir='+profile,'about:blank'],{windowsHide:true,stdio:['ignore','ignore','pipe']});
  browser.stderr.on('data',b=>browserErr+=b);
  const port=await until(async()=>Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split(/\r?\n/)[0]),15000);
  const target=await until(async()=>{const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();return pages.find(t=>t.type==='page');});
  cdp=new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res,rej)=>{cdp.onopen=res;cdp.onerror=rej;});
  const pending=new Map();let id=0;
  cdp.onmessage=e=>{const m=JSON.parse(e.data);if(m.id&&pending.has(m.id)){const [res,rej]=pending.get(m.id);pending.delete(m.id);m.error?rej(Error(m.error.message)):res(m.result);}};
  const call=(method,params={})=>new Promise((res,rej)=>{const n=++id;pending.set(n,[res,rej]);cdp.send(JSON.stringify({id:n,method,params}));});
  const evaluate=async expression=>{const r=await call('Runtime.evaluate',{expression,returnByValue:true,userGesture:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.text);return r.result.value;};
  await call('Page.enable');await call('Runtime.enable');await call('Page.navigate',{url:url.href});
  await until(()=>evaluate("document.readyState==='complete' && !!document.getElementById('start')"),10000);
  assert.equal(await evaluate('window.isSecureContext'),true);
  assert.equal(await evaluate("typeof navigator.mediaDevices.getUserMedia"),'function');
  await evaluate("document.getElementById('start').click()");
  await until(()=>evaluate("document.getElementById('status').textContent==='En directo' && parseFloat(document.getElementById('level').style.width)>25"),15000);
  await sleep(700);
  assert.equal(await evaluate("document.getElementById('status').textContent"),'En directo');
  const level=await evaluate("document.getElementById('db').textContent");
  server.stdin.write('\n');
  await until(()=>serverOut.includes('PEERS='),10000);
  const result=serverOut.match(/PEERS=(\d+) FRAMES=(\d+) FILTERED=([\d.eE+-]+) ERRORS=(\d+)/);
  assert(result&&Number(result[1])===1&&Number(result[2])>4800&&Number(result[3])>0&&Number(result[4])===0,'No valid audio at receiver: '+(result?result[0]:'missing counters')+' meter='+level);
  await until(()=>evaluate("document.getElementById('status').textContent==='Sin conectar'"),5000);
  console.log('Chromium: secure context, permission, AudioWorklet, WSS, real synthetic capture, meter '+level+', server '+result[0]+', disconnect OK');
}finally{
  if(cdp)cdp.close();if(browser&&!browser.killed)browser.kill();if(server&&!server.killed){server.stdin.end();server.kill();}
  await sleep(500);await rm(profile,{recursive:true,force:true,maxRetries:4,retryDelay:300}).catch(()=>{});
}
