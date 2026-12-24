package com.karaoke.mic;
import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.widget.*;

public final class MainActivity extends Activity {
    private TextView state,server;
    private EditText pairing;
    private Button button;
    private ProgressBar meter;
    private MicSender sender;
    private String host;
    private int port,generation;
    private byte[] secret;
    private static final int BG=0xff16191c,FG=0xffecf0f3,MUTED=0xffa6b0b8;
    private int dp(float x){return (int)(x*getResources().getDisplayMetrics().density+0.5f);}
    private TextView text(String t,int size,int color){TextView v=new TextView(this);v.setText(t);v.setTextSize(size);v.setTextColor(color);return v;}
    private void space(LinearLayout box,int h){View v=new View(this);box.addView(v,new LinearLayout.LayoutParams(1,dp(h)));}
    @Override protected void onCreate(Bundle saved){
        super.onCreate(saved);getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        ScrollView scroll=new ScrollView(this);scroll.setFillViewport(true);scroll.setBackgroundColor(BG);
        LinearLayout box=new LinearLayout(this);box.setOrientation(LinearLayout.VERTICAL);box.setPadding(dp(24),dp(48),dp(24),dp(32));scroll.addView(box);
        if(android.os.Build.VERSION.SDK_INT>=30)scroll.setOnApplyWindowInsetsListener((v,insets)->{android.graphics.Insets bars=insets.getInsets(android.view.WindowInsets.Type.systemBars());box.setPadding(dp(24)+bars.left,dp(24)+bars.top,dp(24)+bars.right,dp(24)+bars.bottom);return insets;});
        TextView title=text("Karaoke Mic",30,FG);title.setTypeface(null,Typeface.BOLD);box.addView(title);space(box,10);
        box.addView(text("Micrófono directo por red local",16,MUTED));space(box,30);
        state=text("Sin conectar",16,FG);box.addView(state);space(box,10);
        server=text("Emparejá con el QR de Karaoke o pegá el enlace.",14,MUTED);box.addView(server);space(box,18);
        meter=new ProgressBar(this,null,android.R.attr.progressBarStyleHorizontal);meter.setMax(100);box.addView(meter,new LinearLayout.LayoutParams(-1,dp(12)));space(box,20);
        button=new Button(this);button.setText("Activar micrófono");button.setAllCaps(false);box.addView(button,new LinearLayout.LayoutParams(-1,dp(56)));button.setOnClickListener(v->toggle());space(box,20);
        Button scan=new Button(this);scan.setAllCaps(false);scan.setText("Escanear QR");box.addView(scan);scan.setOnClickListener(v->{if(sender!=null)stop();startActivityForResult(new Intent(this,ScanActivity.class),2);});
        space(box,8);
        pairing=new EditText(this);pairing.setSingleLine(true);pairing.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI);pairing.setHint("Enlace de emparejamiento");pairing.setSaveEnabled(false);box.addView(pairing);
        Button apply=new Button(this);apply.setAllCaps(false);apply.setText("Usar enlace");box.addView(apply);apply.setOnClickListener(v->apply(Uri.parse(pairing.getText().toString().trim())));
        space(box,24);box.addView(text("UDP directo · AES-GCM · Sin grabación\nLa captura se detiene al salir de la app.",13,MUTED));
        setContentView(scroll);handle(getIntent());
    }
    @Override protected void onNewIntent(Intent intent){super.onNewIntent(intent);setIntent(intent);handle(intent);}
    private void handle(Intent intent){if(intent!=null&&intent.getData()!=null)apply(intent.getData());}
    private void apply(Uri uri){
        if(sender!=null){state.setText("Detené el micrófono antes de emparejar.");return;}
        try{
            if(!"karaokemic".equals(uri.getScheme())||!"join".equals(uri.getHost()))throw new IllegalArgumentException();
            String h=uri.getQueryParameter("host"),p=uri.getQueryParameter("port"),k=uri.getQueryParameter("key");
            if(h==null||!h.matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}")||k==null||!k.matches("[0-9a-fA-F]{64}"))throw new IllegalArgumentException();
            String[] ip=h.split("\\.");for(String x:ip)if(Integer.parseInt(x)>255)throw new IllegalArgumentException();
            int a=Integer.parseInt(ip[0]),b=Integer.parseInt(ip[1]);
            if(a!=10&&!(a==172&&b>=16&&b<=31)&&!(a==192&&b==168))throw new IllegalArgumentException();
            int prt=Integer.parseInt(p);if(prt<1||prt>65535)throw new IllegalArgumentException();
            byte[] key=new byte[32];for(int i=0;i<32;i++)key[i]=(byte)Integer.parseInt(k.substring(i*2,i*2+2),16);
            host=h;port=prt;secret=key;pairing.setText("");server.setText(h+":"+port);state.setText("Listo para conectar");getIntent().setData(null);
        }catch(Exception e){state.setText("Enlace inválido");}
    }
    @Override protected void onActivityResult(int code,int result,Intent data){super.onActivityResult(code,result,data);if(code==2&&result==RESULT_OK&&data!=null&&data.getData()!=null)apply(data.getData());}
    private void toggle(){
        if(sender!=null){stop();return;}
        if(secret==null){state.setText("Emparejá con la PC primero");return;}
        if(checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO},1);return;}
        start();
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] result){super.onRequestPermissionsResult(code,p,result);if(code==1&&result.length>0&&result[0]==PackageManager.PERMISSION_GRANTED)start();}
    private void start(){
        if(sender!=null||secret==null)return;
        final int id=++generation;
        button.setText("Detener micrófono");state.setText("Conectando…");
        sender=new MicSender(this,host,port,secret,new MicSender.Listener(){
            public void update(String message,int level){runOnUiThread(()->{if(id==generation){state.setText(message);meter.setProgress(level);}});}
            public void ended(String message){runOnUiThread(()->{if(id==generation){sender=null;button.setText("Activar micrófono");meter.setProgress(0);state.setText(message==null?"Micrófono detenido":message);}});}
        });
        new Thread(sender,"Karaoke capture").start();
    }
    private void stop(){generation++;MicSender old=sender;sender=null;if(old!=null)old.stop();button.setText("Activar micrófono");meter.setProgress(0);state.setText("Micrófono detenido");}
    @Override protected void onStop(){super.onStop();if(sender!=null)stop();}
}
