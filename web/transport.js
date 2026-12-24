'use strict';
const fromHex=s=>Uint8Array.from(s.match(/../g),x=>parseInt(x,16));
function nonce(challenge,seq){const n=new Uint8Array(12);n.set(challenge);new DataView(n.buffer).setUint32(8,seq);return n;}
let socket,port,closed=false,lastAck=0,watch,chain=Promise.resolve();
let sent=new Map(),rtt=0,sentCount=0,creditDrops=0,queueDrops=0,socketDrops=0,previousSeq=-1,cryptoMax=0,lastMeter=0;
function finish(message){
  if(closed)return;closed=true;clearInterval(watch);if(port)port.close();
  if(socket){socket.onclose=null;socket.onerror=null;socket.close();}
  postMessage({type:'error',message});
}
onmessage=async({data})=>{
  if(data.type==='stop'){finish('Micrófono detenido.');return;}
  if(data.type!=='connect')return;
  try{
    port=data.port;
    const key=await crypto.subtle.importKey('raw',fromHex(data.key),{name:'AES-GCM'},false,['encrypt']);
    socket=new WebSocket('ws://'+data.host+'/audio');
    const challenge=await new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>reject(Error('La PC no responde.')),6000);let n;
      socket.onmessage=async e=>{try{
        if(!n){if(typeof e.data!=='string'||!/^[a-f0-9]{16}$/i.test(e.data))throw Error('Respuesta inválida');n=fromHex(e.data);socket.send(await crypto.subtle.encrypt({name:'AES-GCM',iv:nonce(n,0xffffffff)},key,new Uint8Array(0)));}
        else{clearTimeout(timer);if(e.data==='ok')resolve(n);else reject(Error(String(e.data)));}
      }catch(err){clearTimeout(timer);reject(err);}};
      socket.onerror=()=>{clearTimeout(timer);reject(Error('Permití el acceso a la red local.'));};
      socket.onclose=()=>{clearTimeout(timer);reject(Error('Conexión cerrada.'));};
    });
    if(closed)return;
    lastAck=performance.now();
    socket.onmessage=e=>{
      if(typeof e.data!=='string')return;
      if(e.data==='ack'||e.data.startsWith('ack:'))lastAck=performance.now();
      if(e.data.startsWith('ack:')){
        const [,seq,jitter,output,missing,received,late]=e.data.split(':').map((v,i)=>i===0?v:Number(v));
        const t=sent.get(seq);
        if(t!==undefined){const v=performance.now()-t;rtt=rtt?0.8*rtt+0.2*v:v;}
        for(const n of sent.keys())if(n<=seq)sent.delete(n);
        postMessage({type:'stats',text:'RTT '+Math.round(rtt)+' ms · búfer PC '+(jitter+output)+' ms · enviados '+sentCount+' · descartes móvil '+(creditDrops+queueDrops+socketDrops)+' (crédito '+creditDrops+', cola '+queueDrops+', socket '+socketDrops+') · PC '+(missing+late)+' · cifrado '+Math.round(cryptoMax)+' ms'});
      }
    };
    socket.onclose=()=>finish('Se cerró la conexión con la PC.');
    socket.onerror=()=>finish('Error de conexión.');
    watch=setInterval(()=>{if(performance.now()-lastAck>5000)finish('La PC dejó de responder.');},1000);
    port.onmessage=({data:{seq,pcm}})=>{
      const queued=performance.now();
      if(previousSeq>=0&&seq>previousSeq+1)creditDrops+=seq-previousSeq-1;
      previousSeq=seq;
      chain=chain.then(async()=>{
        if(closed||socket.readyState!==WebSocket.OPEN)return;
        if(performance.now()-queued>15){queueDrops++;return;}
        if(socket.bufferedAmount>3*(pcm.byteLength+20)||seq>=0x7fffffff){socketDrops++;return;}
        // WebAudio passes signed PCM on a dedicated port. Windows and Android are little-endian.
        const bytes=new ArrayBuffer(pcm.byteLength),v=new DataView(bytes);
        for(let i=0;i<pcm.length;i++)v.setInt16(i*2,pcm[i],true);
        const begin=performance.now();
        const encrypted=await crypto.subtle.encrypt({name:'AES-GCM',iv:nonce(challenge,seq)},key,bytes);
        cryptoMax=Math.max(cryptoMax,performance.now()-begin);
        if(closed||socket.readyState!==WebSocket.OPEN)return;
        if(performance.now()-queued>20){queueDrops++;return;}
        if(socket.bufferedAmount>3*(pcm.byteLength+20)){socketDrops++;return;}
        const buf=new Uint8Array(4+encrypted.byteLength);new DataView(buf.buffer).setUint32(0,seq);buf.set(new Uint8Array(encrypted),4);
        sent.set(seq,performance.now());while(sent.size>100)sent.delete(sent.keys().next().value);
        socket.send(buf);sentCount++;
        if(performance.now()-lastMeter>=100){let energy=0;for(const x of pcm)energy+=(x/32768)**2;postMessage({type:'meter',db:Math.max(-60,20*Math.log10(Math.max(1e-6,Math.sqrt(energy/pcm.length))))});lastMeter=performance.now();}
      }).catch(()=>finish('Error de cifrado o conexión.')).finally(()=>{if(!closed)port.postMessage('credit');});
    };
    port.start();postMessage({type:'ready'});
  }catch(e){finish(e.message||'Error de conexión.');}
};
