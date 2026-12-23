package com.danielg.droiddeck.black;

import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Canvas;
import android.graphics.Color;
import android.content.Intent;
import android.hardware.input.InputManager;
import android.hardware.display.DisplayManager;
import android.util.Log;
import android.os.Handler;
import android.os.Looper;
import android.os.ResultReceiver;
import android.widget.*;
import android.os.Bundle;
import android.view.*;

public final class BlackActivity extends Activity implements SurfaceHolder.Callback,
        InputManager.InputDeviceListener {
    private static native void serve();
    private static native void display(Surface surface, int w, int h, int primary, int alternate);
    private static native void refresh(float requested, long period);
    private static native void vsync(long timestamp);
    private static native void controller(boolean connected, boolean hasTouch, int buttons, short lx, short ly,
                                          short rx, short ry, int lt, int rt);
    static {
        System.loadLibrary("screen");
        new Thread(BlackActivity::serve, "Black display").start();
    }

    private static final Handler main = new Handler(Looper.getMainLooper());
    private static BlackActivity foreground;
    private SurfaceView screen;
    private LinearLayout panel;
    private TextView status;
    private Button test, cpu, probe, triangle, selected;

    private TextView label(String text, int size, int color) {
        TextView v = new TextView(this);
        v.setText(text);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setGravity(Gravity.CENTER);
        panel.addView(v);
        return v;
    }

    private final DisplayManager.DisplayListener modes = new DisplayManager.DisplayListener() {
        @Override public void onDisplayChanged(int id) {
            Display d = screen.getDisplay();
            if (d != null && d.getDisplayId() == id) updateMode();
        }
        @Override public void onDisplayAdded(int id) {}
        @Override public void onDisplayRemoved(int id) {}
    };

    private boolean pacing;
    private int preferredFps;
    private final Choreographer.FrameCallback clock = new Choreographer.FrameCallback() {
        @Override public void doFrame(long time) {
            if (!pacing) return;
            vsync(time);
            Choreographer.getInstance().postFrameCallback(this);
        }
    };

    private void updateMode() {
        Display d = screen.getDisplay();
        if (d == null) return;
        Display.Mode mode = d.getMode();
        Log.i("BlackScreen", "mode=" + mode.getModeId() + " refresh=" + d.getRefreshRate()
                + " alternatives=" + java.util.Arrays.toString(mode.getAlternativeRefreshRates()));
        if (!pacing) return;
        Display.Mode best = mode;
        for (Display.Mode candidate : d.getSupportedModes()) {
            if (candidate.getPhysicalWidth() != mode.getPhysicalWidth() ||
                    candidate.getPhysicalHeight() != mode.getPhysicalHeight()) continue;
            float hz = candidate.getRefreshRate(), current = best.getRefreshRate();
            // Prefer an exact mode, then the lowest mode that can sustain the
            // request. If none can, keep the highest native-resolution rate.
            if (preferredFps == 0 || current + 0.5f < preferredFps) {
                if (hz > current) best = candidate;
            } else if (hz + 0.5f >= preferredFps && hz < current) best = candidate;
        }
        WindowManager.LayoutParams params = getWindow().getAttributes();
        if (params.preferredDisplayModeId != best.getModeId()) {
            params.preferredDisplayModeId = best.getModeId();
            getWindow().setAttributes(params);
        }
        // Pace against the mode Android actually grants.
        refresh(best.getRefreshRate(), Math.round(1e9 / d.getRefreshRate()));
    }

    private void stopPacing() {
        if (!pacing) return;
        pacing = false;
        Choreographer.getInstance().removeFrameCallback(clock);
        refresh(0, 0);
        WindowManager.LayoutParams params = getWindow().getAttributes();
        params.preferredDisplayModeId = 0;
        getWindow().setAttributes(params);
    }

    private static void session(boolean playing, boolean local, int preferredFps) {
        if (local) External.setActive(playing);
        main.post(() -> {
            BlackActivity a = foreground;
            if (a == null) return;
            a.screen.setKeepScreenOn(playing);
            a.panel.setVisibility(playing ? View.GONE : View.VISIBLE);
            DisplayManager dm = a.getSystemService(DisplayManager.class);
            a.preferredFps = preferredFps;
            if (playing) {
                if (local && !a.pacing) {
                    a.pacing = true;
                    Choreographer.getInstance().postFrameCallback(a.clock);
                }
                a.updateMode();
                dm.registerDisplayListener(a.modes, main);
            } else {
                dm.unregisterDisplayListener(a.modes);
                a.stopPacing();
                a.clearTouch();
                a.report();
                a.selected.requestFocus();
            }
        });
    }

    private void startTest(Button choice, boolean queued) {
        if (panel.getVisibility() != View.VISIBLE || !test.isEnabled() || External.active) return;
        selected = choice;
        test.setEnabled(false);
        cpu.setEnabled(false);
        probe.setEnabled(false);
        triangle.setEnabled(false);
        ResultReceiver reply = new ResultReceiver(main) {
            @Override protected void onReceiveResult(int code, Bundle data) {
                if (isDestroyed()) return;
                status.setText(data.getString("report"));
                if (code == 1) return;
                test.setEnabled(true);
                cpu.setEnabled(true);
                probe.setEnabled(true);
                triangle.setEnabled(true);
                selected.requestFocus();
            }
        };
        startService(new Intent(this, PatternService.class)
                .putExtra("reply", reply).putExtra("jit", choice != test)
                .putExtra("cpu", choice == cpu).putExtra("interactive", choice == triangle).putExtra("queued", queued));
    }

    private Button action(String text) {
        Button button = new Button(this);
        button.setText(text);
        button.setAllCaps(false);
        button.setFocusable(true);
        button.setOnClickListener(v -> startTest(button, true));
        panel.addView(button);
        return button;
    }

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        screen = new SurfaceView(this);
        screen.getHolder().addCallback(this);
        FrameLayout root = new FrameLayout(this);
        root.addView(screen);
        panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setGravity(Gravity.CENTER);
        root.addView(panel);
        label("DroidDeck Black", 25, Color.WHITE);
        status = label("Esperando al juego", 16, 0xffbcbfc6);
        int gap = (int)(getResources().getDisplayMetrics().density * 16);
        status.setPadding(gap, gap, gap, gap);
        selected = test = action("Probar pantalla y mando");
        test.setFocusedByDefault(true);
        cpu = action("Probar CPU x64 y memoria");
        if (Probe.CRASH_TEST) {
            cpu.setOnLongClickListener(v -> {
                startTest(cpu, false);
                return true;
            });
        }
        probe = action("Ejecutar prueba x64 de Direct3D 12");
        triangle = action("Mover triángulo x64 de Direct3D " + Probe.API);
        triangle.setOnLongClickListener(v -> {
            startTest(triangle, false);
            return true;
        });
        label("Toca para B · Mantén pulsado para A", 13, 0xffbcbfc6);
        setContentView(root);
        test.requestFocus();
        WindowInsetsController insets = getWindow().getInsetsController();
        insets.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        insets.hide(WindowInsets.Type.systemBars());
    }

    private int uid(String name) {
        try {
            return getPackageManager().getApplicationInfo(name, 0).uid;
        } catch (PackageManager.NameNotFoundException missing) {
            return -1;
        }
    }

    @Override public void surfaceCreated(SurfaceHolder holder) {}
    @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        Canvas c = holder.lockHardwareCanvas();
        try {
            c.drawColor(Color.BLACK);
        } finally {
            holder.unlockCanvasAndPost(c);
        }
        display(holder.getSurface(), width, height, uid("com.danielg.droiddeck"),
                uid("com.droiddeck.launcher"));
        External.available(hasWindowFocus() && foreground == this);
    }
    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        External.available(false);
        display(null, 0, 0, -1, -1);
    }

    static final class External {
        static volatile boolean ready, active;
        static volatile Runnable onLost;
        static void setActive(boolean enabled) {
            active = enabled;
            main.post(() -> {
                BlackActivity a = foreground;
                if (a != null) {
                    a.clearTouch();
                    a.report();
                }
            });
        }
        static void available(boolean visible) {
            ready = visible;
            if (!visible && onLost != null) onLost.run();
        }
    }

    private int keys, hat, lt, rt;
    private short lx, ly, rx, ry;
    private boolean connected;
    private boolean touching;
    private short touchX, touchY;
    private int touchButtons;
    private boolean hasTouch;
    private void clearTouch() {
        touching = false;
        touchButtons = 0;
        touchX = touchY = 0;
    }

    private void report() {
        boolean available = connected || (External.active && hasTouch) || touching;
        controller(available, hasTouch, keys | hat | touchButtons, touching ? touchX : lx,
                   touching ? touchY : ly, rx, ry, lt, rt);
    }

    @Override public boolean onTouchEvent(MotionEvent e) {
        if ((!External.active && selected != triangle) || panel.getVisibility() != View.GONE)
            return super.onTouchEvent(e);
        int action = e.getActionMasked();
        clearTouch();
        if (action != MotionEvent.ACTION_UP && action != MotionEvent.ACTION_CANCEL) {
            if (External.active) {
                for (int i = 0; i < e.getPointerCount(); ++i) {
                    if (action == MotionEvent.ACTION_POINTER_UP && i == e.getActionIndex()) continue;
                    float x = e.getX(i) / screen.getWidth();
                    float y = e.getY(i) / screen.getHeight();
                    if (x < .5f) {
                        touching = true;
                        touchX = stick((x - .25f) * 5);
                        touchY = stick((.5f - y) * 3);
                    } else {
                        touchButtons |= y < .5f ? 0x2000 : 0x1000;
                    }
                }
            } else {
                touching = true;
                touchButtons = 0x1000;
                touchX = stick(e.getX() * 2 / screen.getWidth() - 1);
                touchY = stick(1 - e.getY() * 2 / screen.getHeight());
            }
        }
        report();
        return true;
    }

    private void devices() {
        connected = false;
        for (int id : InputDevice.getDeviceIds()) {
            InputDevice d = InputDevice.getDevice(id);
            if (d != null && !d.isVirtual() && (d.supportsSource(InputDevice.SOURCE_GAMEPAD) ||
                    d.supportsSource(InputDevice.SOURCE_JOYSTICK))) {
                connected = true;
                break;
            }
        }
        if (!connected) {
            keys = hat = lt = rt = 0;
            lx = ly = rx = ry = 0;
        }
        report();
    }
    @Override protected void onStart() {
        super.onStart();
        foreground = this;
        hasTouch = getPackageManager().hasSystemFeature(android.content.pm.PackageManager.FEATURE_TOUCHSCREEN);
        panel.setVisibility(View.VISIBLE);
        test.requestFocus();
        getSystemService(InputManager.class).registerInputDeviceListener(this, null);
        devices();
    }
    @Override protected void onStop() {
        if (foreground == this) {
            External.available(false);
            foreground = null;
        }
        screen.setKeepScreenOn(false);
        stopPacing();
        getSystemService(DisplayManager.class).unregisterDisplayListener(modes);
        getSystemService(InputManager.class).unregisterInputDeviceListener(this);
        super.onStop();
    }
    @Override public void onInputDeviceAdded(int id) { devices(); }
    @Override public void onInputDeviceRemoved(int id) { devices(); }
    @Override public void onInputDeviceChanged(int id) { devices(); }

    @Override public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        External.available(focus && foreground == this && screen.getHolder().getSurface().isValid());
        if (!focus) {
            clearTouch();
            keys = hat = lt = rt = 0;
            lx = ly = rx = ry = 0;
            report();
        }
    }

    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        if (!e.isFromSource(InputDevice.SOURCE_GAMEPAD) && !e.isFromSource(InputDevice.SOURCE_DPAD))
            return super.dispatchKeyEvent(e);
        if (panel.getVisibility() == View.VISIBLE) {
            if (e.getKeyCode() != KeyEvent.KEYCODE_BUTTON_A)
                return super.dispatchKeyEvent(e);
            if (e.getAction() == KeyEvent.ACTION_UP)
                (triangle.hasFocus() ? triangle : cpu.hasFocus() ? cpu : probe.hasFocus() ? probe : test).performClick();
            return true;
        }
        int bit;
        switch (e.getKeyCode()) {
            case KeyEvent.KEYCODE_DPAD_UP: bit = 1; break;
            case KeyEvent.KEYCODE_DPAD_DOWN: bit = 2; break;
            case KeyEvent.KEYCODE_DPAD_LEFT: bit = 4; break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: bit = 8; break;
            case KeyEvent.KEYCODE_BUTTON_START: bit = 16; break;
            case KeyEvent.KEYCODE_BUTTON_SELECT: bit = 32; break;
            case KeyEvent.KEYCODE_BUTTON_THUMBL: bit = 64; break;
            case KeyEvent.KEYCODE_BUTTON_THUMBR: bit = 128; break;
            case KeyEvent.KEYCODE_BUTTON_L1: bit = 256; break;
            case KeyEvent.KEYCODE_BUTTON_R1: bit = 512; break;
            case KeyEvent.KEYCODE_BUTTON_A: bit = 4096; break;
            case KeyEvent.KEYCODE_BUTTON_B: bit = 8192; break;
            case KeyEvent.KEYCODE_BUTTON_X: bit = 16384; break;
            case KeyEvent.KEYCODE_BUTTON_Y: bit = 32768; break;
            default: return super.dispatchKeyEvent(e);
        }
        keys = e.getAction() == KeyEvent.ACTION_DOWN ? keys | bit : keys & ~bit;
        report();
        return true;
    }

    private static short stick(float v) {
        return (short)Math.round(32767 * Math.max(-1f, Math.min(1f, v)));
    }
    @Override public boolean onGenericMotionEvent(MotionEvent e) {
        if (!e.isFromSource(InputDevice.SOURCE_JOYSTICK))
            return super.onGenericMotionEvent(e);
        lx = stick(e.getAxisValue(MotionEvent.AXIS_X));
        ly = stick(-e.getAxisValue(MotionEvent.AXIS_Y));
        rx = stick(e.getAxisValue(MotionEvent.AXIS_Z));
        ry = stick(-e.getAxisValue(MotionEvent.AXIS_RZ));
        lt = Math.round(255 * e.getAxisValue(MotionEvent.AXIS_LTRIGGER));
        rt = Math.round(255 * e.getAxisValue(MotionEvent.AXIS_RTRIGGER));
        float x = e.getAxisValue(MotionEvent.AXIS_HAT_X), y = e.getAxisValue(MotionEvent.AXIS_HAT_Y);
        hat = (x < -.5f ? 4 : x > .5f ? 8 : 0) | (y < -.5f ? 1 : y > .5f ? 2 : 0);
        report();
        return true;
    }
}
