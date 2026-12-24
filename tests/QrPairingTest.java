package com.karaoke.mic;
import com.google.zxing.*;
import com.google.zxing.common.BitMatrix;
import com.google.zxing.qrcode.QRCodeWriter;
import java.util.Arrays;

public final class QrPairingTest {
    static void check(boolean ok,String what){if(!ok)throw new AssertionError(what);}
    static void invalid(String url){try{PairingLink.parse(url);throw new AssertionError("accepted invalid URL");}catch(IllegalArgumentException expected){}}
    public static void main(String[] args)throws Exception{
        String key=String.format("%064x",17);
        String local="http://192.168.1.7:43822/join#"+key,nativeUrl="karaokemic://join?host=192.168.1.7&port=43822&key="+key;
        for(String value:new String[]{local,nativeUrl}){
            PairingLink p=PairingLink.parse(value);
            check(p.host.equals("192.168.1.7")&&p.port==43822&&p.secret[31]==17,"pairing fields");
            BitMatrix q=new QRCodeWriter().encode(value,BarcodeFormat.QR_CODE,360,360);
            int w=1280,h=720;
            byte[] y=new byte[w*h];Arrays.fill(y,(byte)255);
            for(int j=0;j<360;j++)for(int i=0;i<360;i++)if(q.get(i,j))y[(j+150)*w+i+750]=0;
            check(value.equals(QrDecoder.decode(y,w,h)),"off-center");
            byte[] rotated=new byte[w*h];
            for(int j=0;j<h;j++)for(int i=0;i<w;i++)rotated[i*h+h-1-j]=y[j*w+i];
            check(value.equals(QrDecoder.decode(rotated,h,w)),"rotation");
            for(int i=0;i<y.length;i++)y[i]=(byte)~y[i];
            check(value.equals(QrDecoder.decode(y,w,h)),"inversion");
        }
        invalid("http://8.8.8.8:43822/join#"+key);
        invalid("http://192.168.1.7:43822/other#"+key);
        invalid("http://192.168.1.7:43822/join?key="+key);
        invalid("http://user@192.168.1.7:43822/join#"+key);
        invalid("http://192.168.1.7:43822/join#123");
        invalid(nativeUrl+"&key="+key);
        System.out.println("PASS HTTP and legacy pairing, private-address validation, QR rotated/off-center/inverted");
    }
}
