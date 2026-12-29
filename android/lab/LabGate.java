package com.danielg.droiddeck.black;

final class LabGate {
    interface Session {
        String prepare();
        void enqueueConnect(int loopbackPort, String publicKey);
        void close();
    }
    static final long WAIT_MS = 15_000;
    private final int shellUid;
    private Session session;
    private String publicKey;
    private long expires;
    private boolean used;
    LabGate(int shellUid) {
        this.shellUid = shellUid;
    }
    synchronized boolean idle() { return session == null; }
    synchronized void arm(Session next) {
        if (session != null || next == null) throw new IllegalStateException();
        session = next;
    }
    synchronized void revoke() {
        Session old = session;
        session = null;
        publicKey = null;
        used = false;
        if (old != null) old.close();
    }
    synchronized void finished(Session ended) {
        if (ended == session) revoke();
    }
    synchronized void expire(String issued) {
        if (issued.equals(publicKey) && !used) revoke();
    }
    private static boolean validKey(String key) {
        if (key == null || key.length() != 64) return false;
        boolean nonzero = false;
        for (int i = 0; i < 64; i++) {
            char c = key.charAt(i);
            if (!(c >= '0' && c <= '9' || c >= 'a' && c <= 'f')) return false;
            nonzero |= c != '0';
        }
        return nonzero;
    }
    synchronized String request(int uid, long now, String method, String arg) {
        if (uid != shellUid || session == null || used) throw new SecurityException();
        if ("prepare".equals(method) && publicKey == null && arg == null) {
            String key = session.prepare();
            if (!validKey(key)) {
                revoke();
                throw new IllegalStateException();
            }
            expires = now + WAIT_MS;
            publicKey = key;
            return key;
        }
        if (!"connect".equals(method) || publicKey == null) throw new SecurityException();
        if (now >= expires) {
            revoke();
            throw new SecurityException();
        }
        if (arg == null || arg.length() < 132 || arg.length() > 133 ||
                !arg.startsWith(publicKey)) throw new SecurityException();
        String peer = arg.substring(64, 128);
        if (!validKey(peer) || peer.equals(publicKey)) throw new SecurityException();
        int port = 0;
        if (arg.charAt(128) == '0') throw new SecurityException();
        for (int i = 128; i < arg.length(); i++) {
            int digit = arg.charAt(i) - '0';
            if (digit < 0 || digit > 9) throw new SecurityException();
            port = port * 10 + digit;
        }
        if (port < 1024 || port > 65535) throw new SecurityException();
        used = true;
        try {
            session.enqueueConnect(port, peer);
        } catch (RuntimeException error) {
            revoke();
            throw error;
        }
        return "ok";
    }
}
