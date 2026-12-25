package com.karaoke.mic;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.text.InputType;
import android.view.*;
import android.widget.*;

public final class MainActivity extends Activity {
    private Ui ui;
    private WaveView wave;
    private PlayingCard playing;
    private MediaClient idleMedia;
    private int mediaGeneration;
    private boolean visible,pendingStart,holdStatus;
    private final Runnable captureObserver=this::syncCapture;
    private TextView state,server,metrics,action;
    private ImageButton mic,metricButton;
    private MicSender sender;
    private String host;
    private int port;
    private byte[] secret;
    private boolean showMetrics,keepAwake,connected;
    private SharedPreferences preferences;

    @Override protected void onCreate(Bundle saved){
        super.onCreate(saved);
        ui=new Ui(this);
        preferences=getSharedPreferences("appearance",MODE_PRIVATE);
        showMetrics=preferences.getBoolean("metrics",false);
        keepAwake=preferences.getBoolean("awake",true);
        screenPolicy();
        ScrollView scroll=new ScrollView(this);
        scroll.setFillViewport(true);scroll.setBackgroundColor(ui.bg);
        scroll.setVerticalScrollBarEnabled(false);
        LinearLayout root=new LinearLayout(this);root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER_HORIZONTAL);
        scroll.addView(root,new ScrollView.LayoutParams(-1,-1));
        int side=getResources().getConfiguration().screenWidthDp<340?12:20;
        UiInsets.apply(this,root,side,14,side,20,ui.dark);

        LinearLayout header=new LinearLayout(this);header.setGravity(Gravity.CENTER_VERTICAL);
        TextView title=ui.text("Karaoke",22,ui.fg);
        title.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        header.addView(title,new LinearLayout.LayoutParams(0,-2,1));
        TextView platform=ui.text("Android",13,ui.muted);header.addView(platform);
        root.addView(header,new LinearLayout.LayoutParams(-1,-2));
        playing=new PlayingCard(ui);root.addView(playing,new LinearLayout.LayoutParams(-1,-2));

        LinearLayout center=new LinearLayout(this);center.setOrientation(LinearLayout.VERTICAL);center.setGravity(Gravity.CENTER);
        wave=new WaveView(ui);
        int waveHeight=getResources().getConfiguration().screenHeightDp<420?84:180;
        center.addView(wave,new LinearLayout.LayoutParams(-1,ui.dp(waveHeight)));
        state=ui.text("Sin conectar",17,ui.fg);state.setGravity(Gravity.CENTER);state.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        state.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        center.addView(state,new LinearLayout.LayoutParams(-1,-2));
        server=ui.text("Escanea el QR de Karaoke en Windows",13,ui.muted);server.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams serverLp=new LinearLayout.LayoutParams(-1,-2);serverLp.topMargin=ui.dp(5);center.addView(server,serverLp);
        metrics=ui.text("",12,ui.muted);metrics.setGravity(Gravity.CENTER);metrics.setLineSpacing(ui.dp(3),1f);
        LinearLayout.LayoutParams metricLp=new LinearLayout.LayoutParams(-1,-2);metricLp.topMargin=ui.dp(12);center.addView(metrics,metricLp);
        metrics.setVisibility(showMetrics?View.VISIBLE:View.GONE);metrics.setText("Sin captura activa");
        root.addView(center,new LinearLayout.LayoutParams(-1,0,1));

