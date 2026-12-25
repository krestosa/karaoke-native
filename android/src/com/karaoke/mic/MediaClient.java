package com.karaoke.mic;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.util.Base64;
import org.json.JSONObject;
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.security.MessageDigest;
import java.util.Arrays;
import javax.crypto.*;
import javax.crypto.spec.*;

final class MediaClient implements Runnable {
    interface Listener { void changed(Track track); default void connectionChanged(boolean online){} }
    static final class Track {
        final String title,artist,album,app,status;
        final Bitmap art;
        Track(JSONObject j){
            title=j.optString("title");artist=j.optString("artist");album=j.optString("album");
            app=j.optString("app");status=j.optString("status");
            Bitmap image=null;
            try{
                String value=j.optString("art");
                if(!value.isEmpty()&&value.length()<=108000){
                    byte[] bytes=Base64.decode(value,Base64.DEFAULT);
                    BitmapFactory.Options options=new BitmapFactory.Options();options.inJustDecodeBounds=true;
                    BitmapFactory.decodeByteArray(bytes,0,bytes.length,options);
                    if(options.outWidth>0&&options.outHeight>0&&options.outWidth<=256&&options.outHeight<=256)
                        image=BitmapFactory.decodeByteArray(bytes,0,bytes.length);
                }
            }catch(RuntimeException ignored){}
            art=image;
        }
    }
    private final String host;
    private final int port;
    private final byte[] key;
    private final Listener listener;
    private volatile boolean stopped;
    private volatile Socket socket;
    private final Thread worker;
    private final SecureRandom random=new SecureRandom();
    private boolean conditional=true;
    MediaClient(String host,int port,byte[] secret,Listener listener){
        this.host=host;this.port=port;this.listener=listener;
        try{key=hmac(secret,"karaoke-media-v1".getBytes(StandardCharsets.US_ASCII));}
        catch(Exception e){throw new IllegalStateException(e);}
        worker=new Thread(this,"Karaoke metadata");worker.start();
    }
    void stop(){stopped=true;Socket s=socket;if(s!=null)try{s.close();}catch(IOException ignored){}worker.interrupt();}
    private static byte[] hmac(byte[] key,byte[] data)throws Exception{
        Mac m=Mac.getInstance("HmacSHA256");m.init(new SecretKeySpec(key,"HmacSHA256"));return m.doFinal(data);
    }
    private static String hex(byte[] data){
        char[] out=new char[data.length*2],digits="0123456789abcdef".toCharArray();
        for(int i=0;i<data.length;i++){out[2*i]=digits[(data[i]>>>4)&15];out[2*i+1]=digits[data[i]&15];}
        return new String(out);
    }
    private static String line(InputStream in)throws IOException{
        ByteArrayOutputStream out=new ByteArrayOutputStream();
        while(out.size()<2048){int c=in.read();if(c<0)throw new EOFException();if(c==10)return out.toString("US-ASCII").trim();out.write(c);}
        throw new IOException("Header too large");
    }
    private byte[] fetch(byte[] digest)throws Exception{
        byte[] challenge=new byte[16];random.nextBytes(challenge);
        byte[] proof=challenge;
        String path="/media/"+hex(challenge)+"/";
        if(conditional&&digest!=null){
            proof=Arrays.copyOf(challenge,48);System.arraycopy(digest,0,proof,16,32);
            path+=hex(digest)+"/";
        }
        path+=hex(hmac(key,proof));
        try(Socket s=new Socket()){
            socket=s;if(stopped)throw new IOException("Stopped");
            InetAddress addr=InetAddress.getByName(host);if(!addr.isSiteLocalAddress())throw new IOException("Private LAN only");
            s.connect(new InetSocketAddress(addr,port),1800);s.setSoTimeout(1800);
            s.getOutputStream().write(("GET "+path+" HTTP/1.1\r\nHost: "+host+":"+port+"\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
            // Bound the entire response, not just each individual socket read.
            final long deadline=android.os.SystemClock.elapsedRealtime()+3000;
            InputStream in=new BufferedInputStream(new FilterInputStream(s.getInputStream()){
                private void check()throws IOException{
                    long remaining=deadline-android.os.SystemClock.elapsedRealtime();
                    if(stopped||remaining<=0)throw new SocketTimeoutException("Media deadline");
                    s.setSoTimeout((int)Math.min(1800,remaining));
                }
                @Override public int read()throws IOException{check();return super.read();}
                @Override public int read(byte[] b,int off,int len)throws IOException{check();return super.read(b,off,len);}
            });
            String status=line(in);
            if(status.startsWith("HTTP/1.1 403 ")&&conditional&&digest!=null){
                conditional=false;throw new UnsupportedOperationException("Legacy media server");
            }
            if(!status.startsWith("HTTP/1.1 200 "))throw new IOException("Media unavailable");
            int length=-1,total=0;
            for(;;){String header=line(in);total+=header.length()+2;if(total>8192)throw new IOException("Header too large");if(header.isEmpty())break;
                if(header.toLowerCase(java.util.Locale.ROOT).startsWith("content-length:")){if(length!=-1)throw new IOException("Duplicate length");length=Integer.parseInt(header.substring(15).trim());}}
            if(length<28||length>131100)throw new IOException("Invalid media length");
            byte[] body=new byte[length];new DataInputStream(in).readFully(body);
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");
            c.init(Cipher.DECRYPT_MODE,new SecretKeySpec(key,"AES"),new GCMParameterSpec(128,body,0,12));
            c.updateAAD(challenge);return c.doFinal(body,12,body.length-12);
        }finally{socket=null;}
    }
    @Override public void run(){
        byte[] digest=null;int failures=0;Boolean online=null;
        while(!stopped){
            try{
                byte[] bytes;
                try{bytes=fetch(digest);}catch(UnsupportedOperationException legacy){bytes=fetch(null);}
                if(bytes.length==0&&digest==null)throw new IOException("Unexpected empty media");
                if(bytes.length!=0){
                    byte[] next=MessageDigest.getInstance("SHA-256").digest(bytes);
                    if(!Arrays.equals(digest,next)){
                        Track t=new Track(new JSONObject(new String(bytes,StandardCharsets.UTF_8)));
                        digest=next;if(!stopped)listener.changed(t.title.isEmpty()?null:t);
                    }
                }
                failures=0;
                if(online!=Boolean.TRUE){online=true;if(!stopped)listener.connectionChanged(true);}
            }catch(Exception e){
                if(++failures>=2){
                    if(digest!=null){digest=null;if(!stopped)listener.changed(null);}
                    if(online!=Boolean.FALSE){online=false;if(!stopped)listener.connectionChanged(false);}
                }
            }
            try{Thread.sleep(2000);}catch(InterruptedException e){break;}
        }
    }
}
