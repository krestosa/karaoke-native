package com.karaoke.mic;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.os.*;

public final class CaptureService extends Service {
    static CaptureService current;
    static Runnable observer;
    static String lastEnd;
    static final String STOP="com.karaoke.mic.STOP_CAPTURE";
    private static final String CHANNEL="karaoke_capture";
    private static final int NOTIFICATION=7;
    private final Handler main=new Handler(Looper.getMainLooper());
    MicSender sender;
    MediaClient media;
    MediaClient.Track track;
    String host,status="Conectando…";
    int port;
    byte[] secret;
    private PowerManager.WakeLock wake;
    private boolean stopping,finished;
    private Thread captureThread;
    static void changed(){if(observer!=null)observer.run();}
    @Override public IBinder onBind(Intent intent){return null;}
    @Override public int onStartCommand(Intent intent,int flags,int id){
        if(intent==null||STOP.equals(intent.getAction())){end(null);return START_NOT_STICKY;}
        if(sender!=null||stopping)return START_NOT_STICKY;
        try{
            host=intent.getStringExtra("host");port=intent.getIntExtra("port",0);secret=intent.getByteArrayExtra("key");
            if(host==null||secret==null||secret.length!=32||port<=0||port>65535)throw new IllegalArgumentException("Emparejamiento inválido");
            NotificationManager nm=getSystemService(NotificationManager.class);
            nm.createNotificationChannel(new NotificationChannel(CHANNEL,"Micrófono Karaoke",NotificationManager.IMPORTANCE_LOW));
            if(Build.VERSION.SDK_INT>=30)startForeground(NOTIFICATION,notification(),ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
            else startForeground(NOTIFICATION,notification());
            PowerManager power=getSystemService(PowerManager.class);
            wake=power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Karaoke:microphone");
            wake.setReferenceCounted(false);wake.acquire();
            current=this;lastEnd=null;
            sender=new MicSender(this,host,port,secret,new MicSender.Listener(){
                public void update(String text,int level){main.post(()->{if(current==CaptureService.this&&!stopping){boolean changedPhase=!status.split(" \\| ",2)[0].equals(text.split(" \\| ",2)[0]);status=text;if(changedPhase)getSystemService(NotificationManager.class).notify(NOTIFICATION,notification());changed();}});}
                public void ended(String error){main.post(()->{if(!finished){if(!stopping){stopping=true;lastEnd=error==null?"Micrófono detenido":error;}finishCapture();}});}
            });
            media=new MediaClient(host,port,secret,t->main.post(()->{if(current==this&&!stopping){track=t;getSystemService(NotificationManager.class).notify(NOTIFICATION,notification());changed();}}));
            captureThread=new Thread(sender,"Karaoke capture");captureThread.start();changed();
        }catch(Exception e){end(e.getMessage()==null?"No se pudo iniciar la captura":e.getMessage());}
        return START_NOT_STICKY;
    }
    private Notification notification(){
        PendingIntent open=PendingIntent.getActivity(this,1,new Intent(this,MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE|PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stop=PendingIntent.getService(this,2,new Intent(this,CaptureService.class).setAction(STOP),PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder b=new Notification.Builder(this,CHANNEL).setSmallIcon(R.drawable.ic_mic)
            .setContentTitle(status.startsWith("En directo")?"Karaoke · Micrófono activo":status.startsWith("Reconectando")?"Karaoke · Reconectando":stopping?"Karaoke · Deteniendo":"Karaoke · Conectando")
            .setContentText(stopping?"Liberando el micrófono":!status.startsWith("En directo")?"Esperando confirmación de la PC":track==null?"Transmitiendo a la PC":track.title+(track.artist.isEmpty()?"":" · "+track.artist))
            .setCategory(Notification.CATEGORY_SERVICE).setVisibility(Notification.VISIBILITY_PRIVATE).setOngoing(true)
            .setContentIntent(open).addAction(new Notification.Action.Builder(null,"Detener",stop).build());
        if(track!=null&&track.art!=null)b.setLargeIcon(track.art);
        return b.build();
    }
    void end(String error){
        if(stopping)return;stopping=true;lastEnd=error==null?"Micrófono detenido":error;
        if(media!=null){media.stop();media=null;}
        if(sender!=null)sender.stop();
        // Keep the active-service guard until the capture worker finishes its cleanup.
        if(captureThread!=null&&captureThread.isAlive()){
            status="Deteniendo…";getSystemService(NotificationManager.class).notify(NOTIFICATION,notification());changed();return;
        }
        finishCapture();
    }
    private void finishCapture(){
        if(finished)return;finished=true;
        if(media!=null){media.stop();media=null;}
        if(wake!=null&&wake.isHeld())wake.release();
        if(current==this)current=null;
        stopForeground(STOP_FOREGROUND_REMOVE);changed();stopSelf();
    }
    @Override public void onDestroy(){
        if(!finished){end(null);finishCapture();}
        super.onDestroy();
    }
}
