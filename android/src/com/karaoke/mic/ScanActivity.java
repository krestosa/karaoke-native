package com.karaoke.mic;
import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.hardware.Camera;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.*;
import android.widget.*;
import com.google.zxing.*;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import java.util.concurrent.atomic.AtomicBoolean;

// Decode QR frames entirely on the device. No network or storage access.
@SuppressWarnings("deprecation")
public final class ScanActivity extends Activity implements SurfaceHolder.Callback {
    private Camera camera;
    private SurfaceView surface;
    private boolean ready, granted;
    private final AtomicBoolean busy=new AtomicBoolean();
    private volatile boolean finished;
    private long last;
    private TextView status;
    @Override public void onCreate(Bundle saved){
        super.onCreate(saved);
        LinearLayout box=new LinearLayout(this);box.setOrientation(LinearLayout.VERTICAL);box.setPadding(16,48,16,24);
        status=new TextView(this);status.setText("Apuntá al QR de Karaoke en la PC");status.setTextSize(18);box.addView(status);
        surface=new SurfaceView(this);box.addView(surface,new LinearLayout.LayoutParams(-1,0,1));
        Button close=new Button(this);close.setText("Cancelar");close.setOnClickListener(v->finish());box.addView(close);setContentView(box);
        surface.getHolder().addCallback(this);
        granted=checkSelfPermission(Manifest.permission.CAMERA)==PackageManager.PERMISSION_GRANTED;
        if(!granted)requestPermissions(new String[]{Manifest.permission.CAMERA},3);
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] r){super.onRequestPermissionsResult(code,p,r);granted=r.length>0&&r[0]==PackageManager.PERMISSION_GRANTED;if(granted)open();else finish();}
    @Override public void surfaceCreated(SurfaceHolder holder){ready=true;open();}
    @Override public void surfaceChanged(SurfaceHolder holder,int f,int w,int h){}
    @Override public void surfaceDestroyed(SurfaceHolder holder){ready=false;release();}
    @Override protected void onPause(){super.onPause();release();}
    @Override protected void onResume(){super.onResume();open();}
    private void open(){
        if(!granted||!ready||camera!=null||finished)return;
        try{
            camera=Camera.open();
            Camera.Parameters p=camera.getParameters();
            Camera.Size selected=null;
            for(Camera.Size s:p.getSupportedPreviewSizes()){
                if(s.width>=640&&s.height>=480&&(selected==null||s.width*s.height<selected.width*selected.height))selected=s;
            }
            if(selected!=null)p.setPreviewSize(selected.width,selected.height);
            if(p.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
            p.setPreviewFormat(android.graphics.ImageFormat.NV21);camera.setParameters(p);
            camera.setDisplayOrientation(90);camera.setPreviewDisplay(surface.getHolder());
            Camera.Size size=camera.getParameters().getPreviewSize();
            final int w=size.width,h=size.height;
            camera.setPreviewCallback((data,c)->{
                long now=SystemClock.elapsedRealtime();
                if(finished||now-last<200||!busy.compareAndSet(false,true))return;
                last=now;byte[] y=java.util.Arrays.copyOf(data,w*h);
                new Thread(()->{
                    try{
                        PlanarYUVLuminanceSource src=new PlanarYUVLuminanceSource(y,w,h,0,0,w,h,false);
                        String result=new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(src))).getText();
                        Uri uri=Uri.parse(result);
                        if("karaokemic".equals(uri.getScheme())&&"join".equals(uri.getHost())){
                            runOnUiThread(()->{if(!finished&&!isFinishing()){finished=true;release();setResult(RESULT_OK,new Intent().setData(uri));finish();}});
                        }
                    }catch(Exception ignored){}finally{busy.set(false);}
                },"Karaoke QR").start();
            });
            camera.startPreview();
        }catch(Exception e){release();status.setText("Cámara no disponible. Pegá el enlace en la app.");}
    }
    private void release(){Camera old=camera;camera=null;if(old!=null){try{old.setPreviewCallback(null);old.stopPreview();}catch(Exception ignored){}old.release();}}
}
