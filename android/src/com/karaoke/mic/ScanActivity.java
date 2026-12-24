package com.karaoke.mic;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.*;
import android.hardware.Camera;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.*;
import android.widget.*;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

@SuppressWarnings("deprecation")
public final class ScanActivity extends Activity implements SurfaceHolder.Callback {
    private Camera camera;
    private SurfaceView surface;
    private FrameLayout stage,preview;
    private boolean ready,granted,resumed,finished,autoFocus;
    private int previewW,previewH;
    private long last,lastFocus;
    private final AtomicBoolean busy=new AtomicBoolean();
    private final ExecutorService decoder=Executors.newSingleThreadExecutor();
    private TextView status;
    @Override public void onCreate(Bundle saved){
        super.onCreate(saved);
        Ui ui=new Ui(this);
        LinearLayout box=new LinearLayout(this);box.setOrientation(LinearLayout.VERTICAL);box.setBackgroundColor(ui.bg);
        UiInsets.apply(this,box,20,14,20,20,ui.dark);
        status=ui.text("Alinea el QR de Karaoke dentro del recuadro",18,ui.fg);status.setPadding(0,0,0,ui.dp(16));box.addView(status);
        stage=new FrameLayout(this);stage.setBackgroundColor(Color.BLACK);
        preview=new FrameLayout(this);stage.addView(preview,new FrameLayout.LayoutParams(-1,-1,Gravity.CENTER));
        surface=new SurfaceView(this);preview.addView(surface,new FrameLayout.LayoutParams(-1,-1));
        View guide=new View(this){
            final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
            @Override protected void onDraw(Canvas c){
                float s=Math.min(getWidth(),getHeight())*.78f,x=(getWidth()-s)/2,y=(getHeight()-s)/2,n=s*.12f;
                paint.setColor(Color.WHITE);paint.setStrokeWidth(ui.dp(2));paint.setStrokeCap(Paint.Cap.ROUND);
                for(int i=0;i<4;i++){float a=x+(i%2==0?0:s),b=y+(i<2?0:s);c.drawLine(a,b,a+(i%2==0?n:-n),b,paint);c.drawLine(a,b,a,b+(i<2?n:-n),paint);}
            }
        };
        guide.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);preview.addView(guide,new FrameLayout.LayoutParams(-1,-1));
        stage.addOnLayoutChangeListener((v,l,t,r,b,ol,ot,or,ob)->fit());
        box.addView(stage,new LinearLayout.LayoutParams(-1,0,1));
        Button close=new Button(this);close.setText("Cancelar");close.setAllCaps(false);close.setTextColor(ui.fg);close.setBackground(ui.ripple(ui.neutral,12));close.setOnClickListener(v->finish());
        LinearLayout.LayoutParams closeLp=new LinearLayout.LayoutParams(-1,ui.dp(52));closeLp.topMargin=ui.dp(16);box.addView(close,closeLp);setContentView(box);
        surface.getHolder().addCallback(this);
        granted=checkSelfPermission(Manifest.permission.CAMERA)==PackageManager.PERMISSION_GRANTED;
        if(!granted)requestPermissions(new String[]{Manifest.permission.CAMERA},3);
    }
    private void fit(){
        if(previewW<=0||previewH<=0||stage.getWidth()<=0||stage.getHeight()<=0)return;
        double scale=Math.min((double)stage.getWidth()/previewW,(double)stage.getHeight()/previewH);
        int w=Math.max(1,(int)Math.round(previewW*scale)),h=Math.max(1,(int)Math.round(previewH*scale));
        FrameLayout.LayoutParams lp=(FrameLayout.LayoutParams)preview.getLayoutParams();
        if(lp.width!=w||lp.height!=h){lp.width=w;lp.height=h;preview.setLayoutParams(lp);}
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] r){super.onRequestPermissionsResult(code,p,r);if(code!=3)return;granted=r.length>0&&r[0]==PackageManager.PERMISSION_GRANTED;if(granted)open();else finish();}
    @Override public void surfaceCreated(SurfaceHolder holder){ready=true;open();}
    @Override public void surfaceChanged(SurfaceHolder holder,int f,int w,int h){}
    @Override public void surfaceDestroyed(SurfaceHolder holder){ready=false;release();}
    @Override protected void onPause(){resumed=false;release();super.onPause();}
    @Override protected void onResume(){super.onResume();resumed=true;open();}
    @Override protected void onDestroy(){release();decoder.shutdownNow();super.onDestroy();}
    private static int rearCamera(){
        Camera.CameraInfo info=new Camera.CameraInfo();
        for(int i=0;i<Camera.getNumberOfCameras();i++){Camera.getCameraInfo(i,info);if(info.facing==Camera.CameraInfo.CAMERA_FACING_BACK)return i;}
        return 0;
    }
    private void open(){
        if(!resumed||!granted||!ready||camera!=null||finished)return;
        try{
            int id=rearCamera();camera=Camera.open(id);
            Camera.CameraInfo info=new Camera.CameraInfo();Camera.getCameraInfo(id,info);
            Camera.Parameters p=camera.getParameters();
            Camera.Size selected=null,fallback=null;
            List<Camera.Size> sizes=p.getSupportedPreviewSizes();
            if(sizes!=null)for(Camera.Size s:sizes){
                int area=s.width*s.height;
                if(Math.min(s.width,s.height)>=720&&area>=921600&&area<=2073600&&(selected==null||area<selected.width*selected.height))selected=s;
                if(area<=2073600&&(fallback==null||area>fallback.width*fallback.height))fallback=s;
            }
            if(selected==null)selected=fallback;
            if(selected!=null)p.setPreviewSize(selected.width,selected.height);
            List<String> focus=p.getSupportedFocusModes();autoFocus=false;
            if(focus!=null){
                if(focus.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
                else if(focus.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO))p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO);
                else if(focus.contains(Camera.Parameters.FOCUS_MODE_AUTO)){p.setFocusMode(Camera.Parameters.FOCUS_MODE_AUTO);autoFocus=true;}
            }
            p.setPreviewFormat(ImageFormat.NV21);camera.setParameters(p);
            int degrees=getWindowManager().getDefaultDisplay().getRotation()*90;
            int rotation=info.facing==Camera.CameraInfo.CAMERA_FACING_FRONT?(360-(info.orientation+degrees)%360)%360:(info.orientation-degrees+360)%360;
            camera.setDisplayOrientation(rotation);
            camera.setPreviewDisplay(surface.getHolder());
            Camera.Size size=camera.getParameters().getPreviewSize();
            final int w=size.width,h=size.height;
            previewW=rotation%180==0?w:h;previewH=rotation%180==0?h:w;fit();
            android.util.Log.i("KaraokeQR","preview="+w+"x"+h+" orientation="+rotation);
            camera.setPreviewCallback((data,c)->{
                long now=SystemClock.elapsedRealtime();
                if(c!=camera||finished||!resumed||data==null||data.length<(long)w*h)return;
                if(autoFocus&&now-lastFocus>=1200){lastFocus=now;try{c.autoFocus((ok,device)->{});}catch(RuntimeException ignored){}}
                if(now-last<120||!busy.compareAndSet(false,true))return;
                last=now;byte[] y=Arrays.copyOf(data,w*h);
                decoder.execute(()->{
                    try{
                        String value=QrDecoder.decode(y,w,h);
                        if(value==null)return;
                        PairingLink.parse(value);
                        runOnUiThread(()->{if(c==camera&&resumed&&!finished&&!isFinishing()){finished=true;release();setResult(RESULT_OK,new Intent().setData(Uri.parse(value)));finish();}});
                    }catch(IllegalArgumentException ignored){}finally{busy.set(false);}
                });
            });
            camera.startPreview();lastFocus=0;
        }catch(Exception e){release();status.setText("Cámara no disponible. Usa el enlace de la PC.");android.util.Log.w("KaraokeQR","Camera unavailable",e);}
    }
    private void release(){Camera old=camera;camera=null;if(old!=null){try{old.setPreviewCallback(null);old.stopPreview();}catch(Exception ignored){}old.release();}}
}
