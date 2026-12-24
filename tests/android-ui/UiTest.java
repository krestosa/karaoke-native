package com.karaoke.uitest;
import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;

public final class UiTest extends Instrumentation {
    @Override public void onCreate(Bundle args){super.onCreate(args);start();}
    private static View find(View view,String description){
        if(description.contentEquals(view.getContentDescription()==null?"":view.getContentDescription()))return view;
        if(view instanceof ViewGroup){ViewGroup g=(ViewGroup)view;for(int i=0;i<g.getChildCount();i++){View found=find(g.getChildAt(i),description);if(found!=null)return found;}}
        return null;
    }
    private static boolean text(View view,String value){
        if(view.getVisibility()!=View.VISIBLE)return false;
        if(view instanceof TextView && value.contentEquals(((TextView)view).getText()))return true;
        if(view instanceof ViewGroup){ViewGroup g=(ViewGroup)view;for(int i=0;i<g.getChildCount();i++)if(text(g.getChildAt(i),value))return true;}
        return false;
    }
    private static void check(boolean condition,String message){if(!condition)throw new AssertionError(message);}
    @Override public void onStart(){
        Bundle result=new Bundle();
        Activity activity=null;
        try{
            Intent intent=new Intent().setClassName(getTargetContext().getPackageName(),"com.karaoke.mic.MainActivity").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            activity=startActivitySync(intent);waitForIdleSync();
            Activity a=activity;
            runOnMainSync(()->{
                View root=a.findViewById(android.R.id.content);
                int width=a.getResources().getDisplayMetrics().widthPixels,height=a.getResources().getDisplayMetrics().heightPixels;
                if(root.getWidth()==0||root.getHeight()==0){root.measure(View.MeasureSpec.makeMeasureSpec(width,View.MeasureSpec.EXACTLY),View.MeasureSpec.makeMeasureSpec(height,View.MeasureSpec.EXACTLY));root.layout(0,0,width,height);}
                for(String label:new String[]{"Configuración","Escanear QR","Activar micrófono","Usar enlace"}){
                    View v=find(root,label);check(v!=null&&v.getWidth()>0&&v.getHeight()>0&&v.isClickable(),"Missing control "+label);
                }
                View toggle=find(root,"Mostrar métricas");
                boolean initial=toggle!=null;if(!initial)toggle=find(root,"Ocultar métricas");
                check(toggle!=null,"Missing metrics toggle");toggle.performClick();
                check(text(root,"Sin captura activa")==initial,"Metrics text missing");
                toggle.performClick();
                check(text(root,"Sin conectar"),"Initial state missing");
                find(root,"Activar micrófono").performClick();
                check(text(root,"Empareja con la PC primero"),"Pairing guard failed");
                try{
                    Bitmap bitmap=Bitmap.createBitmap(root.getWidth(),root.getHeight(),Bitmap.Config.ARGB_8888);
                    root.draw(new Canvas(bitmap));
                    File file=new File(a.getExternalFilesDir(null),"ui-test-preview.png");
                    try(FileOutputStream stream=new FileOutputStream(file)){bitmap.compress(Bitmap.CompressFormat.PNG,100,stream);}
                    bitmap.recycle();
                    result.putString("preview",file.getAbsolutePath());result.putString("dimensions",root.getWidth()+"x"+root.getHeight());
                }catch(Exception e){throw new RuntimeException(e);}
            });
            result.putString("stream","PASS: UI layout, accessible controls, metric toggle, pairing guard.\n");
            finish(Activity.RESULT_OK,result);
        }catch(Throwable e){result.putString("stream",android.util.Log.getStackTraceString(e));finish(Activity.RESULT_CANCELED,result);}
        finally{if(activity!=null){Activity a=activity;runOnMainSync(a::finish);}}
    }
}
