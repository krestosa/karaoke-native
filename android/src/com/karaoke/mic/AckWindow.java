package com.karaoke.mic;

// Bounded history; an ACK for overwritten or expired audio cannot renew liveness.
final class AckWindow {
    private final int[] sequence=new int[256];
    private final long[] time=new long[256];
    AckWindow(){reset();}
    synchronized void reset(){java.util.Arrays.fill(sequence,-1);java.util.Arrays.fill(time,0);}
    synchronized void record(int seq,long now){int i=seq&255;sequence[i]=seq;time[i]=now;}
    synchronized long age(int seq,long now){
        int i=seq&255;
        if(seq<0||sequence[i]!=seq||now<time[i])return -1;
        long age=now-time[i];
        return age<=2000000000L?age:-1;
    }
}
