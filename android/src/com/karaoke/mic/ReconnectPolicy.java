package com.karaoke.mic;
final class ReconnectPolicy {
    private ReconnectPolicy(){}
    static boolean allows(long lastAck,long now,int retries){
        return lastAck>=0&&now>=lastAck&&now-lastAck<20000&&retries>=0&&retries<3;
    }
}
