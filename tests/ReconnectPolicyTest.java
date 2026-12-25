package com.karaoke.mic;
public final class ReconnectPolicyTest {
    public static void main(String[] args){
        check(!ReconnectPolicy.allows(-1,0,0));
        check(!ReconnectPolicy.allows(100,99,0));
        check(ReconnectPolicy.allows(100,100,0));
        check(ReconnectPolicy.allows(100,20099,2));
        check(!ReconnectPolicy.allows(100,20100,0));
        check(!ReconnectPolicy.allows(100,101,3));
        check(!ReconnectPolicy.allows(100,101,-1));
        System.out.println("BOUNDED_RECONNECT_POLICY=PASS");
    }
    static void check(boolean ok){if(!ok)throw new AssertionError("Reconnect boundary");}
}
