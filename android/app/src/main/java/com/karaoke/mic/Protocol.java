package com.karaoke.mic;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

final class Protocol {
    static final int HEADER=20, TAG=16;
    private final SecretKeySpec key;
    private final byte[] session;
    Protocol(byte[] key,byte[] session) {
        if(key.length!=32||session.length!=8) throw new IllegalArgumentException();
        this.key=new SecretKeySpec(key,"AES");
        this.session=session.clone();
    }
    private byte[] nonce(int seq,boolean ack) {
        return ByteBuffer.allocate(12).put(session).putInt(ack?(seq|0x80000000):seq).array();
    }
    byte[] encode(int seq,int rate,short[] samples) throws Exception {
        if(seq<0||samples.length!=rate/100)throw new IllegalArgumentException();
        byte[] head=ByteBuffer.allocate(HEADER).put("KRM1".getBytes(StandardCharsets.US_ASCII)).put(session).putInt(seq).putInt(rate).array();
        ByteBuffer plain=ByteBuffer.allocate(samples.length*2).order(ByteOrder.LITTLE_ENDIAN);
        for(short sample:samples)plain.putShort(sample);
        Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE,key,new GCMParameterSpec(128,nonce(seq,false)));c.updateAAD(head);
        byte[] encrypted=c.doFinal(plain.array());
        return ByteBuffer.allocate(HEADER+encrypted.length).put(head).put(encrypted).array();
    }
    int verifyAck(byte[] data,int n,int rate) {
        try {
            if(n!=HEADER+TAG)return -1;
            ByteBuffer b=ByteBuffer.wrap(data,0,n);
            byte[] magic=new byte[4];b.get(magic);
            byte[] id=new byte[8];b.get(id);
            int seq=b.getInt();int r=b.getInt();
            if(!Arrays.equals(magic,"KRA1".getBytes(StandardCharsets.US_ASCII))||!Arrays.equals(id,session)||seq<0||r!=rate)return -1;
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
            c.init(Cipher.DECRYPT_MODE,key,new GCMParameterSpec(128,nonce(seq,true)));
            c.updateAAD(data,0,HEADER);
            return c.doFinal(data,HEADER,TAG).length==0?seq:-1;
        } catch(Exception ex){return -1;}
    }
}
