package com.danielg.droiddeck.black;

import android.app.Service;
import android.content.res.AssetManager;
import android.content.Intent;
import android.os.Bundle;
import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import android.util.Log;
import java.io.File;
import java.io.IOException;
import android.os.ResultReceiver;

public final class PatternService extends Service {
    private static native String runProbe(AssetManager assets, boolean interactive, boolean queued, boolean cpu);
    private static native void crashLog(int fd);
    private static native String nativeCheck(boolean fatal);
    private static native void configureCache(String directory, String apk);
    private static native int cacheProgress();
    private static volatile byte[] managed;

    // Exercise ART both before and after installing the guest fault handlers.
    private static void checkArt() {
        for (int i = 0; i < 32768; ++i) {
            if ((i & 511) == 0) managed = new byte[65536];
            managed[0] = (byte)i;
        }
        managed = null;
        try {
            managed[0] = 1;
            throw new IllegalStateException("null access did not throw");
        } catch (NullPointerException expected) {
            System.gc();
        }
    }

    private String runJit(boolean cpu, boolean interactive, boolean queued) throws IOException {
        try (ParcelFileDescriptor log = ParcelFileDescriptor.open(new File(getFilesDir(), "black.log"),
                ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_WRITE_ONLY
                | ParcelFileDescriptor.MODE_APPEND)) {
            crashLog(log.getFd());
        }
        if (!cpu) return runProbe(getAssets(), interactive, queued, false);
        checkArt();
        String diagnostic = nativeCheck(Probe.CRASH_TEST && !queued);
        String report = runProbe(getAssets(), false, false, true);
        checkArt();
        Log.i("BlackJIT", diagnostic + " art=ok " + report);
        return diagnostic + "\n" + report;
    }
    private static native String runPattern();
    private boolean running;

    private String runWithProgress(ResultReceiver reply, boolean cpu, boolean interactive,
                                   boolean queued) throws IOException {
        configureCache(getNoBackupFilesDir().getAbsolutePath(), getPackageCodePath());
        android.os.Handler handler = new android.os.Handler(getMainLooper());
        Runnable progress = new Runnable() {
            private int last = -1;
            @Override public void run() {
                int value = cacheProgress();
                if (value != last && value != -1) {
                    Bundle data = new Bundle();
                    String status = value < 0 ? "Ejecución sin caché" :
                        value == 100 ? "Código preparado" : "Preparando código · " + value + " %";
                    data.putString("report", status);
                    reply.send(1, data);
                }
                last = value;
                handler.postDelayed(this, 200);
            }
        };
        handler.post(progress);
        try {
            return runJit(cpu, interactive, queued);
        } finally {
            handler.post(() -> handler.removeCallbacks(progress));
        }
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @SuppressWarnings("deprecation")
    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (running) return START_NOT_STICKY;
        running = true;
        ResultReceiver reply = intent.getParcelableExtra("reply");
        boolean jit = intent.getBooleanExtra("jit", false);
        boolean cpu = intent.getBooleanExtra("cpu", false);
        boolean interactive = intent.getBooleanExtra("interactive", false);
        boolean queued = intent.getBooleanExtra("queued", false);
        new Thread(null, () -> {
            Bundle data = new Bundle();
            try {
                System.loadLibrary(jit ? "black" : "pattern");
                data.putString("report", jit ? runWithProgress(reply, cpu, interactive, queued) : runPattern());
            } catch (UnsatisfiedLinkError | IOException error) {
                data.putString("report", error.getMessage());
            }
            getMainExecutor().execute(() -> {
                reply.send(0, data);
                running = false;
                stopSelf();
            });
        }, jit ? "Black JIT" : "Black pattern", 4L << 20).start();
        return START_NOT_STICKY;
    }
}
