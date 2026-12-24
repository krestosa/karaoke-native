package com.karaoke.mic;

import java.net.URI;
import java.util.HashMap;
import java.util.Map;

final class PairingLink {
    final String host;
    final int port;
    final byte[] secret;
    private PairingLink(String host,int port,byte[] secret){this.host=host;this.port=port;this.secret=secret;}
    static PairingLink parse(String text){
        URI uri=URI.create(text.trim());
        if(uri.getRawUserInfo()!=null)throw new IllegalArgumentException();
        String host,key,port;
        if("http".equals(uri.getScheme())&&"/join".equals(uri.getRawPath())&&uri.getRawQuery()==null){
            host=uri.getHost();port=Integer.toString(uri.getPort());key=uri.getRawFragment();
        }else if("karaokemic".equals(uri.getScheme())&&"join".equals(uri.getHost())&&uri.getPort()==-1&&uri.getRawFragment()==null&&(uri.getRawPath()==null||uri.getRawPath().isEmpty()||"/".equals(uri.getRawPath()))){
            Map<String,String> fields=new HashMap<>();
            String query=uri.getRawQuery();
            if(query==null)throw new IllegalArgumentException();
            for(String field:query.split("&",-1)){
                String[] item=field.split("=",2);
                if(item.length!=2||fields.put(item[0],item[1])!=null)throw new IllegalArgumentException();
            }
            if(fields.size()!=3)throw new IllegalArgumentException();
            host=fields.get("host");port=fields.get("port");key=fields.get("key");
        }else throw new IllegalArgumentException();
        if(host==null||!host.matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}")||key==null||!key.matches("[0-9a-fA-F]{64}")||port==null||!port.matches("[0-9]{1,5}"))throw new IllegalArgumentException();
        String[] ip=host.split("\\.");
        for(String x:ip)if(Integer.parseInt(x)>255||(x.length()>1&&x.startsWith("0")))throw new IllegalArgumentException();
        int a=Integer.parseInt(ip[0]),b=Integer.parseInt(ip[1]);
        if(a!=10&&!(a==172&&b>=16&&b<=31)&&!(a==192&&b==168))throw new IllegalArgumentException();
        int prt=Integer.parseInt(port);if(prt<1||prt>65535)throw new IllegalArgumentException();
        byte[] secret=new byte[32];for(int i=0;i<32;i++)secret[i]=(byte)Integer.parseInt(key.substring(i*2,i*2+2),16);
        return new PairingLink(host,prt,secret);
    }
}
