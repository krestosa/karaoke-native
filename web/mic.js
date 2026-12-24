'use strict';
const button=document.getElementById('start'),status=document.getElementById('status'),hint=document.getElementById('hint'),level=document.getElementById('level'),db=document.getElementById('db'),stats=document.getElementById('stats');
const params=new URLSearchParams(location.hash.slice(1)),key=params.get('key')||'',host=params.get('host')||'';
function validHost(h){const m=h.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3}):(\d{1,5})$/);if(!m)return false;const [a,b,c,d,p]=m.slice(1).map(Number);return [a,b,c,d].every(v=>v<=255)&&p>0&&p<=65535&&(a===10||(a===172&&b>=16&&b<=31)||(a===192&&b===168));}
const valid=validHost(host)&&/^[a-f0-9]{64}$/i.test(key);
let probe,worker,stream,ctx,node,source,muted,gen=0,active=false;
function reset(message){
  gen++;active=false;
  if(worker){worker.terminate();worker=null;}
  if(probe){probe.close();probe=null;}
  if(node){node.disconnect();node=null;}if(source){source.disconnect();source=null;}if(muted){muted.disconnect();muted=null;}
  if(stream){stream.getTracks().forEach(t=>t.stop());stream=null;}
  if(ctx){ctx.close().catch(()=>{});ctx=null;}
  button.disabled=false;button.textContent='Activar micrófono';button.dataset.active='false';status.textContent='Sin conectar';
  stats.textContent='PCM 48 kHz · Sin compresión';level.style.width='0%';db.textContent='−60 dB';hint.textContent=message||'Micrófono detenido.';
}
// Initiate the permission-gated request from the document, not a background worker.
function authorize(){
  return new Promise((resolve,reject)=>{
    const s=new WebSocket('ws://'+host+'/audio');probe=s;
    const timer=setTimeout(()=>{s.close();reject(Error('La PC no responde. Revisá la red local.'));},15000);
    s.onmessage=()=>{clearTimeout(timer);s.onclose=null;s.onerror=null;s.close();if(probe===s)probe=null;resolve();};
    s.onerror=()=>{clearTimeout(timer);reject(Error('Permití el acceso a la red local y volvé a activar.'));};
    s.onclose=()=>{clearTimeout(timer);reject(Error('Conexión cerrada.'));};
  });
}
async function start(){
  if(active){reset();return;}
  if(!window.isSecureContext||!navigator.mediaDevices){hint.textContent='Abrí la página HTTPS de Karaoke.';return;}
  if(!valid){hint.textContent='Volvé a escanear el QR de conexión en la PC.';return;}
  if(!window.AudioContext||!window.AudioWorkletNode||!window.Worker){hint.textContent='Este navegador no admite captura de audio moderna.';return;}
  const id=++gen;active=true;button.textContent='Cancelar';button.dataset.active='true';status.textContent='Conectando…';
  try{
    // No local speaker playback: avoid scheduling capture on the physical output sink.
    try{ctx=new AudioContext({sampleRate:48000,latencyHint:0.001,sinkId:{type:'none'}});}
    catch{ctx=new AudioContext({sampleRate:48000,latencyHint:'interactive'});}
    await ctx.resume();if(id!==gen)return;
    const input=await navigator.mediaDevices.getUserMedia({video:false,audio:{channelCount:{ideal:1},sampleRate:{ideal:48000},latency:{ideal:0.001},echoCancellation:false,noiseSuppression:false,autoGainControl:false}});
    if(id!==gen){input.getTracks().forEach(t=>t.stop());return;}stream=input;
    await authorize();if(id!==gen)return;
    await ctx.audioWorklet.addModule('./worklet.js?v=019');if(id!==gen)return;
    source=ctx.createMediaStreamSource(stream);node=new AudioWorkletNode(ctx,'karaoke-capture',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[1],processorOptions:{frame:params.get('frame')==='240'?240:480}});
    muted=ctx.createGain();muted.gain.value=0;
    const channel=new MessageChannel();
    node.port.postMessage({type:'transport',port:channel.port1},[channel.port1]);
    worker=new Worker('./transport.js?v=019');
    const current=worker;
    current.onerror=()=>{if(id===gen)reset('No se pudo iniciar el transporte de audio.');};
    current.onmessage=({data})=>{
      if(id!==gen)return;
      if(data.type==='ready'){
        source.connect(node);node.connect(muted);muted.connect(ctx.destination);
        status.textContent='En directo';button.textContent='Detener micrófono';hint.textContent='Transmitiendo a la PC. '+(typeof ctx.sinkId==='object'?'Salida local silenciosa. ':'')+'Mantené esta página abierta.';
      }else if(data.type==='meter'){const d=data.db;level.style.width=((d+60)/60*100).toFixed(1)+'%';db.textContent=d.toFixed(0)+' dB';}
      else if(data.type==='stats')stats.textContent=data.text;
      else if(data.type==='error')reset(data.message);
    };
    current.postMessage({type:'connect',host,key,port:channel.port2},[channel.port2]);
    stream.getAudioTracks().forEach(t=>t.onended=()=>{if(id===gen)reset('El micrófono dejó de estar disponible.');});
  }catch(e){if(id===gen)reset(e.name==='NotAllowedError'?'Permiso de micrófono denegado.':e.message||'No se pudo activar el micrófono.');}
}
button.addEventListener('click',start);addEventListener('pagehide',()=>reset());document.addEventListener('visibilitychange',()=>{if(document.hidden&&active)reset('Micrófono detenido al salir de la página.');});
if(!window.isSecureContext||!navigator.mediaDevices){button.disabled=true;hint.textContent='Abrí la página HTTPS de Karaoke.';}
else if(!valid){button.disabled=true;hint.textContent='Escaneá el QR de conexión de Karaoke.';}
