import {spawn,execFileSync} from 'node:child_process';
import {resolve} from 'node:path';
import assert from 'node:assert/strict';
const exe=resolve(process.argv[2]||'target/release/karaoke-native.exe'),adb=process.argv[3];
if(!adb)throw Error('Supply adb.exe path');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const sh=(...args)=>execFileSync(adb,['shell',...args],{encoding:'utf8',timeout:15000,windowsHide:true,stdio:['ignore','pipe','pipe']});
function ui(){
  sh('uiautomator','dump','/sdcard/karaoke-test-ui.xml');
  try{return sh('cat','/sdcard/karaoke-test-ui.xml');}finally{sh('rm','/sdcard/karaoke-test-ui.xml');}
}
function node(xml,label){
  for(const n of xml.match(/<node\b[^>]*>/g)||[]){
    if(!n.includes('text="'+label+'"'))continue;
    const b=n.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/);
    if(b)return [(+b[1]+ +b[3])>>1,(+b[2]+ +b[4])>>1];
  }
}
function stats(xml){return (xml.match(/text="(RTT [^"]+)"/)||[])[1]||'';}
const fast=process.argv[4]==='fast';
let out='',err='',server,active=false;
async function until(fn,ms=10000){const end=Date.now()+ms;while(Date.now()<end){const x=fn();if(x)return x;await sleep(100);}throw Error('Timed out');}
try{
  server=spawn(exe,[fast?'--web-test-server-fast':'--web-test-server'],{windowsHide:true,stdio:['pipe','pipe','pipe']});server.stdout.on('data',b=>out+=b);server.stderr.on('data',b=>err+=b);
  const line=await until(()=>{if(server.exitCode!==null)throw Error('Test server exited: '+err);return out.match(/URL=(https:\/\/\S+)/);});
  const url=new URL(line[1]);url.searchParams.set('v','019');
  sh("am start -a android.intent.action.VIEW -d '"+url.href+"' -p com.brave.browser");
  await sleep(1300);
  let xml=ui();const start=node(xml,'Activar micrófono');
  assert(start,'Cannot find microphone button');
  sh('input','tap',...start.map(String));active=true;
  // Site permissions may already be granted; only accept specific prompts for this site.
  for(let i=0;i<5;i++){
    await sleep(600);xml=ui();
    if(xml.includes('text="En directo"'))break;
    if(xml.includes('krestosa.github.io wants to use your microphone')||xml.includes('krestosa.github.io wants to access other devices on your local network')){
      const allow=node(xml,'Allow');if(allow)sh('input','tap',...allow.map(String));
    }else if(xml.includes('text="Activar micrófono"')&&/Permití (?:el )?acceso a la red local/.test(xml)){
      const retry=node(xml,'Activar micrófono');if(retry)sh('input','tap',...retry.map(String));
    }
  }
  assert(xml.includes('text="En directo"'),'Browser did not enter live state: '+(xml.match(/text="((?:Permití|Error|La PC|No se pudo|Conexión|Permiso)[^"]+)"/)||[])[1]);
  await sleep(6000);xml=ui();
  assert(xml.includes('text="En directo"'),'Phone disconnected');
  const observed=stats(xml);assert(observed,'No updated link diagnostics');console.log('Phone '+observed);console.log((xml.match(/text="(Transmitiendo a la PC\.[^"]*)"/)||[])[1]||'Capture route unavailable');
  server.stdin.write('\n');await until(()=>out.includes('PEERS='));
  const result=out.match(/PEERS=\d+ FRAMES=\d+ FILTERED=[\d.eE+-]+ ERRORS=\d+ RECEIVED=\d+ MISSING=\d+ LATE=\d+ UNDERRUNS=\d+ DROPPED=\d+ JITTER_MS=\d+ OUTPUT_MS=\d+ PLAYED=\d+ GAP_MAX_MS=\d+/);
  assert(result,'Missing server counters');console.log(result[0]);
  const counters=Object.fromEntries([...result[0].matchAll(/([A-Z_]+)=([\d.eE+-]+)/g)].map(m=>[m[1],Number(m[2])]));
  assert(counters.PEERS===1&&counters.ERRORS===0,'Invalid receiver');
  assert(counters.RECEIVED>=1000,'Insufficient received blocks');
  if(fast){assert(counters.JITTER_MS<=30,'Fast mode exceeded queue cap');assert(counters.PLAYED>0,'Fast mode did not play audio');}
  else{assert(counters.PLAYED>=counters.RECEIVED*0.95,'Too few blocks played');assert((counters.MISSING+counters.LATE)/counters.RECEIVED<0.03,'Excessive receiver losses');}
  assert(counters.UNDERRUNS===0&&counters.DROPPED===0,'Output discontinuity');
}finally{
  // Stop capture, including when the test fails. Do not store audio or pairing URL.
  if(active){try{const stop=node(ui(),'Detener micrófono');if(stop)sh('input','tap',...stop.map(String));}catch{}}
  if(server&&!server.killed){server.stdin.end();server.kill();}
}
