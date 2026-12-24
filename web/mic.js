'use strict';
const button=document.getElementById('start'),status=document.getElementById('status'),hint=document.getElementById('hint'),level=document.getElementById('level'),db=document.getElementById('db');
const params=new URLSearchParams(location.hash.slice(1)),key=params.get('key')||'',host=params.get('host')||'';
function validHost(h){const m=h.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3}):(\d{1,5})$/);if(!m)return false;const [a,b,c,d,p]=m.slice(1).map(Number);return [a,b,c,d].every(v=>v<=255)&&p>0&&p<=65535&&(a===10||(a===172&&b>=16&&b<=31)||(a===192&&b===168));}
const valid=validHost(host)&&/^[a-f0-9]{64}$/i.test(key);
const fromHex=s=>Uint8Array.from(s.match(/../g),x=>parseInt(x,16));
function nonce(challenge,seq){const n=new Uint8Array(12);n.set(challenge);new DataView(n.buffer).setUint32(8,seq);return n;}
let cryptoKey,challenge;
let ws,stream,ctx,node,source,muted,gen=0,active=false,lastMeter=0,lastAck=0,watch;
function reset(message){
  gen++;active=false;clearInterval(watch);watch=undefined;
  if(node){node.port.onmessage=null;node.disconnect();node=null;}
  if(source){source.disconnect();source=null;}
  if(muted){muted.disconnect();muted=null;}
  if(stream){stream.getTracks().forEach(t=>t.stop());stream=null;}
  if(ctx){ctx.close().catch(()=>{});ctx=null;}
  if(ws){ws.onclose=null;ws.onerror=null;ws.close();ws=null;}
  button.disabled=false;button.textContent='Activar micrófono';button.dataset.active='false';status.textContent='Sin conectar';
  level.style.width='0%';db.textContent='−60 dB';hint.textContent=message||'Micrófono detenido.';
}
function connected(socket){
  return new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>reject(Error('La PC no responde. Revisá el permiso de red local.')),15000);
    let authenticated=false;
    socket.onmessage=async e=>{
      try{
        if(!authenticated){
          if(typeof e.data!=='string'||!/^[a-f0-9]{16}$/i.test(e.data))throw Error('Respuesta inválida');
          challenge=fromHex(e.data);
          const auth=await crypto.subtle.encrypt({name:'AES-GCM',iv:nonce(challenge,0xffffffff)},cryptoKey,new Uint8Array(0));
          authenticated=true;socket.send(auth);return;
        }
        clearTimeout(timer);if(e.data==='ok')resolve();else reject(Error(String(e.data)));
      }catch(error){clearTimeout(timer);reject(error);}
    };
    socket.onerror=()=>{clearTimeout(timer);reject(Error('Permití acceso a la red local. Usá Chrome actualizado y la misma Wi-Fi.'));};
    socket.onclose=()=>{clearTimeout(timer);reject(Error('Conexión cerrada.'));};
  });
}
async function start(){
  if(active){reset();return;}
  if(!window.isSecureContext||!navigator.mediaDevices){hint.textContent='El navegador no confía en HTTPS. Abrí el enlace HTTPS de GitHub Pages.';return;}
  if(!valid){hint.textContent='Volvé a escanear el QR de conexión en la PC.';return;}
  if(!window.AudioContext||!window.AudioWorkletNode){hint.textContent='Este navegador no admite captura de audio moderna.';return;}
  const id=++gen;active=true;button.textContent='Cancelar';button.dataset.active='true';status.textContent='Conectando…';
  try{
    ctx=new AudioContext({sampleRate:48000,latencyHint:'interactive'});
    await ctx.resume();if(id!==gen)return;
    const input=await navigator.mediaDevices.getUserMedia({video:false,audio:{channelCount:1,echoCancellation:false,noiseSuppression:false,autoGainControl:false}});
    if(id!==gen){input.getTracks().forEach(t=>t.stop());return;}stream=input;
    await ctx.audioWorklet.addModule('./worklet.js');if(id!==gen)return;
    cryptoKey=await crypto.subtle.importKey('raw',fromHex(key),{name:'AES-GCM'},false,['encrypt']);if(id!==gen)return;
    const socket=new WebSocket('ws://'+host+'/audio');ws=socket;await connected(socket);if(id!==gen)return;
    socket.onmessage=e=>{if(e.data==='ack')lastAck=performance.now();};
    socket.onclose=()=>{if(id===gen)reset('Se cerró la conexión con la PC.');};
    socket.onerror=()=>{if(id===gen)reset('Error de red.');};
    source=ctx.createMediaStreamSource(stream);node=new AudioWorkletNode(ctx,'karaoke-capture',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[1]});muted=ctx.createGain();muted.gain.value=0;
    source.connect(node);node.connect(muted);muted.connect(ctx.destination);
    stream.getAudioTracks().forEach(t=>t.onended=()=>{if(id===gen)reset('El micrófono dejó de estar disponible.');});
    lastAck=performance.now();lastMeter=0;watch=setInterval(()=>{if(id===gen&&performance.now()-lastAck>5000)reset('La PC dejó de responder.');},1000);
    let encrypting=false;
    node.port.onmessage=async e=>{
      if(id!==gen||ws.readyState!==WebSocket.OPEN)return;
      const {seq,pcm}=e.data;
      if(!encrypting&&ws.bufferedAmount<3840&&seq<0xffffffff){
        encrypting=true;
        try{const plain=new ArrayBuffer(960),v=new DataView(plain);for(let i=0;i<480;i++)v.setInt16(i*2,pcm[i],true);
          const encrypted=await crypto.subtle.encrypt({name:'AES-GCM',iv:nonce(challenge,seq)},cryptoKey,plain);
          if(id===gen&&socket.readyState===WebSocket.OPEN){const buf=new Uint8Array(4+encrypted.byteLength);new DataView(buf.buffer).setUint32(0,seq);buf.set(new Uint8Array(encrypted),4);socket.send(buf);}
        }catch(error){if(id===gen)reset('Error de cifrado o conexión.');}finally{encrypting=false;}
      }
      const now=performance.now();if(now-lastMeter>50){let energy=0;for(const v of pcm)energy+=(v/32768)**2;const d=Math.max(-60,20*Math.log10(Math.max(1e-6,Math.sqrt(energy/pcm.length))));level.style.width=((d+60)/60*100).toFixed(1)+'%';db.textContent=d.toFixed(0)+' dB';lastMeter=now;}
    };
    status.textContent='En directo';button.textContent='Detener micrófono';hint.textContent='Transmitiendo a la PC. Mantené esta página abierta.';
  }catch(e){if(id===gen)reset(e.name==='NotAllowedError'?'Permiso de micrófono denegado.':e.message||'No se pudo activar el micrófono.');}
}
button.addEventListener('click',start);addEventListener('pagehide',()=>reset());document.addEventListener('visibilitychange',()=>{if(document.hidden&&active)reset('Micrófono detenido al salir de la página.');});
if(!window.isSecureContext||!navigator.mediaDevices){button.disabled=true;hint.textContent='Abrí la página HTTPS de Karaoke.';}
else if(!valid){button.disabled=true;hint.textContent='Escaneá el QR de conexión de Karaoke.';}
