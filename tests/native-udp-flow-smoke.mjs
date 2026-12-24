// Synthetic Android-wire sender. Real Windows render endpoint, silent gain.
import {spawn} from 'node:child_process';
import {createSocket} from 'node:dgram';
import {createCipheriv,createDecipheriv,randomBytes,randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import assert from 'node:assert/strict';
import {setTimeout as sleep} from 'node:timers/promises';

const child=spawn(resolve(process.argv[2]),['--native-test-server'],{windowsHide:true,stdio:['pipe','pipe','pipe']});
let out='',err='';
child.stdout.on('data',b=>out+=b);child.stderr.on('data',b=>err+=b);
const sock=createSocket('udp4'),messages=[];
sock.on('message',b=>messages.push(b));
sock.on('error',e=>{err+=e.message});
async function until(fn,timeout=6000){
  const deadline=performance.now()+timeout;
  while(performance.now()<deadline){const v=fn();if(v)return v;await sleep(5);}
  throw Error('Timeout: '+err);
}
const seqBytes=n=>{const b=Buffer.alloc(4);b.writeUInt32BE(n>>>0);return b;};
const nonce=(ch,n)=>Buffer.concat([ch,seqBytes(n)]);
let secret,challenge;
function seal(n,data){
  const c=createCipheriv('aes-256-gcm',secret,nonce(challenge,n));
  return Buffer.concat([c.update(data),c.final(),c.getAuthTag()]);
}
function open(n,data){
  const c=createDecipheriv('aes-256-gcm',secret,nonce(challenge,n));
  c.setAuthTag(data.subarray(-16));return Buffer.concat([c.update(data.subarray(0,-16)),c.final()]);
}
function take(prefix){const i=messages.findIndex(b=>b.subarray(0,4).toString()===prefix);return i<0?null:messages.splice(i,1)[0];}
try {
  const url=new URL((await until(()=>out.match(/URL=(karaokemic:\/\/\S+)/)))[1]);
  secret=Buffer.from(url.searchParams.get('key'),'hex');
  await new Promise((res,rej)=>{sock.once('error',rej);sock.connect(Number(url.searchParams.get('port')),url.searchParams.get('host'),res);});
  const hello=randomBytes(8);sock.send(Buffer.concat([Buffer.from('KMH2'),hello]));
  const reply=await until(()=>take('KMC2'));
  assert.equal(reply.length,20);assert(reply.subarray(4,12).equals(hello));challenge=reply.subarray(12,20);
  const identity=Buffer.from(JSON.stringify({id:randomUUID(),name:'QA synthetic Android'}));
  sock.send(Buffer.concat([Buffer.from('KMA2'),challenge,seal(0xffffffff,identity)]));
  const auth=await until(()=>take('KMO2'));
  assert(auth.subarray(4,12).equals(challenge));assert.equal(open(0xfffffffe,auth.subarray(12)).length,0);
  const pcm=Buffer.alloc(288),start=performance.now();
  let ack=-1;
  for(let seq=0;seq<1000;seq++){
    for(let i=0;i<144;i++)pcm.writeInt16LE(Math.round(1000*Math.sin((seq*144+i)*2*Math.PI*441/48000)),i*2);
    sock.send(Buffer.concat([Buffer.from('KMD2'),challenge,seqBytes(seq),seal(seq,pcm)]));
    const a=take('KMF2');
    if(a){assert(a.subarray(4,12).equals(challenge));const n=a.readUInt32BE(12);assert.equal(open(n|0x80000000,a.subarray(16)).length,0);ack=Math.max(ack,n);}
    await sleep(Math.max(0,start+(seq+1)*3-performance.now()));
  }
  assert(ack>800,'No recent authenticated acknowledgement');
  child.stdin.write('\n');await until(()=>out.includes('PEERS='));
  const result=out.match(/PEERS=\d+ RECEIVED=\d+ PLAYED=\d+ MISSING=\d+ LATE=\d+ UNDERRUNS=\d+ DROPPED=\d+ JITTER_MS=\d+ OUTPUT_MS=\d+ GAP_MAX_MS=\d+ ERRORS=\d+/);
  assert(result,'Missing counters');console.log(result[0]);
  const c=Object.fromEntries([...result[0].matchAll(/([A-Z_]+)=(\d+)/g)].map(m=>[m[1],Number(m[2])]));
  assert(c.PEERS===1&&c.RECEIVED>=2900&&c.PLAYED>2700&&c.ERRORS===0&&c.DROPPED===0&&c.UNDERRUNS===0,'UDP render regression');
  console.log('SYNTHETIC_ANDROID_WIRE_AUTH_ACK_RENDER=PASS');
}finally{
  sock.close();child.stdin.end();if(child.exitCode===null)child.kill();
}
