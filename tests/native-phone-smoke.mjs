import {spawn,execFileSync} from 'node:child_process';
import {resolve} from 'node:path';
import assert from 'node:assert/strict';
const exe=resolve(process.argv[2]),adb=process.argv[3];
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const sh=(...a)=>execFileSync(adb,['shell',...a],{encoding:'utf8',timeout:15000,windowsHide:true,stdio:['ignore','pipe','pipe']});
function ui(){sh('uiautomator','dump','/sdcard/karaoke-native-test.xml');try{return sh('cat','/sdcard/karaoke-native-test.xml');}finally{sh('rm','-f','/sdcard/karaoke-native-test.xml');}}
function node(xml,label){for(const n of xml.match(/<node\b[^>]*>/g)||[]){if(!n.includes('text="'+label+'"')&&!n.includes('content-desc="'+label+'"'))continue;const b=n.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/);if(b)return [(+b[1]+ +b[3])>>1,(+b[2]+ +b[4])>>1];}}
function tap(xml,label){const p=node(xml,label);if(!p)return false;sh('input','tap',...p.map(String));return true;}
let server,out='',err='',active=false;
async function until(fn,ms=10000){const end=Date.now()+ms;while(Date.now()<end){const v=fn();if(v)return v;await sleep(100);}throw Error('Timeout');}
try{
 server=spawn(exe,['--native-test-server',...process.argv.slice(4)],{windowsHide:true,stdio:['pipe','pipe','pipe']});server.stdout.on('data',b=>out+=b);server.stderr.on('data',b=>err+=b);
 const url=(await until(()=>{if(server.exitCode!==null)throw Error('Receiver exited: '+err);return out.match(/URL=(karaokemic:\/\/\S+)/);}))[1];
 sh("am start -a android.intent.action.VIEW -d '"+url+"' -n com.karaoke.mic/.MainActivity");
 await sleep(900);let xml=ui();assert(tap(xml,'Activar micrófono'),'No button on native app');active=true;
 await sleep(600);
 const permission=sh('dumpsys','package','com.karaoke.mic').match(/android.permission.RECORD_AUDIO: granted=(true|false)/)?.[1];
 if(permission!=='true'){
   xml=ui();assert(xml.includes('Karaoke'),'No app-specific microphone permission dialog');
   assert(tap(xml,'While using the app')||tap(xml,'Mientras se usa la app')||tap(xml,'Mientras usas la app')||tap(xml,'Allow')||tap(xml,'Solo esta vez'),'No permission button');
 }
 const pid=sh('pidof','com.karaoke.mic').trim();
 assert(pid,'Native app process missing');
 await sleep(6500);
 const logs=execFileSync(adb,['logcat','-d','--pid='+pid,'-s','KaraokeMic:I','*:S'],{encoding:'utf8',timeout:10000,windowsHide:true});
 const stats=logs.split(/\r?\n/).filter(line=>line.includes('En directo | UDP | PCM 48 kHz')).at(-1);
 assert(stats,'No confirmed native capture; check foreground app or UDP connectivity');console.log(stats.slice(stats.indexOf('En directo')));
 server.stdin.write('\n');await until(()=>out.includes('PEERS='));
 const exclusive=out.match(/EXCLUSIVE_OUTPUT=1 PERIOD_US=(\d+) ENDPOINT_LATENCY_US=(\d+) QUEUE_AFTER_US=(\d+) QUEUE_MAX_US=(\d+)/);
 if(process.argv.includes('--exclusive-output')){assert(exclusive&&Number(exclusive[1])<5000&&Number(exclusive[2])<5000&&Number(exclusive[4])<5000,'Exclusive output target not met');console.log(exclusive[0]);}
 const counters=out.match(/PEERS=\d+ RECEIVED=\d+ PLAYED=\d+ MISSING=\d+ LATE=\d+ UNDERRUNS=\d+ DROPPED=\d+ JITTER_MS=\d+ OUTPUT_MS=\d+ GAP_MAX_MS=\d+ ERRORS=\d+/);
 assert(counters,'Missing server counters');console.log(counters[0]);const c=Object.fromEntries([...counters[0].matchAll(/([A-Z_]+)=(\d+)/g)].map(m=>[m[1],Number(m[2])]));
 assert(c.PEERS===1&&c.RECEIVED>=800&&c.PLAYED>0&&c.ERRORS===0&&c.UNDERRUNS===0&&c.DROPPED===0,'Native UDP receiver failed');
}finally{
 if(active)try{sh('am','force-stop','com.karaoke.mic');}catch{}
 if(server&&!server.killed){server.stdin.end();server.kill();}
}
