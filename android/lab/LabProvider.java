package com.danielg.droiddeck.black;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;

public final class LabProvider extends ContentProvider {
    static final LabGate GATE = new LabGate(Process.SHELL_UID);
    private final Handler timer = new Handler(Looper.getMainLooper());

    @Override public boolean onCreate() {
        BlackActivity.External.onLost = GATE::revoke;
        return true;
    }

    @Override public Bundle call(String method, String arg, Bundle unused) {
        int uid = Binder.getCallingUidOrThrow();
        if (uid != Process.SHELL_UID || (unused != null && !unused.isEmpty()))
            throw new SecurityException();
        Bundle result = new Bundle();
        synchronized (GATE) {
            if ("prepare".equals(method) && arg == null) {
                if (!BlackActivity.External.ready || !GATE.idle()) {
                    result.putString("result", "pending");
                    return result;
                }
                GATE.arm(new LabSession());
            }
            if (!BlackActivity.External.ready) throw new SecurityException();
            String value = GATE.request(uid, SystemClock.elapsedRealtime(), method, arg);
            if ("prepare".equals(method)) {
                timer.postDelayed(() -> GATE.expire(value), LabGate.WAIT_MS);
            }
            result.putString("result", value);
        }
        return result;
    }

    @Override public String getType(Uri uri) { return null; }
    @Override public Cursor query(Uri u, String[] c, String s, String[] a, String o) {
        throw new SecurityException();
    }
    @Override public int delete(Uri u, String s, String[] a) { throw new SecurityException(); }
    @Override public Uri insert(Uri u, ContentValues v) { throw new SecurityException(); }
    @Override public int update(Uri u, ContentValues v, String s, String[] a) {
        throw new SecurityException();
    }
}
