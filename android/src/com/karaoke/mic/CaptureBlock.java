package com.karaoke.mic;

// Preserve the 48 kHz wire clock even on devices that only open at 44.1 kHz.
final class CaptureBlock {
    final short[] samples=new short[144];
    final short[] input;
    private int phase,carry;
    CaptureBlock(int rate){
        if(rate!=48000&&rate!=44100)throw new IllegalArgumentException("Unsupported capture rate");
        input=rate==48000?samples:new short[134];
    }
    int offset(){return carry;}
    int length(){return input==samples?144:(phase+143*147)/160+2;}
    void finish(){
        if(input==samples)return;
        int length=length(),position=phase;
        for(int i=0;i<samples.length;i++){
            int index=position/160,frac=position%160;
            samples[i]=(short)((input[index]*(160-frac)+input[index+1]*frac)/160);
            position+=147;
        }
        int consumed=position/160;
        phase=position%160;
        carry=length-consumed;
        System.arraycopy(input,consumed,input,0,carry);
    }
}
