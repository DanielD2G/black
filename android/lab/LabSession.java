package com.danielg.droiddeck.black;

final class LabSession implements LabGate.Session {
    private static native int issue(byte[] local);
    private static native void cancel(byte[] local);
    private static native int receive(byte[] local, byte[] peer, int port);

    static { System.loadLibrary("black"); }

    private final byte[] key = new byte[32];

    @Override public String prepare() {
        if (issue(key) != 0) return null;
        StringBuilder result = new StringBuilder(64);
        for (byte b : key) {
            result.append(Character.forDigit((b >> 4) & 15, 16));
            result.append(Character.forDigit(b & 15, 16));
        }
        return result.toString();
    }
    @Override public void enqueueConnect(int port, String hex) {
        byte[] peer = new byte[32];
        for (int i = 0; i < 32; i++) {
            peer[i] = (byte)Integer.parseInt(hex.substring(i * 2, i * 2 + 2), 16);
        }
        BlackActivity.External.setActive(true);
        new Thread(() -> {
            try {
                int rc = receive(key, peer, port);
                android.util.Log.i("BlackLab", "display status=" + rc);
            } finally {
                LabProvider.GATE.finished(this);
            }
        }, "Black local GPU").start();
    }
    @Override public void close() {
        BlackActivity.External.setActive(false);
        cancel(key);
    }
}
