package com.karaoke.mic;
public final class AckWindowTest {
    public static void main(String[] args){
        AckWindow a=new AckWindow();
        check(a.age(0,0)==-1);
        a.record(0,100);check(a.age(0,100)==0);check(a.age(0,99)==-1);
        check(a.age(0,2000000100L)==2000000000L);
        check(a.age(0,2000000101L)==-1);
        a.record(256,300);check(a.age(0,301)==-1);check(a.age(256,301)==1);
        a.reset();check(a.age(256,301)==-1);check(a.age(-1,301)==-1);
        System.out.println("ACK_WINDOW_STALE_OVERWRITE_RESET=PASS");
    }
    static void check(boolean ok){if(!ok)throw new AssertionError("ACK window");}
}
