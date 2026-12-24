package com.karaoke.mic;

import android.Manifest;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import androidx.appcompat.app.AppCompatActivity;
import androidx.appcompat.app.AppCompatDelegate;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import com.google.android.material.button.MaterialButton;
import com.google.android.material.progressindicator.LinearProgressIndicator;
import com.google.android.material.textfield.TextInputEditText;
import com.google.android.material.textfield.TextInputLayout;

public final class MainActivity extends AppCompatActivity {
    private static final int ACCENT=0xff91dbff,TEXT=0xffe4ebef,MUTED=0xffbbc6ce,BG=0xff14181b;
    private TextView state,server;
    private TextInputEditText pairing;
    private MaterialButton button;
    private LinearProgressIndicator meter;
    private MicSender sender;
    private int generation;
    private String host;
    private int port;
    private byte[] key;
    private int dp(float n){return (int)(n*getResources().getDisplayMetrics().density+0.5f);}
    private TextView text(String s,int size,int color){TextView v=new TextView(this);v.setText(s);v.setTextSize(size);v.setTextColor(color);return v;}
    private void space(LinearLayout box,int height){View v=new View(this);box.addView(v,new LinearLayout.LayoutParams(1,dp(height)));}
    @Override public void onCreate(Bundle saved){
        AppCompatDelegate.setDefaultNightMode(AppCompatDelegate.MODE_NIGHT_YES);
        super.onCreate(saved);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        ScrollView scroll=new ScrollView(this);scroll.setFillViewport(true);scroll.setBackgroundColor(BG);
        LinearLayout box=new LinearLayout(this);box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(24),dp(28),dp(24),dp(24));
        scroll.addView(box,new ScrollView.LayoutParams(-1,-1));setContentView(scroll);
        ViewCompat.setOnApplyWindowInsetsListener(scroll,(v,insets)->{
            androidx.core.graphics.Insets bars=insets.getInsets(WindowInsetsCompat.Type.systemBars());
            v.setPadding(bars.left,bars.top,bars.right,bars.bottom);return insets;
        });
        box.addView(text("Karaoke Mic",16,ACCENT));space(box,28);
        box.addView(text("Tu teléfono,\nun micrófono",34,TEXT));space(box,12);
        box.addView(text("Conectate a Karaoke en tu computadora por la misma red Wi-Fi.",16,MUTED));space(box,32);
        state=text("Sin conectar",18,TEXT);box.addView(state);space(box,6);
        server=text("Escaneá el QR de la PC",13,MUTED);box.addView(server);space(box,20);
        meter=new LinearProgressIndicator(this);meter.setIndeterminate(false);meter.setMax(100);meter.setIndicatorColor(ACCENT);meter.setTrackColor(0xff303c43);meter.setTrackThickness(dp(8));meter.setTrackCornerRadius(dp(4));box.addView(meter,new LinearLayout.LayoutParams(-1,dp(16)));
        space(box,24);
        button=new MaterialButton(this);button.setText("Activar micrófono");button.setMinimumHeight(dp(56));button.setCornerRadius(dp(28));button.setBackgroundTintList(ColorStateList.valueOf(ACCENT));button.setTextColor(0xff00354b);box.addView(button,new LinearLayout.LayoutParams(-1,dp(56)));button.setOnClickListener(v->toggle());
        space(box,24);
        TextInputLayout layout=new TextInputLayout(this);layout.setHint("Enlace de emparejamiento");layout.setBoxBackgroundMode(TextInputLayout.BOX_BACKGROUND_OUTLINE);
        pairing=new TextInputEditText(layout.getContext());pairing.setSingleLine(true);pairing.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI);pairing.setSaveEnabled(false);layout.addView(pairing,new LinearLayout.LayoutParams(-1,-2));box.addView(layout,new LinearLayout.LayoutParams(-1,-2));
        space(box,10);MaterialButton importButton=new MaterialButton(this,null,com.google.android.material.R.attr.materialButtonOutlinedStyle);importButton.setText("Usar enlace");box.addView(importButton,new LinearLayout.LayoutParams(-1,dp(48)));importButton.setOnClickListener(v->{if(pairing.getText()!=null)apply(Uri.parse(pairing.getText().toString().trim()));});
        space(box,24);box.addView(text("Audio cifrado · Sin grabación\nLa transmisión se detiene al salir de la app.",12,MUTED));
        handle(getIntent());
    }
    @Override protected void onNewIntent(Intent intent){super.onNewIntent(intent);setIntent(intent);handle(intent);}
    private void handle(Intent intent){if(intent!=null&&intent.getData()!=null)apply(intent.getData());}
    private void apply(Uri uri){
        if(sender!=null){state.setText("Detené la transmisión antes de cambiar de PC.");return;}
        try{
            String h,k,p;
            if("karaokemic".equals(uri.getScheme())&&"join".equals(uri.getHost())){h=uri.getQueryParameter("host");p=uri.getQueryParameter("port");k=uri.getQueryParameter("key");}
            else if("http".equals(uri.getScheme())){h=uri.getHost();p=Integer.toString(uri.getPort());k=uri.getFragment();}
            else throw new IllegalArgumentException();
            if(h==null||!h.matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}")||k==null||!k.matches("[a-fA-F0-9]{64}")||p==null)throw new IllegalArgumentException();
            String[] ip=h.split("\\.");int a=Integer.parseInt(ip[0]),b=Integer.parseInt(ip[1]);for(String part:ip)if(Integer.parseInt(part)>255)throw new IllegalArgumentException();
            if(a!=10&&!(a==172&&b>=16&&b<=31)&&!(a==192&&b==168))throw new IllegalArgumentException();
            int prt=Integer.parseInt(p);if(prt<1||prt>65535)throw new IllegalArgumentException();
            byte[] secret=new byte[32];for(int i=0;i<32;i++)secret[i]=(byte)Integer.parseInt(k.substring(i*2,i*2+2),16);
            host=h;port=prt;key=secret;server.setText(h+":"+port);state.setText("Listo para conectar");pairing.setText("");
        }catch(Exception e){state.setText("Enlace inválido. Volvé a escanear el QR.");}
    }
    private void toggle(){
        if(sender!=null){stop();return;}
        if(key==null){state.setText("Escaneá o pegá el enlace de la PC.");return;}
        if(Build.VERSION.SDK_INT>=23&&checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO},1);return;}
        start();
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] results){super.onRequestPermissionsResult(code,p,results);if(code==1&&results.length>0&&results[0]==PackageManager.PERMISSION_GRANTED&&hasWindowFocus())start();else if(code==1)state.setText("Tocá Activar para continuar con el permiso.");}
    private void start(){
        if(sender!=null||key==null)return;
        final int id=++generation;
        state.setText("Conectando…");button.setText("Detener micrófono");
        sender=new MicSender(host,port,key,new MicSender.Listener(){
            public void update(float rms,boolean confirmed){runOnUiThread(()->{if(id!=generation)return;state.setText(confirmed?"Transmitiendo":"Conectando…");int level=(int)Math.max(0,Math.min(100,(20*Math.log10(Math.max(rms,0.000001))+60)/60*100));meter.setProgressCompat(level,true);});}
            public void ended(String message){runOnUiThread(()->{if(id!=generation)return;sender=null;button.setText("Activar micrófono");meter.setProgressCompat(0,false);state.setText(message==null?"Micrófono detenido":message);});}
        });new Thread(sender,"Karaoke audio").start();
    }
    private void stop(){generation++;MicSender old=sender;sender=null;if(old!=null)old.stop();button.setText("Activar micrófono");meter.setProgressCompat(0,false);state.setText("Micrófono detenido");}
    @Override protected void onStop(){super.onStop();if(sender!=null)stop();}
}
