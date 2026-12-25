package com.karaoke.mic;
import java.security.*;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import java.util.Arrays;

public final class DeviceProofTest {
    public static void main(String[] args)throws Exception{
        byte[] key=new byte[32],hello=new byte[8],challenge=new byte[8];
        Arrays.fill(key,(byte)11);Arrays.fill(hello,(byte)12);Arrays.fill(challenge,(byte)13);
        String id="12345678-1234-1234-1234-123456789abc",name="QA phone";
        KeyPairGenerator generator=KeyPairGenerator.getInstance("EC");
        generator.initialize(new ECGenParameterSpec("secp256r1"));KeyPair pair=generator.generateKeyPair();
        byte[] message=DeviceProof.message(key,hello,challenge,id,name);
        byte[] publicPoint=DeviceProof.publicPoint((ECPublicKey)pair.getPublic());
        byte[] signature=DeviceProof.sign(pair.getPrivate(),message);
        if(publicPoint.length!=65||publicPoint[0]!=4)throw new AssertionError("point");
        Signature verify=Signature.getInstance("SHA256withECDSA");verify.initVerify(pair.getPublic());verify.update(message);
        if(!verify.verify(signature))throw new AssertionError("signature");
        challenge[0]^=1;verify.initVerify(pair.getPublic());verify.update(DeviceProof.message(key,hello,challenge,id,name));
        if(verify.verify(signature))throw new AssertionError("replay");
        System.out.println("JAVA_DEVICE_PROOF=PASS");
        System.out.println("PUBLIC="+DeviceProof.hex(publicPoint));
        System.out.println("SIGNATURE="+DeviceProof.hex(signature));
    }
}
