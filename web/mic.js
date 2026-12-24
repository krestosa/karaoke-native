'use strict';
const button=document.getElementById('start'),status=document.getElementById('status'),hint=document.getElementById('hint'),level=document.getElementById('level'),db=document.getElementById('db');
const key=location.hash.slice(1);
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
    const timer=setTimeout(()=>reject(Error('La PC no responde.')),5000);
    socket.onopen=()=>socket.send(key);
    socket.onmessage=e=>{if(e.data==='ok'){clearTimeout(timer);resolve();}else if(typeof e.data==='string'){clearTimeout(timer);reject(Error(e.data));}};
    socket.onerror=()=>{clearTimeout(timer);reject(Error('No se pudo conectar con la PC.'));};
    socket.onclose=()=>{clearTimeout(timer);reject(Error('Conexión cerrada.'));};
  });
}
async function start(){
  if(active){reset();return;}
  if(!window.isSecureContext||!navigator.mediaDevices){hint.textContent='El navegador no confía en HTTPS. Configurá el certificado local primero.';return;}
  if(!/^[a-f0-9]{64}$/i.test(key)){hint.textContent='Volvé a escanear el QR de conexión en la PC.';return;}
  if(!window.AudioContext||!window.AudioWorkletNode){hint.textContent='Este navegador no admite captura de audio moderna.';return;}
  const id=++gen;active=true;button.textContent='Cancelar';button.dataset.active='true';status.textContent='Conectando…';
  try{
    ctx=new AudioContext({sampleRate:48000,latencyHint:'interactive'});
    await ctx.resume();if(id!==gen)return;
    const input=await navigator.mediaDevices.getUserMedia({video:false,audio:{channelCount:1,echoCancellation:false,noiseSuppression:false,autoGainControl:false}});
    if(id!==gen){input.getTracks().forEach(t=>t.stop());return;}stream=input;
    await ctx.audioWorklet.addModule('/worklet.js');if(id!==gen)return;
    const socket=new WebSocket('wss://'+location.host+'/audio');ws=socket;await connected(socket);if(id!==gen)return;
    socket.onmessage=e=>{if(e.data==='ack')lastAck=performance.now();};
    socket.onclose=()=>{if(id===gen)reset('Se cerró la conexión con la PC.');};
    socket.onerror=()=>{if(id===gen)reset('Error de red.');};
    source=ctx.createMediaStreamSource(stream);node=new AudioWorkletNode(ctx,'karaoke-capture',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[1]});muted=ctx.createGain();muted.gain.value=0;
    source.connect(node);node.connect(muted);muted.connect(ctx.destination);
    stream.getAudioTracks().forEach(t=>t.onended=()=>{if(id===gen)reset('El micrófono dejó de estar disponible.');});
    lastAck=performance.now();lastMeter=0;watch=setInterval(()=>{if(id===gen&&performance.now()-lastAck>5000)reset('La PC dejó de responder.');},1000);
    node.port.onmessage=e=>{
      if(id!==gen||ws.readyState!==WebSocket.OPEN)return;
      const {seq,pcm}=e.data;
      if(ws.bufferedAmount<3840){const buf=new ArrayBuffer(964),v=new DataView(buf);v.setUint32(0,seq);for(let i=0;i<480;i++)v.setInt16(4+i*2,pcm[i],true);ws.send(buf);}
      const now=performance.now();if(now-lastMeter>50){let energy=0;for(const v of pcm)energy+=(v/32768)**2;const d=Math.max(-60,20*Math.log10(Math.max(1e-6,Math.sqrt(energy/pcm.length))));level.style.width=((d+60)/60*100).toFixed(1)+'%';db.textContent=d.toFixed(0)+' dB';lastMeter=now;}
    };
    status.textContent='En directo';button.textContent='Detener micrófono';hint.textContent='Transmitiendo a la PC. Mantené esta página abierta.';
  }catch(e){if(id===gen)reset(e.name==='NotAllowedError'?'Permiso de micrófono denegado.':e.message||'No se pudo activar el micrófono.');}
}
button.addEventListener('click',start);addEventListener('pagehide',()=>reset());document.addEventListener('visibilitychange',()=>{if(document.hidden&&active)reset('Micrófono detenido al salir de la página.');});
if(!window.isSecureContext||!navigator.mediaDevices){button.disabled=true;hint.textContent='HTTPS no confiable. Configurá el certificado local.';}
else if(!/^[a-f0-9]{64}$/i.test(key)){button.disabled=true;hint.textContent='Escaneá el QR de conexión de Karaoke.';}
