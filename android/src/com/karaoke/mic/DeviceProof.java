package com.karaoke.mic;
import java.math.BigInteger;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.PrivateKey;
import java.security.Signature;
import java.security.interfaces.ECPublicKey;

final class DeviceProof {
    private DeviceProof(){}
    static byte[] message(byte[] key,byte[] hello,byte[] challenge,String id,String name)throws Exception{
        byte[] domain="Karaoke/device/v1".getBytes(StandardCharsets.US_ASCII);
        byte[] uid=id.getBytes(StandardCharsets.US_ASCII),model=name.getBytes(StandardCharsets.UTF_8);
        if(key.length!=32||hello.length!=8||challenge.length!=8||uid.length!=36)throw new IllegalArgumentException("Invalid identity transcript");
        return ByteBuffer.allocate(domain.length+1+32+8+8+uid.length+model.length)
            .put(domain).put((byte)0).put(MessageDigest.getInstance("SHA-256").digest(key))
            .put(hello).put(challenge).put(uid).put(model).array();
    }
    static byte[] publicPoint(ECPublicKey key){
        byte[] result=new byte[65];result[0]=4;
        coordinate(key.getW().getAffineX(),result,1);coordinate(key.getW().getAffineY(),result,33);return result;
    }
    private static void coordinate(BigInteger value,byte[] target,int offset){
        if(value.signum()<0||value.bitLength()>256)throw new IllegalArgumentException("Invalid EC coordinate");
        byte[] bytes=value.toByteArray();
        int start=bytes.length>32?1:0,length=bytes.length-start;
        System.arraycopy(bytes,start,target,offset+32-length,length);
    }
    static byte[] sign(PrivateKey key,byte[] message)throws Exception{
        Signature signer=Signature.getInstance("SHA256withECDSA");signer.initSign(key);signer.update(message);return signer.sign();
    }
    static String hex(byte[] bytes){
        final char[] alphabet="0123456789abcdef".toCharArray(),out=new char[bytes.length*2];
        for(int i=0;i<bytes.length;i++){int b=bytes[i]&255;out[2*i]=alphabet[b>>>4];out[2*i+1]=alphabet[b&15];}
        return new String(out);
    }
}
