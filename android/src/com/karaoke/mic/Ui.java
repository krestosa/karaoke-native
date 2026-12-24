package com.karaoke.mic;

import android.content.Context;
import android.content.res.Configuration;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Build;
import android.widget.*;

final class Ui {
    final Context context;
    final boolean dark;
    final int bg,fg,muted,neutral,accent,onAccent,hover;
    Ui(Context c){
        context=c;
        dark=(c.getResources().getConfiguration().uiMode&Configuration.UI_MODE_NIGHT_MASK)==Configuration.UI_MODE_NIGHT_YES;
        bg=dark?0xff202124:0xfff3f3f3;
        fg=dark?0xfff5f5f5:0xff202020;
        muted=dark?0xffa9aaad:0xff626262;
        neutral=dark?0xff38393c:0xffe3e3e3;
        hover=dark?0x24ffffff:0x18000000;
        accent=Build.VERSION.SDK_INT>=31?c.getColor(dark?android.R.color.system_accent1_200:android.R.color.system_accent1_600):(dark?0xff99bfff:0xff185cba);
        double lum=(Color.red(accent)*.2126+Color.green(accent)*.7152+Color.blue(accent)*.0722)/255.;
        onAccent=lum>.56?0xff141414:Color.WHITE;
    }
    int dp(float v){return (int)(v*context.getResources().getDisplayMetrics().density+.5f);}
    TextView text(String s,float size,int color){
        TextView v=new TextView(context);v.setText(s);v.setTextSize(size);v.setTextColor(color);return v;
    }
    GradientDrawable shape(int color,int radius){
        GradientDrawable g=new GradientDrawable();g.setColor(color);g.setCornerRadius(dp(radius));return g;
    }
    RippleDrawable ripple(int color,int radius){
        return new RippleDrawable(ColorStateList.valueOf(hover),shape(color,radius),shape(Color.WHITE,radius));
    }
    ImageButton icon(String kind,String description,boolean main){
        ImageButton b=new ImageButton(context);b.setContentDescription(description);b.setTooltipText(description);
        b.setPadding(dp(main?21:13),dp(main?21:13),dp(main?21:13),dp(main?21:13));
        b.setScaleType(ImageView.ScaleType.FIT_CENTER);style(b,kind,false,main);
        return b;
    }
    void style(ImageButton b,String kind,boolean active,boolean main){
        final int resource;
        switch(kind){
            case "mic": resource=R.drawable.ic_mic;break;
            case "qr": resource=R.drawable.ic_qr;break;
            case "settings": resource=R.drawable.ic_settings;break;
            case "link": resource=R.drawable.ic_link;break;
            case "metrics": resource=R.drawable.ic_metrics;break;
            default: throw new IllegalArgumentException("Unknown Material icon: "+kind);
        }
        b.setImageResource(resource);
        b.setImageTintList(ColorStateList.valueOf(main&&active?onAccent:fg));
        b.setBackground(ripple(main?(active?accent:neutral):Color.TRANSPARENT,main?40:12));
    }
    int dialogTheme(){return dark?android.R.style.Theme_Material_Dialog_Alert:android.R.style.Theme_Material_Light_Dialog_Alert;}
}
