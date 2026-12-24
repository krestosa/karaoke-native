package com.karaoke.mic;

import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.SystemClock;
import android.view.View;

final class WaveView extends View {
    private final Ui ui;
    private final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float[] history=new float[512];
    private int head;
    private float envelope;
    private long step;
    private MicSender sender;
    WaveView(Ui ui){super(ui.context);this.ui=ui;setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);}
    void bind(MicSender value){
        sender=value;head=0;envelope=0;java.util.Arrays.fill(history,0);
        step=SystemClock.uptimeMillis()/20;invalidate();
    }
    @Override protected void onDraw(Canvas c){
        super.onDraw(c);
        long now=SystemClock.uptimeMillis(),next=now/20;
        if(sender!=null){
            float input=sender.visualLevel();
            for(long n=Math.max(step,next-history.length);n<next;n++){
                envelope+=(input-envelope)*(input>envelope?.65f:.38f);
                head=(head+1)%history.length;history[head]=envelope;
            }
            step=next;
        }
        float pitch=ui.dp(5),width=ui.dp(2),edge=ui.dp(8),middle=getHeight()/2f;
        float max=Math.min(ui.dp(145),Math.max(ui.dp(2),getHeight()-ui.dp(24)));
        float right=getWidth()-edge-(sender==null?0:pitch*(now%20)/20f);
        for(int i=0;i<history.length;i++){
            float x=right-i*pitch;if(x<edge)break;
            float a=history[(head-i+history.length)%history.length];
            float h=ui.dp(2)+(float)Math.pow(a,1.65)*max;
            paint.setColor(a>.025f?ui.accent:ui.muted);paint.setAlpha(a>.025f?242:85);
            c.drawRoundRect(x-width/2,middle-h/2,x+width/2,middle+h/2,width/2,width/2,paint);
        }
        if(sender!=null&&isShown())postInvalidateOnAnimation();
    }
}
