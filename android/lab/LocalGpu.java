package com.danielg.droiddeck.black;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.os.Looper;
import android.os.Parcel;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.ResultReceiver;
import android.system.Os;
import android.system.OsConstants;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

// Lab-only app_process entry point. Binder bootstraps a single connected socket.
// The game replaces this VM and never calls Java or Binder on its render path.
public final class LocalGpu {
    static final String PACKAGE = "com.danielg.droiddeck.black";
    static final String ACTION = PACKAGE + ".lab.PRESENT";

    private static final class Offer extends ResultReceiver {
        final CountDownLatch ready = new CountDownLatch(1);
        IBinder service;
        int uid;

        Offer() { super(null); }

        @Override protected void onReceiveResult(int code, Bundle data) {
            uid = Binder.getCallingUid();
            service = data.getBinder("service");
            ready.countDown();
        }

        ParcelFileDescriptor connect() throws Exception {
            if (!ready.await(8, TimeUnit.SECONDS) || service == null)
                throw new IllegalStateException("Black lab display unavailable");
            Parcel request = Parcel.obtain(), reply = Parcel.obtain();
            try {
                request.writeInterfaceToken(ACTION);
                if (!service.transact(IBinder.FIRST_CALL_TRANSACTION, request, reply, 0))
                    throw new IllegalStateException("Black lab connection rejected");
                reply.readException();
                return reply.readFileDescriptor();
            } finally {
                request.recycle();
                reply.recycle();
            }
        }
    }

    private static Context caller() throws Exception {
        // app_process starts without an Application. Attribute the PendingIntent to
        // the actual launching package, including when invoked by the shell.
        Looper.prepareMainLooper();
        Class<?> thread = Class.forName("android.app.ActivityThread");
        Object main = thread.getMethod("systemMain").invoke(null);
        Context system = (Context)thread.getMethod("getSystemContext").invoke(main);
        String[] packages = system.getPackageManager().getPackagesForUid(Process.myUid());
        if (packages == null || packages.length == 0)
            throw new IllegalStateException("Missing Android launcher package");
        return system.createPackageContext(packages[0], 0);
    }

    public static void main(String[] args) throws Exception {
        if (args.length < 2 || !"/system/bin/linker64".equals(args[0]))
            throw new IllegalArgumentException("Expected linker64 and Black executable");
        Offer offer = new Offer();
        Intent intent = new Intent(ACTION).setPackage(PACKAGE)
                .addFlags(Intent.FLAG_RECEIVER_REGISTERED_ONLY | Intent.FLAG_RECEIVER_FOREGROUND)
                .putExtra("offer", offer);
        PendingIntent.getBroadcast(caller(), Process.myPid(), intent,
                PendingIntent.FLAG_ONE_SHOT | PendingIntent.FLAG_IMMUTABLE).send();
        try (ParcelFileDescriptor socket = offer.connect()) {
            if (socket == null) throw new IllegalStateException("Missing Black display socket");
            Os.unsetenv("CLASSPATH");
            Os.setenv("BLACK_PRESENT_UID", Integer.toString(offer.uid), true);
            int fd = Os.fcntlInt(socket.getFileDescriptor(), OsConstants.F_DUPFD, 3);
            Os.setenv("BLACK_PRESENT_FD", Integer.toString(fd), true);
            Os.execv(args[0], args);
        }
    }
}
