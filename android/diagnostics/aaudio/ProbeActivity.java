package com.karaoke.probe;
import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.content.Context;
import android.media.AudioManager;
import android.os.Bundle;
import android.view.WindowManager;
import android.widget.*;
public final class ProbeActivity extends Activity {
    static {System.loadLibrary("captureprobe");}
    static native String probe(int callbackFrames,boolean raw);
    private TextView state;
    private Button button;
    private boolean running;
    @Override public void onCreate(Bundle b){
        super.onCreate(b);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        LinearLayout box=new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);box.setPadding(32,100,32,32);
        state=new TextView(this);state.setText("AAudio: solo métricas, no guarda audio.");box.addView(state);
        button=new Button(this);button.setText("Probar captura");button.setAllCaps(false);box.addView(button);
        button.setOnClickListener(v->{if(checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED)requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO},1);else start();});
        setContentView(box);
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] r){super.onRequestPermissionsResult(code,p,r);if(code==1&&r.length>0&&r[0]==PackageManager.PERMISSION_GRANTED)start();}
    private void start(){
        if(running)return;running=true;button.setEnabled(false);
        AudioManager am=(AudioManager)getSystemService(Context.AUDIO_SERVICE);
        boolean raw="true".equals(am.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED));
        new Thread(()->{
            for(int frames:new int[]{0,144}){
                String result=probe(frames,raw);
                android.util.Log.i("KaraokeAAudio",result);
                runOnUiThread(()->state.append("\n"+result));
            }
            android.util.Log.i("KaraokeAAudio","PROBE_DONE");
            runOnUiThread(()->{running=false;button.setEnabled(true);});
        },"AAudio probe").start();
    }
}
