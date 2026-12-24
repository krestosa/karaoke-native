package com.karaoke.mic;

import com.google.zxing.*;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import java.util.EnumMap;
import java.util.Map;

final class QrDecoder {
    private static final Map<DecodeHintType,Object> HINTS=new EnumMap<>(DecodeHintType.class);
    static {HINTS.put(DecodeHintType.TRY_HARDER,Boolean.TRUE);}
    static String decode(byte[] y,int w,int h){
        if(w<=0||h<=0||(long)w*h>y.length)return null;
        PlanarYUVLuminanceSource full=new PlanarYUVLuminanceSource(y,w,h,0,0,w,h,false);
        int size=Math.min(w,h);
        LuminanceSource center=full.crop((w-size)/2,(h-size)/2,size,size);
        for(LuminanceSource source:new LuminanceSource[]{full,center,full.invert(),center.invert()}){
            try{return new QRCodeReader().decode(new BinaryBitmap(new HybridBinarizer(source)),HINTS).getText();}
            catch(ReaderException ignored){}
        }
        return null;
    }
}
