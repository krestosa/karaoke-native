import {spawn,execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {createHash} from 'node:crypto';
import assert from 'node:assert/strict';
import {runInNewContext} from 'node:vm';
const exe=resolve(process.argv[2]),adb=process.argv[3],apk=resolve(process.argv[4]??'KaraokeMic.apk');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const sh=(...args)=>execFileSync(adb,['shell',...args],{encoding:'utf8',timeout:18000,windowsHide:true,stdio:['ignore','pipe','pipe']});
function ui(){sh('uiautomator','dump','/sdcard/karaoke-qr-test.xml');try{return sh('cat','/sdcard/karaoke-qr-test.xml');}finally{sh('rm','-f','/sdcard/karaoke-qr-test.xml');}}
function tap(xml,label){for(const n of xml.match(/<node\b[^>]*>/g)||[]){if(!n.includes('text="'+label+'"')&&!n.includes('content-desc="'+label+'"'))continue;const b=n.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/);if(b){sh('input','tap',String((+b[1]+ +b[3])>>1),String((+b[2]+ +b[4])>>1));return true;}}return false;}
async function until(fn,ms=12000){const end=Date.now()+ms;while(Date.now()<end){const value=await fn();if(value)return value;await sleep(250);}throw Error('Timeout');}
const hash=b=>createHash('sha256').update(b).digest('hex');
let server,out='',err='',started=false;
try{
  server=spawn(exe,['--native-test-server','--exclusive-output'],{windowsHide:true,stdio:['pipe','pipe','pipe']});
  server.stdout.on('data',b=>out+=b);server.stderr.on('data',b=>err+=b);
  const page=new URL((await until(()=>{if(server.exitCode!==null)throw Error('Receiver exited');return out.match(/PAIRING_URL=(http:\/\/\S+)/)}))[1]);
  const landing=await fetch(page.href,{signal:AbortSignal.timeout(5000)});
  assert.equal(landing.status,200);const html=await landing.text();
  assert(html.includes('Abrir o instalar Karaoke')&&!html.includes(page.hash.slice(1)));
  const elements=Object.fromEntries(['open','direct','message'].map(id=>[id,{hidden:true,removeAttribute(name){delete this[name];}}]));
  const loc={hash:page.hash,hostname:page.hostname,port:page.port,origin:page.origin};let change;
  runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1],{location:loc,document:{getElementById:id=>elements[id]},addEventListener:(event,fn)=>{if(event==='hashchange')change=fn;},encodeURIComponent});
  assert(elements.open.href.includes('package=com.karaoke.mic;S.browser_fallback_url=')&&elements.direct.href.endsWith(page.hash.slice(1)));
  const deep=elements.direct.href;
  loc.hash='#'+'f'.repeat(64);change();assert(elements.direct.href.endsWith('f'.repeat(64)));
  loc.hash='#invalid';change();assert(elements.open.hidden&&elements.direct.hidden&&!elements.direct.href);
  console.log('LANDING_LINK_REFRESH=PASS');
  const download=await fetch(new URL('/KaraokeMic.apk',page),{signal:AbortSignal.timeout(10000)});
  assert.equal(download.status,200);
  assert.equal(hash(Buffer.from(await download.arrayBuffer())),hash(readFileSync(apk)));
  assert.equal((await fetch(new URL('/not-found',page))).status,404);
  console.log('HTTP_LAN_APK=PASS (exact SHA256, static page, 404)');
  const remote=sh("printf 'GET /join HTTP/1.1\\r\\nHost: "+page.host+"\\r\\nConnection: close\\r\\n\\r\\n' | toybox nc -w 5 "+page.hostname+" "+page.port);
  assert(remote.includes('HTTP/1.1 200 OK')&&remote.includes('Abrir o instalar Karaoke'),'Phone TCP access failed');
  console.log('PHONE_HTTP=PASS');
  const directMode=process.argv.includes('--direct');
  let xml='';
  if(directMode){sh("am start -W -a android.intent.action.VIEW -c android.intent.category.BROWSABLE -d '"+deep+"'");}
  else {
    sh("am start -W -a android.intent.action.VIEW -d '"+page.href+"' -p com.brave.browser");
    await sleep(1000);
    await until(()=>{xml=ui();if(xml.includes('Listo para conectar'))return true;if(tap(xml,'Abrir o instalar Karaoke'))return true;if(tap(xml,'Cancel')||tap(xml,'Cancelar'))return false;return false;},20000);
  }
  await sleep(800);
  await until(()=>{xml=ui();if(xml.includes('Listo para conectar'))return true;tap(xml,'Abrir')||tap(xml,'Open')||tap(xml,'Open app')||tap(xml,'Abrir aplicación');return false;},15000);
  console.log(directMode?'IMPLICIT_DEEP_LINK_PAIRING=PASS':'BROWSER_TO_APP_PAIRING=PASS');
  assert(tap(xml,'Activar micrófono'),'Microphone control missing');started=true;
  await sleep(700);xml=ui();
  tap(xml,'While using the app')||tap(xml,'Mientras se usa la app')||tap(xml,'Mientras usas la app')||tap(xml,'Allow')||tap(xml,'Permitir');
  await sleep(6000);
  const pid=sh('pidof','com.karaoke.mic').trim();
  assert(pid,'App missing');
  const logs=execFileSync(adb,['logcat','-d','--pid='+pid,'-s','KaraokeMic:I','*:S'],{encoding:'utf8',timeout:10000,windowsHide:true});
  assert(logs.includes('En directo | UDP | PCM 48 kHz'),'Audio not live');
  server.stdin.write('\n');await until(()=>out.includes('PEERS='));
  const counts=out.match(/PEERS=\d+ RECEIVED=\d+ PLAYED=\d+ MISSING=\d+ LATE=\d+ UNDERRUNS=\d+ DROPPED=\d+ JITTER_MS=\d+ OUTPUT_MS=\d+ GAP_MAX_MS=\d+ ERRORS=\d+/);
  assert(counts,'No counters');const c=Object.fromEntries([...counts[0].matchAll(/([A-Z_]+)=(\d+)/g)].map(m=>[m[1],Number(m[2])]));
  assert(c.PEERS===1&&c.PLAYED>0&&c.ERRORS===0&&c.UNDERRUNS===0&&c.DROPPED===0,'UDP check failed');
  console.log('UDP_AFTER_PAIRING=PASS '+counts[0]);
}finally{
  if(started)try{sh('am','force-stop','com.karaoke.mic');}catch{}
  if(server&&!server.killed){server.stdin.end();server.kill();}
}
