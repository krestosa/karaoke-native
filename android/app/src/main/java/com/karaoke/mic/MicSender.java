package com.karaoke.mic;

import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.Process;
import android.os.SystemClock;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.SocketTimeoutException;
import java.security.SecureRandom;
import java.util.concurrent.atomic.AtomicBoolean;

final class MicSender implements Runnable {
    interface Listener {void update(float rms,boolean confirmed);void ended(String message);}
    private final String host;
    private final int port;
    private final byte[] key;
    private final Listener listener;
    private final AtomicBoolean stop=new AtomicBoolean();
    private volatile AudioRecord active;
    private volatile DatagramSocket socket;
    MicSender(String host,int port,byte[] key,Listener listener){
        this.host=host;this.port=port;this.key=key.clone();this.listener=listener;
    }
    void stop(){
        stop.set(true);
        DatagramSocket s=socket;if(s!=null)s.close();
        AudioRecord r=active;if(r!=null)try{r.stop();}catch(Exception ignored){}
    }
    @Override public void run(){
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
        AudioRecord record=null;String failure=null;
        try {
            InetAddress address=InetAddress.getByName(host);
            if(!address.isSiteLocalAddress())throw new IllegalArgumentException("Solo red local");
            int rate=0;
            for(int candidate:new int[]{48000,44100,32000,16000}){
                int min=AudioRecord.getMinBufferSize(candidate,AudioFormat.CHANNEL_IN_MONO,AudioFormat.ENCODING_PCM_16BIT);
                if(min<=0)continue;
                AudioRecord test=null;
                try{
                    test=new AudioRecord(MediaRecorder.AudioSource.MIC,candidate,AudioFormat.CHANNEL_IN_MONO,AudioFormat.ENCODING_PCM_16BIT,Math.max(min,candidate/100*2*4));
                    if(test.getState()==AudioRecord.STATE_INITIALIZED){record=test;rate=candidate;break;}
                }catch(Exception ignored){}
                if(test!=null)test.release();
            }
            if(record==null)throw new IllegalStateException("Micrófono no disponible");
            if(stop.get())return;
            byte[] session=new byte[8];new SecureRandom().nextBytes(session);
            Protocol protocol=new Protocol(key,session);
            DatagramSocket udp=new DatagramSocket();socket=udp;
            udp.connect(address,port);udp.setSoTimeout(1);
            active=record;record.startRecording();
            short[] frame=new short[rate/100];
            byte[] ack=new byte[64];int seq=0;int confirmedSeq=-1;
            long lastAck=SystemClock.elapsedRealtime(),lastUI=0,start=lastAck;
            while(!stop.get()&&seq<Integer.MAX_VALUE){
                int offset=0;
                while(offset<frame.length&&!stop.get()){
                    int n=record.read(frame,offset,frame.length-offset);
                    if(n<0)throw new IllegalStateException("Error de captura");
                    if(n==0)continue;offset+=n;
                }
                if(stop.get())break;
                byte[] data=protocol.encode(seq,rate,frame);
                udp.send(new DatagramPacket(data,data.length));seq++;
                for(int i=0;i<4;i++){
                    try{
                        DatagramPacket reply=new DatagramPacket(ack,ack.length);udp.receive(reply);
                        int received=protocol.verifyAck(ack,reply.getLength(),rate);
                        if(received>confirmedSeq&&received<seq){confirmedSeq=received;lastAck=SystemClock.elapsedRealtime();}
                    }catch(SocketTimeoutException ignored){break;}
                }
                long now=SystemClock.elapsedRealtime();
                if(now-lastAck>5000)throw new IllegalStateException("La PC no responde. Verificá la red y volvé a escanear el QR.");
                if(now-lastUI>=50){
                    double energy=0;for(short sample:frame){double v=sample/32768.0;energy+=v*v;}
                    listener.update((float)Math.sqrt(energy/frame.length),confirmedSeq>=0&&now-lastAck<1000);lastUI=now;
                }
            }
        }catch(Exception e){if(!stop.get())failure=e.getMessage()==null?"Conexión interrumpida":e.getMessage();}
        finally {
            active=null;DatagramSocket s=socket;if(s!=null)s.close();socket=null;
            if(record!=null){try{record.stop();}catch(Exception ignored){}record.release();}
            listener.ended(failure);
        }
    }
}
