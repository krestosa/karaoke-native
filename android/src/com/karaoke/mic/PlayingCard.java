package com.karaoke.mic;

import android.graphics.Typeface;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.*;

final class PlayingCard extends LinearLayout {
    private final TextView app,title,artist,album;
    private final ImageView art;
    private MediaClient.Track previous;
    PlayingCard(Ui ui){
        super(ui.context);setGravity(Gravity.CENTER_VERTICAL);setOrientation(HORIZONTAL);
        setPadding(0,ui.dp(12),0,ui.dp(8));
        LinearLayout text=new LinearLayout(ui.context);text.setOrientation(VERTICAL);
        app=ui.text("",12,ui.muted);title=ui.text("",17,ui.fg);
        title.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        artist=ui.text("",14,ui.fg);album=ui.text("",12,ui.muted);
        for(TextView t:new TextView[]{app,title,artist,album}){t.setMaxLines(1);t.setEllipsize(TextUtils.TruncateAt.END);text.addView(t,new LinearLayout.LayoutParams(-1,-2));}
        addView(text,new LinearLayout.LayoutParams(0,-2,1));
        art=new ImageView(ui.context);art.setScaleType(ImageView.ScaleType.CENTER_CROP);
        art.setBackground(ui.shape(ui.neutral,8));art.setClipToOutline(true);
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(ui.dp(72),ui.dp(72));lp.leftMargin=ui.dp(16);addView(art,lp);
        setVisibility(GONE);
    }
    void update(MediaClient.Track track){
        if(previous==track)return;previous=track;
        if(track==null){setVisibility(GONE);art.setImageDrawable(null);return;}
        app.setText(track.app+("Paused".equals(track.status)?" · En pausa":""));
        title.setText(track.title);artist.setText(track.artist);album.setText(track.album);
        artist.setVisibility(track.artist.isEmpty()?GONE:VISIBLE);album.setVisibility(track.album.isEmpty()?GONE:VISIBLE);
        art.setImageBitmap(track.art);art.setVisibility(track.art==null?GONE:VISIBLE);setVisibility(VISIBLE);
    }
}
