package com.karaoke.mic;
public final class CaptureBlockTest {
    public static void main(String[] args){
        CaptureBlock direct=new CaptureBlock(48000);
        if(direct.input!=direct.samples||direct.length()!=144||direct.offset()!=0)throw new AssertionError("Direct path");
        direct.input[143]=-12345;direct.finish();
        if(direct.samples[143]!=-12345||direct.offset()!=0)throw new AssertionError("Direct preservation");
        CaptureBlock b=new CaptureBlock(44100);
        int n=0;
        for(int packet=0;packet<10000;packet++){
            for(int i=b.offset();i<b.length();i++)b.input[i]=(short)((n++)%30000);
            b.finish();
            for(int i=0;i<144;i++){
                long p=(packet*144L+i)*147;
                int index=(int)(p/160),frac=(int)(p%160);
                int expected=((index%30000)*(160-frac)+((index+1)%30000)*frac)/160;
                if(b.samples[i]!=expected)throw new AssertionError("Phase drift "+packet+"/"+i);
            }
        }
        if(n<1323000||n>1323002)throw new AssertionError("Duration drift "+n);
        CaptureBlock dc=new CaptureBlock(44100);
        for(int k=0;k<100;k++){
            for(int i=dc.offset();i<dc.length();i++)dc.input[i]=Short.MIN_VALUE;
            dc.finish();
            for(short s:dc.samples)if(s!=Short.MIN_VALUE)throw new AssertionError("Negative DC");
        }
        System.out.println("PASS direct 48 kHz, 1.44M output samples at 44.1 kHz, exact clock, negative PCM");
    }
}
