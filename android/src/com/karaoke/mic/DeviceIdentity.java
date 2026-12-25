package com.karaoke.mic;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import org.json.JSONObject;

final class DeviceIdentity {
    private static final String ALIAS="karaoke.device.identity.v1";
    private DeviceIdentity(){}
    static synchronized KeyStore.PrivateKeyEntry prepare()throws Exception{
        KeyStore store=KeyStore.getInstance("AndroidKeyStore");store.load(null);
        if(!store.containsAlias(ALIAS)){
            KeyPairGenerator generator=KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC,"AndroidKeyStore");
            generator.initialize(new KeyGenParameterSpec.Builder(ALIAS,KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256).setUserAuthenticationRequired(false).build());
            generator.generateKeyPair();
        }
        KeyStore.PrivateKeyEntry entry=(KeyStore.PrivateKeyEntry)store.getEntry(ALIAS,null);
        if(entry==null)throw new IllegalStateException("Identidad del teléfono no disponible");
        return entry;
    }
    static byte[] proof(KeyStore.PrivateKeyEntry entry,byte[] key,byte[] hello,byte[] challenge,String id,String name)throws Exception{
        byte[] point=DeviceProof.publicPoint((ECPublicKey)entry.getCertificate().getPublicKey());
        byte[] signature=DeviceProof.sign(entry.getPrivateKey(),DeviceProof.message(key,hello,challenge,id,name));
        byte[] identity=new JSONObject().put("id",id).put("name",name).put("pk",DeviceProof.hex(point))
            .put("sig",DeviceProof.hex(signature)).toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);
        if(identity.length>484)throw new IllegalStateException("Identidad demasiado extensa");
        return identity;
    }
}
