package com.danielg.droiddeck.black;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Parcel;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.ResultReceiver;
import android.os.SystemClock;
import java.io.IOException;

public final class LabProvider extends ContentProvider {
    static final LabGate GATE = new LabGate(Process.SHELL_UID);
    private final Handler timer = new Handler(Looper.getMainLooper());

    private static native int connectDisplay();

    private boolean allowed(int uid) {
        if (uid == Process.SHELL_UID || uid == Process.myUid()) return true;
        PackageManager pm = getContext().getPackageManager();
        for (String name : new String[]{"com.danielg.droiddeck", "com.droiddeck.launcher"}) {
            try {
                if (pm.getPackageUid(name, 0) == uid) return true;
            } catch (PackageManager.NameNotFoundException missing) {
                // The launcher is optional.
            }
        }
        return false;
    }

    // The broadcast only advertises the endpoint. Authenticate the actual caller
    // on the Binder thread before opening the same-UID screen channel.
    private final Binder display = new Binder() {
        @Override protected boolean onTransact(int code, Parcel request, Parcel reply, int flags) {
            if (code != FIRST_CALL_TRANSACTION || reply == null) return false;
            request.enforceInterface(LocalGpu.ACTION);
            int uid = Binder.getCallingUidOrThrow();
            long identity = Binder.clearCallingIdentity();
            try {
                if (!allowed(uid) || !BlackActivity.External.ready || !GATE.idle())
                    throw new SecurityException("Black display unavailable");
                System.loadLibrary("black");
                int fd = connectDisplay();
                if (fd < 0) throw new IllegalStateException("Black display connection failed");
                try (ParcelFileDescriptor socket = ParcelFileDescriptor.adoptFd(fd)) {
                    reply.writeNoException();
                    reply.writeFileDescriptor(socket.getFileDescriptor());
                } catch (IOException error) {
                    throw new IllegalStateException(error);
                }
                return true;
            } finally {
                Binder.restoreCallingIdentity(identity);
            }
        }
    };

    @Override public boolean onCreate() {
        BlackActivity.External.onLost = GATE::revoke;
        BroadcastReceiver receiver = new BroadcastReceiver() {
            @Override public void onReceive(Context context, Intent intent) {
                if (!LocalGpu.ACTION.equals(intent.getAction()) || !BlackActivity.External.ready)
                    return;
                Object offer = intent.getParcelableExtra("offer");
                if (offer instanceof ResultReceiver) {
                    Bundle data = new Bundle();
                    data.putBinder("service", display);
                    ((ResultReceiver)offer).send(0, data);
                }
            }
        };
        IntentFilter filter = new IntentFilter(LocalGpu.ACTION);
        if (Build.VERSION.SDK_INT >= 33)
            getContext().registerReceiver(receiver, filter, Context.RECEIVER_EXPORTED);
        else
            getContext().registerReceiver(receiver, filter);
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
