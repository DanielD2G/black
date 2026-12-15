package com.danielg.droiddeck.black;

import android.app.Service;
import android.content.res.AssetManager;
import android.content.Intent;
import android.os.Bundle;
import android.os.IBinder;
import android.os.ResultReceiver;

public final class PatternService extends Service {
    private static native String runProbe(AssetManager assets, boolean interactive, boolean queued);
    private static native String runPattern();
    private boolean running;

    @Override public IBinder onBind(Intent intent) { return null; }

    @SuppressWarnings("deprecation")
    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (running) return START_NOT_STICKY;
        running = true;
        ResultReceiver reply = intent.getParcelableExtra("reply");
        boolean jit = intent.getBooleanExtra("jit", false);
        boolean interactive = intent.getBooleanExtra("interactive", false);
        boolean queued = intent.getBooleanExtra("queued", false);
        new Thread(null, () -> {
            Bundle data = new Bundle();
            try {
                System.loadLibrary(jit ? "black" : "pattern");
                data.putString("report", jit ? runProbe(getAssets(), interactive, queued) : runPattern());
            } catch (UnsatisfiedLinkError error) {
                data.putString("report", error.getMessage());
            }
            reply.send(0, data);
            getMainExecutor().execute(() -> {
                running = false;
                stopSelf();
            });
        }, jit ? "Black JIT" : "Black pattern", 4L << 20).start();
        return START_NOT_STICKY;
    }
}