        LinearLayout controls=new LinearLayout(this);controls.setGravity(Gravity.CENTER);
        ImageButton settings=ui.icon("settings","Configuración",false);
        ImageButton qr=ui.icon("qr","Escanear QR",false);
        mic=ui.icon("mic","Activar micrófono",true);
        ImageButton link=ui.icon("link","Usar enlace",false);
        metricButton=ui.icon("metrics","Mostrar métricas",false);
        addIcon(controls,settings,48);addIcon(controls,qr,48);addIcon(controls,mic,72);addIcon(controls,link,48);addIcon(controls,metricButton,48);
        LinearLayout.LayoutParams controlsLp=new LinearLayout.LayoutParams(-1,-2);controlsLp.topMargin=ui.dp(24);root.addView(controls,controlsLp);
        action=ui.text("Activar micrófono",13,ui.muted);action.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams actionLp=new LinearLayout.LayoutParams(-1,-2);actionLp.topMargin=ui.dp(8);root.addView(action,actionLp);
        action.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);

        settings.setOnClickListener(v->settings());
        qr.setOnClickListener(v->{if(sender!=null||pendingStart||CaptureService.current!=null){state.setText("Detén el micrófono antes de emparejar.");return;}startActivityForResult(new Intent(this,ScanActivity.class),2);});
        mic.setOnClickListener(v->toggle());
        link.setOnClickListener(v->manual());
        metricButton.setOnClickListener(v->setMetrics(!showMetrics));
        setContentView(scroll);setMetrics(showMetrics);
        Object retained=getLastNonConfigurationInstance();
        if(retained instanceof Pairing){Pairing p=(Pairing)retained;host=p.host;port=p.port;secret=p.secret;pendingStart=p.pending;holdStatus=p.hold;server.setText(host+":"+port+" · UDP");state.setText(p.status);updateButton(pendingStart);}
        handle(getIntent());
    }
    private static final class Pairing {
        final String host,status;final int port;final byte[] secret;final boolean pending,hold;
        Pairing(String host,int port,byte[] secret,boolean pending,boolean hold,String status){this.host=host;this.port=port;this.secret=secret;this.pending=pending;this.hold=hold;this.status=status;}
    }
    @Override public Object onRetainNonConfigurationInstance(){return secret==null?null:new Pairing(host,port,secret,pendingStart,holdStatus,state.getText().toString());}
    private void addIcon(LinearLayout bar,ImageButton button,int size){
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(ui.dp(size),ui.dp(size));lp.leftMargin=ui.dp(2);lp.rightMargin=ui.dp(2);bar.addView(button,lp);
    }
    private void screenPolicy(){
        if(keepAwake)getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }
    private void setMetrics(boolean value){
        showMetrics=value;metrics.setVisibility(value?View.VISIBLE:View.GONE);
        String label=value?"Ocultar métricas":"Mostrar métricas";
        metricButton.setContentDescription(label);metricButton.setTooltipText(label);
        metricButton.setAlpha(value?1f:.68f);
        preferences.edit().putBoolean("metrics",value).apply();
    }
    private void settings(){
        ContextThemeWrapper theme=new ContextThemeWrapper(this,ui.dialogTheme());
        LinearLayout panel=new LinearLayout(theme);panel.setOrientation(LinearLayout.VERTICAL);panel.setPadding(ui.dp(24),ui.dp(8),ui.dp(24),ui.dp(8));
        Switch show=new Switch(theme);show.setText("Mostrar métricas");show.setTextColor(ui.fg);show.setMinHeight(ui.dp(52));show.setChecked(showMetrics);
        panel.addView(show,new LinearLayout.LayoutParams(-1,-2));show.setOnCheckedChangeListener((v,checked)->setMetrics(checked));
        Switch awake=new Switch(theme);awake.setText("Mantener pantalla encendida");awake.setTextColor(ui.fg);awake.setMinHeight(ui.dp(52));awake.setChecked(keepAwake);
        panel.addView(awake,new LinearLayout.LayoutParams(-1,-2));awake.setOnCheckedChangeListener((v,checked)->{keepAwake=checked;screenPolicy();preferences.edit().putBoolean("awake",checked).apply();});
        TextView info=ui.text("Entrada automática · PCM 48 kHz\nUDP local cifrado · Sin grabación\nLa captura continúa con pantalla bloqueada. Detenla desde la notificación o el micrófono.",13,ui.muted);info.setLineSpacing(ui.dp(4),1f);
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(-1,-2);lp.topMargin=ui.dp(16);panel.addView(info,lp);
        new AlertDialog.Builder(this,ui.dialogTheme()).setTitle("Configuración").setView(panel).setPositiveButton("Cerrar",null).show();
    }
    private void manual(){
        if(sender!=null||pendingStart||CaptureService.current!=null){state.setText("Detén el micrófono antes de emparejar.");return;}
        ContextThemeWrapper theme=new ContextThemeWrapper(this,ui.dialogTheme());
        LinearLayout panel=new LinearLayout(theme);panel.setOrientation(LinearLayout.VERTICAL);panel.setPadding(ui.dp(24),ui.dp(8),ui.dp(24),ui.dp(4));
        TextView hint=ui.text("Pega el enlace de emparejamiento de la app de Windows.",14,ui.muted);panel.addView(hint);
        EditText input=new EditText(theme);input.setSingleLine(true);input.setTextColor(ui.fg);input.setHintTextColor(ui.muted);input.setHint("karaokemic://join…");
        input.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);input.setSaveEnabled(false);
        panel.addView(input,new LinearLayout.LayoutParams(-1,-2));
        AlertDialog dialog=new AlertDialog.Builder(this,ui.dialogTheme()).setTitle("Conectar por enlace").setView(panel)
            .setNegativeButton("Cancelar",null).setPositiveButton("Conectar",null).create();
        dialog.setOnShowListener(v->dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(b->{
            if(apply(Uri.parse(input.getText().toString().trim())))dialog.dismiss();
            else input.setError("Enlace inválido");
        }));
        dialog.show();
    }
    @Override protected void onNewIntent(Intent intent){super.onNewIntent(intent);setIntent(intent);handle(intent);}
    private void handle(Intent intent){if(intent!=null&&intent.getData()!=null){Uri data=intent.getData();intent.setData(null);apply(data);}}
    private boolean apply(Uri uri){
        if(sender!=null||pendingStart||CaptureService.current!=null){state.setText("Detén el micrófono antes de emparejar.");return false;}
        try{
            PairingLink link=PairingLink.parse(uri.toString());
            String h=link.host;int prt=link.port;byte[] key=link.secret;
            stopIdleMedia();playing.update(null);host=h;port=prt;secret=key;holdStatus=false;server.setText(h+":"+port+" · UDP");state.setText("Comprobando conexión…");startIdleMedia();return true;
        }catch(Exception e){holdStatus=true;state.setText("Enlace inválido");return false;}
    }
    @Override protected void onActivityResult(int code,int result,Intent data){super.onActivityResult(code,result,data);if(code==2&&result==RESULT_OK&&data!=null&&data.getData()!=null)apply(data.getData());}
    private void toggle(){
        if(sender!=null||pendingStart||CaptureService.current!=null){stop();return;}
        if(secret==null){state.setText("Empareja con la PC primero");return;}
        if(checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO},1);return;}
        requestNotificationThenStart();
    }
    private void requestNotificationThenStart(){
        if(android.os.Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED&&!preferences.getBoolean("notificationAsked",false)){
            preferences.edit().putBoolean("notificationAsked",true).apply();
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},4);return;
        }
        start();
    }
    @Override public void onRequestPermissionsResult(int code,String[] p,int[] result){super.onRequestPermissionsResult(code,p,result);if(code==1){if(result.length>0&&result[0]==PackageManager.PERMISSION_GRANTED)requestNotificationThenStart();else {holdStatus=true;state.setText("Permite el acceso al micrófono para transmitir.");}}else if(code==4)start();}
    private void updateButton(boolean active){
        String label=active?"Detener micrófono":"Activar micrófono";
        mic.setContentDescription(label);mic.setTooltipText(label);action.setText(label);ui.style(mic,"mic",active,true);
    }
    private void start(){
        if(sender!=null||pendingStart||secret==null||CaptureService.current!=null)return;
        pendingStart=true;holdStatus=false;CaptureService.lastEnd=null;
        updateButton(true);state.setText("Conectando…");metrics.setText("Negociando captura");
        stopIdleMedia();
        try{
            Intent intent=new Intent(this,CaptureService.class).putExtra("host",host).putExtra("port",port).putExtra("key",secret.clone());
            startForegroundService(intent);
        }catch(RuntimeException e){
            pendingStart=false;holdStatus=true;updateButton(false);state.setText("No se pudo iniciar el servicio");startIdleMedia();
        }
    }
    private void stop(){
        CaptureService current=CaptureService.current;
        if(current!=null){current.end(null);return;}
        if(pendingStart)stopService(new Intent(this,CaptureService.class));
        pendingStart=false;holdStatus=true;sender=null;connected=false;wave.bind(null);updateButton(false);metrics.setText("Sin captura activa");state.setText("Micrófono detenido");
        startIdleMedia();
    }
    private void syncCapture(){
        CaptureService current=CaptureService.current;
        if(current==null){
            if(sender!=null||(pendingStart&&CaptureService.lastEnd!=null)){
                sender=null;pendingStart=false;holdStatus=true;connected=false;wave.bind(null);playing.update(null);updateButton(false);
                metrics.setText("Sin captura activa");
                state.setText(CaptureService.lastEnd==null?"Micrófono detenido":CaptureService.lastEnd);
            }
            startIdleMedia();return;
        }
        pendingStart=false;holdStatus=false;if(idleMedia!=null)stopIdleMedia();
        if(sender!=current.sender){
            sender=current.sender;host=current.host;port=current.port;secret=current.secret.clone();
            wave.bind(sender);updateButton(true);server.setText(host+":"+port+" · UDP");
        }
        playing.update(current.track);
        String message=current.status;
        boolean live=message.startsWith("En directo");
        connected=live;state.setText(live?"En directo":message.startsWith("Reconectando")?"Reconectando…":message.startsWith("Deteniendo")?"Deteniendo…":"Conectando…");
        int first=message.indexOf(" | ");
        metrics.setText(first>=0?message.substring(first+3).replace(" | "," · "):message);
    }
    private void stopIdleMedia(){
        mediaGeneration++;
        if(idleMedia!=null){idleMedia.stop();idleMedia=null;}
    }
    private void startIdleMedia(){
        if(!visible||secret==null||pendingStart||CaptureService.current!=null||idleMedia!=null)return;
        final int id=++mediaGeneration;
        idleMedia=new MediaClient(host,port,secret,new MediaClient.Listener(){
            private boolean valid(){return id==mediaGeneration&&visible&&CaptureService.current==null&&!pendingStart;}
            public void changed(MediaClient.Track t){runOnUiThread(()->{if(valid())playing.update(t);});}
            public void connectionChanged(boolean online){runOnUiThread(()->{if(valid()){server.setText(host+":"+port+(online?" · UDP · PC disponible":" · PC no disponible"));if(!holdStatus)state.setText(online?"Listo para conectar":"PC no disponible. Comprueba Wi-Fi o escanea otro QR.");}});}
        });
    }
    @Override protected void onStart(){
        super.onStart();visible=true;CaptureService.observer=captureObserver;syncCapture();
    }
    @Override protected void onStop(){
        visible=false;if(CaptureService.observer==captureObserver)CaptureService.observer=null;stopIdleMedia();super.onStop();
    }
}
