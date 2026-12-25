package com.karaoke.mic;
import android.content.Context;
import android.media.*;
import android.os.Process;
import android.os.Build;
import android.net.wifi.WifiManager;
import android.os.SystemClock;
import java.net.*;
import java.nio.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

final class MicSender implements Runnable {
    interface Listener {void update(String text,int level);void ended(String message);}
    private final Context context;
    private final String host;
    private final int port;
    private final SecretKeySpec key;
    private final Listener listener;
    private volatile boolean stop;
    private volatile AudioRecord active;
    private volatile DatagramSocket socket;
    private volatile long lastAck;
    private volatile long lastAuthenticatedAck=-1;
    private volatile int sent,acknowledged=-1;
    private final AckWindow sendTimes=new AckWindow();
    private volatile double rtt;
    private volatile float visualLevel;
    float visualLevel(){return visualLevel;}
    MicSender(Context context,String host,int port,byte[] secret,Listener listener){
        this.context=context.getApplicationContext();this.host=host;this.port=port;
        this.key=new SecretKeySpec(secret.clone(),"AES");this.listener=listener;
    }
    void stop(){
        stop=true;DatagramSocket s=socket;if(s!=null)s.close();
        AudioRecord r=active;if(r!=null)try{r.stop();}catch(Exception ignored){}
    }
    private byte[] crypt(Cipher c,int mode,byte[] challenge,int seq,byte[] data)throws Exception{
        byte[] nonce=ByteBuffer.allocate(12).put(challenge).putInt(seq).array();
        c.init(mode,key,new GCMParameterSpec(128,nonce));return c.doFinal(data);
    }
    private static byte[] magic(String s){return s.getBytes(StandardCharsets.US_ASCII);}
    private static boolean has(byte[] data,String s){return Arrays.equals(Arrays.copyOf(data,4),magic(s));}
    private static byte[] message(String tag,byte[] token,byte[] suffix){
        return ByteBuffer.allocate(4+token.length+suffix.length).put(magic(tag)).put(token).put(suffix).array();
    }
    private static void send(DatagramSocket s,byte[] data)throws Exception{s.send(new DatagramPacket(data,data.length));}
    private byte[] receive(DatagramSocket s)throws Exception{
        byte[] b=new byte[128];DatagramPacket p=new DatagramPacket(b,b.length);s.receive(p);return Arrays.copyOf(b,p.getLength());
    }
    private byte[] handshake(DatagramSocket s)throws Exception{
        // Generate the persistent key before starting the server's short handshake lease.
        java.security.KeyStore.PrivateKeyEntry entry=DeviceIdentity.prepare();
        if(stop)throw new java.io.IOException("Micrófono detenido");
        byte[] hello=new byte[8];new SecureRandom().nextBytes(hello);
        Cipher c=Cipher.getInstance("AES/GCM/NoPadding");byte[] challenge=null;
        s.setSoTimeout(400);
        // An old authenticated endpoint expires after 2 s; allow one retry window beyond that.
        for(int i=0;i<7&&!stop&&challenge==null;i++){
            send(s,message("KMH2",hello,new byte[0]));
            try{byte[] b=receive(s);if(b.length==20&&has(b,"KMC2")&&Arrays.equals(hello,Arrays.copyOfRange(b,4,12)))challenge=Arrays.copyOfRange(b,12,20);}
            catch(SocketTimeoutException ignored){}
        }
        if(challenge==null)throw new java.io.IOException("La PC no responde por UDP");
        android.content.SharedPreferences prefs=context.getSharedPreferences("identity",Context.MODE_PRIVATE);
        String id=prefs.getString("id",null);
        if(id==null){id=java.util.UUID.randomUUID().toString();if(!prefs.edit().putString("id",id).commit())throw new IllegalStateException("No se pudo guardar la identidad");}
        String name=(Build.MANUFACTURER+" "+Build.MODEL).trim();
        if(Build.MODEL.toLowerCase(java.util.Locale.ROOT).startsWith(Build.MANUFACTURER.toLowerCase(java.util.Locale.ROOT)))name=Build.MODEL;
        // Keep the signed name bounded by UTF-8 bytes, without splitting surrogate pairs.
        name=name.replaceAll("\\p{Cntrl}","").trim();
        if(name.isEmpty())name="Android";
        while(name.getBytes(StandardCharsets.UTF_8).length>64)name=name.substring(0,name.offsetByCodePoints(name.length(),-1));
        byte[] identity=DeviceIdentity.proof(entry,key.getEncoded(),hello,challenge,id,name);
        byte[] auth=message("KMA2",challenge,crypt(c,Cipher.ENCRYPT_MODE,challenge,-1,identity));
        for(int i=0;i<4&&!stop;i++){
            send(s,auth);
            try{byte[] b=receive(s);if(b.length==28&&has(b,"KMO2")&&Arrays.equals(challenge,Arrays.copyOfRange(b,4,12))&&crypt(c,Cipher.DECRYPT_MODE,challenge,-2,Arrays.copyOfRange(b,12,28)).length==0)return challenge;}
            catch(SocketTimeoutException|javax.crypto.AEADBadTagException ignored){}
        }
        throw new java.io.IOException("Emparejamiento no confirmado");
    }
    private void acks(DatagramSocket s,byte[] challenge){
        try{
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
            while(!stop&&socket==s&&!s.isClosed()){
                try{
                    byte[] b=receive(s);
                    if(b.length!=32||!has(b,"KMF2")||!Arrays.equals(challenge,Arrays.copyOfRange(b,4,12)))continue;
                    int seq=ByteBuffer.wrap(b,12,4).getInt();
                    if(seq<0||seq>=sent||seq<=acknowledged)continue;
                    if(crypt(c,Cipher.DECRYPT_MODE,challenge,seq|0x80000000,Arrays.copyOfRange(b,16,32)).length!=0)continue;
                    long age=sendTimes.age(seq,SystemClock.elapsedRealtimeNanos());
                    if(age<0||stop||socket!=s)continue;
                    double ms=age/1e6;rtt=rtt==0?ms:0.8*rtt+0.2*ms;
                    acknowledged=seq;lastAck=SystemClock.elapsedRealtime();lastAuthenticatedAck=lastAck;
                }catch(SocketTimeoutException ignored){}catch(javax.crypto.AEADBadTagException ignored){}
            }
        }catch(Exception ignored){}
    }
    private AudioRecord openCapture(AudioManager manager){
        boolean raw="true".equals(manager.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED));
        int[] sources={raw?MediaRecorder.AudioSource.UNPROCESSED:-1,MediaRecorder.AudioSource.VOICE_RECOGNITION,
            Build.VERSION.SDK_INT>=29?MediaRecorder.AudioSource.VOICE_PERFORMANCE:-1,MediaRecorder.AudioSource.MIC};
        for(int rate:new int[]{48000,44100}){
            int min=AudioRecord.getMinBufferSize(rate,AudioFormat.CHANNEL_IN_MONO,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0)continue;
            int small=2*((rate*3+999)/1000);
            for(int source:sources){
                if(source<0)continue;
                for(int bytes:new int[]{small,Math.max(small,min)}){
                    if(stop)return null;
                    AudioRecord candidate=null;boolean opened=false;
                    try{
                        candidate=new AudioRecord.Builder().setAudioSource(source)
                            .setAudioFormat(new AudioFormat.Builder().setSampleRate(rate).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_IN_MONO).build())
                            .setBufferSizeInBytes(bytes).build();
                        if(candidate.getState()!=AudioRecord.STATE_INITIALIZED||candidate.getSampleRate()!=rate)
                            throw new IllegalStateException("Unsupported capture format");
                        active=candidate;
                        if(stop)return null;
                        candidate.startRecording();
                        if(stop)return null;
                        if(candidate.getRecordingState()!=AudioRecord.RECORDSTATE_RECORDING)
                            throw new IllegalStateException("Capture did not start");
                        android.util.Log.i("KaraokeMic","CAPTURE source="+source+" rate="+rate+" buffer="+candidate.getBufferSizeInFrames()+" requested="+bytes);
                        opened=true;return candidate;
                    }catch(IllegalArgumentException|UnsupportedOperationException|IllegalStateException e){
                        android.util.Log.w("KaraokeMic","Capture unavailable: source="+source+" rate="+rate+" bytes="+bytes,e);
                    }finally{
                        if(!opened&&candidate!=null){
                            active=null;
                            try{candidate.stop();}catch(IllegalStateException ignored){}
                            candidate.release();
                        }
                    }
                    if(bytes>=min)break;
                }
            }
        }
        throw new IllegalStateException("No hay un modo de captura PCM compatible");
    }
    @Override public void run(){
        String failure=null;int retries=0;
        try{
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
            while(!stop){
                long previousAck=lastAuthenticatedAck;
                try{runAttempt();break;}
                catch(java.io.IOException e){
                    if(stop)break;
                    // A valid ACK in a new session resets the outage budget.
                    if(lastAuthenticatedAck>previousAck)retries=0;
                    if(!ReconnectPolicy.allows(lastAuthenticatedAck,SystemClock.elapsedRealtime(),retries)){
                        failure=e.getMessage()==null?"Conexión interrumpida":e.getMessage();break;
                    }
                    retries++;
                    listener.update("Reconectando… | Recuperando sesión "+retries+"/3",0);
                    SystemClock.sleep(350);
                }
            }
        }catch(Exception e){if(!stop)failure=e.getMessage()==null?"Conexión interrumpida":e.getMessage();}
        finally{stop=true;listener.ended(failure);}
    }
    private void runAttempt()throws Exception{
        AudioRecord record=null;Thread ackThread=null;
        sent=0;acknowledged=-1;rtt=0;visualLevel=0;
        sendTimes.reset();
        if(stop)return;
        WifiManager.WifiLock wifiLock=null;
        android.media.audiofx.AutomaticGainControl agc=null;
        boolean lowLatencyWifi=false;
        try{
            InetAddress address=InetAddress.getByName(host);
            if(!address.isSiteLocalAddress())throw new IllegalArgumentException("Solo LAN privada");
            DatagramSocket udp=new DatagramSocket();socket=udp;if(stop)return;udp.connect(address,port);
            udp.setSendBufferSize(8192);
            if(Build.VERSION.SDK_INT>=29){
                try{
                    WifiManager wifi=(WifiManager)context.getSystemService(Context.WIFI_SERVICE);
                    if(wifi!=null){
                        wifiLock=wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY,"KaraokeMic:live");
                        wifiLock.acquire();
                        lowLatencyWifi=wifiLock.isHeld();
                    }
                }catch(RuntimeException e){android.util.Log.w("KaraokeMic","Wi-Fi low latency unavailable",e);}
            }
            byte[] challenge=handshake(udp);
            if(stop)return;
            AudioManager manager=(AudioManager)context.getSystemService(Context.AUDIO_SERVICE);
            record=openCapture(manager);
            if(record==null||stop)return;
            if(record.getState()!=AudioRecord.STATE_INITIALIZED)throw new IllegalStateException("Micrófono no disponible");
            try{
                if(android.media.audiofx.AutomaticGainControl.isAvailable()){
                    agc=android.media.audiofx.AutomaticGainControl.create(record.getAudioSessionId());
                    if(agc!=null){agc.setEnabled(false);android.util.Log.i("KaraokeMic","AGC enabled="+agc.getEnabled());}
                }
            }catch(RuntimeException e){android.util.Log.w("KaraokeMic","AGC control unavailable");}
            int buffer=record.getBufferSizeInFrames();
            int rate=record.getSampleRate();
            int source=record.getAudioSource();
            CaptureBlock capture=new CaptureBlock(rate);
            if(record.getRecordingState()!=AudioRecord.RECORDSTATE_RECORDING)throw new IllegalStateException("No inició la captura");
            lastAck=SystemClock.elapsedRealtime();udp.setSoTimeout(250);
            ackThread=new Thread(()->acks(udp,challenge),"Karaoke UDP ack");ackThread.start();
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
            short[] frame=capture.samples;byte[] plain=new byte[frame.length*2];
            ByteBuffer pcm=ByteBuffer.wrap(plain).order(ByteOrder.LITTLE_ENDIAN);
            byte[] data=new byte[16+plain.length+16],nonce=new byte[12];
            ByteBuffer header=ByteBuffer.wrap(data);
            header.put(magic("KMD2")).put(challenge);
            ByteBuffer nonceBuffer=ByteBuffer.wrap(nonce);nonceBuffer.put(challenge);
            DatagramPacket packet=new DatagramPacket(data,data.length);
            int seq=0;long lastUI=0;double energy=0,visualEnergy=0;long count=0;int visualCount=0;
            AudioTimestamp stamp=new AudioTimestamp();
            long readFrames=0;long ageMin=Long.MAX_VALUE,ageMax=0,ageSum=0,ageCount=0;
            while(!stop&&seq<0x7ffffffe){
                int offset=capture.offset(),length=capture.length();
                while(offset<length&&!stop){
                    int n=record.read(capture.input,offset,length-offset,AudioRecord.READ_BLOCKING);
                    if(n<0)throw new IllegalStateException("Error de captura "+n);offset+=n;readFrames+=n;
                }
                if(stop)break;
                capture.finish();
                if(seq%16==0 && record.getTimestamp(stamp,AudioTimestamp.TIMEBASE_MONOTONIC)==AudioRecord.SUCCESS){
                    long age=System.nanoTime()-stamp.nanoTime-(readFrames-stamp.framePosition)*1000000000L/rate;
                    if(age>=0&&age<1000000000L){ageMin=Math.min(ageMin,age);ageMax=Math.max(ageMax,age);ageSum+=age;ageCount++;}
                }
                pcm.clear();double frameEnergy=0;
                for(short v:frame){pcm.putShort(v);double x=v/32768.0;frameEnergy+=x*x;}
                energy+=frameEnergy;count+=frame.length;visualEnergy+=frameEnergy;visualCount+=frame.length;
                if(visualCount>=960){visualLevel=(float)Math.max(0,Math.min(1,(20*Math.log10(Math.max(0.000001,Math.sqrt(visualEnergy/visualCount)))+60)/60));visualEnergy=0;visualCount=0;}
                nonceBuffer.putInt(8,seq);
                header.putInt(12,seq);
                c.init(Cipher.ENCRYPT_MODE,key,new GCMParameterSpec(128,nonce));
                if(c.doFinal(plain,0,plain.length,data,16)!=plain.length+16)throw new IllegalStateException("Tamaño de cifrado inválido");
                sendTimes.record(seq,SystemClock.elapsedRealtimeNanos());
                sent=seq+1;udp.send(packet);seq++;
                long now=SystemClock.elapsedRealtime();
                if(now-lastAck>5000)throw new java.io.IOException("Sin confirmación de la PC. Comprueba Wi-Fi o escanea otro QR.");
                if(now-lastUI>=1000){
                    int level=(int)Math.max(0,Math.min(100,(20*Math.log10(Math.max(0.000001,Math.sqrt(energy/Math.max(1,count))))+60)*100/60));
                    String status=(acknowledged>=0?"En directo":"Conectando…")+" | UDP | PCM 48 kHz | buffer Android "+String.format(java.util.Locale.US,"%.1f",buffer*1000.0/rate)+" ms | RTT "+String.format(java.util.Locale.US,"%.1f",rtt)+" ms | enviados "+seq+" | Wi-Fi LL "+(lowLatencyWifi?"activo":"no disponible")+" | paquete 3 ms | entrada "+rate+" Hz | fuente "+source+(ageCount==0?" | captura sin timestamp":String.format(java.util.Locale.US," | edad captura estimada %.2f/%.2f/%.2f ms (min/media/max)",ageMin/1e6,ageSum/(ageCount*1e6),ageMax/1e6));
                    android.util.Log.i("KaraokeMic",status);listener.update(status,level);
                    energy=0;count=0;lastUI=now;
                }
            }
        }finally{
            DatagramSocket s=socket;socket=null;if(s!=null)s.close();
            // Each resource is released independently even if an OEM audio effect fails.
            try{if(wifiLock!=null&&wifiLock.isHeld())wifiLock.release();}catch(RuntimeException e){android.util.Log.w("KaraokeMic","Wi-Fi lock release failed",e);}
            try{if(agc!=null)agc.release();}catch(RuntimeException e){android.util.Log.w("KaraokeMic","AGC release failed",e);}
            active=null;
            if(record!=null){
                try{record.stop();}catch(RuntimeException ignored){}
                try{record.release();}catch(RuntimeException e){android.util.Log.w("KaraokeMic","Capture release failed",e);}
            }
            if(ackThread!=null)try{
                ackThread.join(500);
                if(ackThread.isAlive())throw new IllegalStateException("No se pudo cerrar el receptor de confirmaciones");
            }catch(InterruptedException e){Thread.currentThread().interrupt();throw e;}
        }
    }
}