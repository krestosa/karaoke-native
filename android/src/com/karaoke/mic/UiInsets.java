package com.karaoke.mic;

import android.app.Activity;
import android.os.Build;
import android.graphics.Insets;
import android.view.*;

final class UiInsets {
    static void apply(Activity a,View v,int l,int t,int r,int b,boolean dark){
        float density=a.getResources().getDisplayMetrics().density;
        int left=(int)(l*density+.5f),top=(int)(t*density+.5f),right=(int)(r*density+.5f),bottom=(int)(b*density+.5f);
        v.setPadding(left,top,right,bottom);
        Window w=a.getWindow();
        w.getDecorView();
        if(Build.VERSION.SDK_INT>=30){
            w.setDecorFitsSystemWindows(false);
            WindowInsetsController c=w.getInsetsController();
            if(c!=null)c.setSystemBarsAppearance(dark?0:WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS|WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS,WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS|WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
            v.setOnApplyWindowInsetsListener((view,wi)->{
                Insets bars=wi.getInsets(WindowInsets.Type.systemBars()|WindowInsets.Type.displayCutout());
                view.setPadding(left+bars.left,top+bars.top,right+bars.right,bottom+bars.bottom);return wi;
            });
        }else{
            w.setStatusBarColor(dark?0xff202124:0xfff3f3f3);w.setNavigationBarColor(dark?0xff202124:0xfff3f3f3);
            w.getDecorView().setSystemUiVisibility(dark?0:View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR|View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
        }
    }
}
