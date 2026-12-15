package com.danielg.droiddeck.black;

public final class LabGateTest {
    private static final String APK = "b".repeat(64), VM = "a".repeat(64);
    private static final int SHELL = 2000;
    private static final LabGate test = new LabGate(SHELL);
    private static int denied;
    private static void reject(int id, long now, String op, String args) {
        try {
            test.request(id, now, op, args);
            throw new AssertionError();
        } catch (SecurityException expected) {
            denied++;
        }
    }
    private static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }
    private static final class Stub implements LabGate.Session {
        int started, closed;
        @Override public String prepare() { return APK; }
        @Override public void enqueueConnect(int port, String key) {
            check(port == 35687 && VM.equals(key));
            started++;
        }
        @Override public void close() { closed++; }
    }
    public static void main(String[] args) {
        String valid = APK + VM + "35687";
        reject(SHELL, 0, "prepare", null);
        Stub one = new Stub();
        test.arm(one);
        reject(10321, 0, "prepare", null);
        reject(0, 0, "prepare", null);
        reject(SHELL, 0, "connect", valid);
        reject(SHELL, 0, "unknown", null);
        check(APK.equals(test.request(SHELL, 1, "prepare", null)));
        reject(SHELL, 1, "prepare", null);
        reject(10321, 1, "connect", valid);
        for (String key : new String[]{null, "", VM + APK + "35687", APK + APK + "35687",
                APK + "0".repeat(64) + "35687", APK + "z".repeat(64) + "35687",
                APK + VM + "65536", APK + VM + "1023", APK + VM + "-1234", APK + VM + "00001",
                APK + VM + "35687x", APK + VM + "localhost"}) {
            reject(SHELL, 1, "connect", key);
        }
        check(one.started == 0 && one.closed == 0);
        check("ok".equals(test.request(SHELL, 12, "connect", valid)));
        reject(SHELL, 12, "connect", valid);
        reject(SHELL, 12, "prepare", null);
        test.expire(APK);
        check(one.started == 1 && one.closed == 0);
        test.revoke();
        test.revoke();
        check(one.closed == 1);
        Stub two = new Stub();
        test.arm(two);
        test.request(SHELL, 100, "prepare", null);
        reject(SHELL, 100 + LabGate.WAIT_MS, "connect", valid);
        check(two.closed == 1 && two.started == 0);
        test.arm(two);
        test.request(SHELL, 200, "prepare", null);
        test.expire(VM);
        check(two.closed == 1);
        test.expire(APK);
        check(two.closed == 2);
        reject(SHELL, 201, "connect", valid);
        System.out.println("LabGate valid launch=1, rejected=" + denied + ", cleanup=ok");
    }
}
