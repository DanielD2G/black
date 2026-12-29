#pragma once
#include "feedback.h"

#include <jni.h>
#include <pthread.h>
#include <time.h>

// Calls into Android that never leave an exception pending. A missing object gives another.
struct Java {
    JNIEnv *env;

    bool failed() {
        if (!env->ExceptionCheck()) return false;
        env->ExceptionClear();
        return true;
    }

    jmethodID method(const char *type, const char *name, const char *signature) {
        jclass c = env->FindClass(type);
        jmethodID m = c ? env->GetMethodID(c, name, signature) : nullptr;
        return failed() ? nullptr : m;
    }

    template<class... Args>
    jobject create(const char *type, const char *name, const char *signature, Args... args) {
        jclass c = env->FindClass(type);
        jmethodID m = c ? env->GetStaticMethodID(c, name, signature) : nullptr;
        jobject result = m ? env->CallStaticObjectMethod(c, m, args...) : nullptr;
        return failed() ? nullptr : result;
    }

    bool prepare_looper() {
        jclass c = env->FindClass("android/os/Looper");
        jmethodID m = c ? env->GetStaticMethodID(c, "prepare", "()V") : nullptr;
        if (m) env->CallStaticVoidMethod(c, m);
        return !failed() && m;
    }

    template<class... Args>
    jobject object(jobject o, const char *type, const char *name, const char *signature, Args... args) {
        jmethodID m = o ? method(type, name, signature) : nullptr;
        jobject result = m ? env->CallObjectMethod(o, m, args...) : nullptr;
        return failed() ? nullptr : result;
    }

    int number(jobject o, const char *type, const char *name) {
        jmethodID m = o ? method(type, name, "()I") : nullptr;
        int result = m ? env->CallIntMethod(o, m) : 0;
        return failed() ? 0 : result;
    }

    template<class... Args>
    bool run(jobject o, const char *type, const char *name, const char *signature, Args... args) {
        jmethodID m = o ? method(type, name, signature) : nullptr;
        if (m) env->CallVoidMethod(o, m, args...);
        return !failed() && m;
    }
};

// Drives the motors and shows the notices from a thread of its own, so that neither the frames nor
// the input wait for a service of Android.
class Player {
    static constexpr const char *manager = "android/os/VibratorManager";
    static constexpr const char *vibration = "android/os/CombinedVibration";
    static constexpr const char *parallel = "android/os/CombinedVibration$ParallelCombination";

    pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    pthread_cond_t changed;
    JavaVM *vm;
    bool started;
    Rumble rumble;
    Notice notice;

    // Only the thread uses these. The device stays the same while the motors move.
    jobject device;
    bool chosen, separate;
    jint motor[2];

    static int64_t now() {
        timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        return t.tv_sec * INT64_C(1000000000) + t.tv_nsec;
    }

    // With the lock held.
    void wake() {
        if (!started && vm) {
            pthread_condattr_t monotonic;
            pthread_condattr_init(&monotonic);
            pthread_condattr_setclock(&monotonic, CLOCK_MONOTONIC);
            pthread_cond_init(&changed, &monotonic);
            pthread_condattr_destroy(&monotonic);
            pthread_t thread;
            started = !pthread_create(&thread, nullptr, [](void *self) -> void * {
                static_cast<Player *>(self)->run();
                return nullptr;
            }, this);
            if (started) pthread_detach(thread);
        }
        if (started) pthread_cond_signal(&changed);
    }

    void run() {
        JNIEnv *env;
        if (vm->AttachCurrentThreadAsDaemon(&env, nullptr) != JNI_OK) return;
        Java java{env};
        // Toast asks for one, although it is another process that shows a text.
        bool looper = java.prepare_looper();
        pthread_mutex_lock(&lock);
        for (;;) {
            if (looper && notice.size) {
                Notice text = notice;
                notice.size = 0;
                pthread_mutex_unlock(&lock);
                show(java, text);
                pthread_mutex_lock(&lock);
                continue;
            }
            int64_t at = now(), wait = rumble.wait(at);
            if (wait < 0) {
                pthread_cond_wait(&changed, &lock);
            } else if (wait) {
                at += wait;
                timespec until = {(time_t)(at / 1000000000), (long)(at % 1000000000)};
                pthread_cond_timedwait(&changed, &lock, &until);
            } else {
                bool again = rumble.wanted == rumble.playing;
                Motors level = rumble.next(at);
                pthread_mutex_unlock(&lock);
                play(java, level, again);
                pthread_mutex_lock(&lock);
            }
        }
    }

    static jobject application(Java &java) {
        return java.create("android/app/ActivityThread", "currentApplication", "()Landroid/app/Application;");
    }

    void forget(Java &java) {
        if (device) java.env->DeleteGlobalRef(device);
        device = nullptr;
        chosen = false;
    }

    bool use(Java &java, jobject candidate, bool pad) {
        auto ids = (jintArray)java.object(candidate, manager, "getVibratorIds", "()[I");
        jsize n = ids ? java.env->GetArrayLength(ids) : 0;
        if (!n) return false;
        separate = pad && n >= 2;
        if (separate) java.env->GetIntArrayRegion(ids, 0, 2, motor);
        device = java.env->NewGlobalRef(candidate);
        return device;
    }

    // The first controller with motors, or else the device that the game is played on.
    void choose(Java &java) {
        constexpr const char *input = "android/view/InputDevice";
        constexpr int gamepad = 0x401, joystick = 0x1000010;
        chosen = true;
        auto ids = (jintArray)java.create(input, "getDeviceIds", "()[I");
        jsize n = ids ? java.env->GetArrayLength(ids) : 0;
        for (jsize i = 0; i < n; ++i) {
            jint id;
            java.env->GetIntArrayRegion(ids, i, 1, &id);
            jobject pad = java.create(input, "getDevice", "(I)Landroid/view/InputDevice;", id);
            int sources = java.number(pad, input, "getSources");
            if ((sources & gamepad) != gamepad && (sources & joystick) != joystick) continue;
            if (use(java, java.object(pad, input, "getVibratorManager", "()Landroid/os/VibratorManager;"), true))
                return;
        }
        jstring service = java.env->NewStringUTF("vibrator_manager");
        use(java, java.object(application(java), "android/content/Context", "getSystemService",
                              "(Ljava/lang/String;)Ljava/lang/Object;", service), false);
    }

    static jobject effect(Java &java, int level) {
        return java.create("android/os/VibrationEffect", "createOneShot", "(JI)Landroid/os/VibrationEffect;",
                           (jlong)(Rumble::length / 1000000), (jint)level);
    }

    void play(Java &java, Motors level, bool again) {
        if (java.env->PushLocalFrame(128)) {
            java.failed();
            return;
        }
        // Another controller may have taken over since the last effect.
        if (again) forget(java);
        if (!level.on()) {
            java.run(device, manager, "cancel", "()V");
            forget(java);
        } else {
            if (!chosen) choose(java);
            jobject what;
            if (separate) {
                jobject both = java.create(vibration, "startParallel", "()Landroid/os/CombinedVibration$ParallelCombination;");
                int levels[2] = {level.low, level.high};
                for (int i = 0; i < 2; ++i)
                    if (levels[i])
                        java.object(both, parallel, "addVibrator",
                                    "(ILandroid/os/VibrationEffect;)Landroid/os/CombinedVibration$ParallelCombination;",
                                    motor[i], effect(java, levels[i]));
                what = java.object(both, parallel, "combine", "()Landroid/os/CombinedVibration;");
            } else {
                what = java.create(vibration, "createParallel", "(Landroid/os/VibrationEffect;)Landroid/os/CombinedVibration;",
                                   effect(java, level.mixed()));
            }
            // A controller that went away takes its motors with it, so look again next time.
            if (device && !java.run(device, manager, "vibrate", "(Landroid/os/CombinedVibration;)V", what))
                forget(java);
        }
        java.env->PopLocalFrame(nullptr);
    }

    static void show(Java &java, Notice &text) {
        constexpr const char *toast = "android/widget/Toast";
        constexpr jint longer = 1;
        const uint16_t *piece;
        while (unsigned n = text.next(&piece)) {
            if (java.env->PushLocalFrame(16)) {
                java.failed();
                return;
            }
            jstring line = java.env->NewString(piece, (jsize)n);
            java.run(java.create(toast, "makeText", "(Landroid/content/Context;Ljava/lang/CharSequence;I)Landroid/widget/Toast;",
                                 application(java), line, longer), toast, "show", "()V");
            java.env->PopLocalFrame(nullptr);
        }
    }

public:
    void attach(JNIEnv *env) {
        pthread_mutex_lock(&lock);
        env->GetJavaVM(&vm);
        pthread_mutex_unlock(&lock);
    }

    void vibrate(Motors level) {
        pthread_mutex_lock(&lock);
        if (!(rumble.wanted == level)) {
            rumble.wanted = level;
            wake();
        }
        pthread_mutex_unlock(&lock);
    }

    void show(int fd) {
        pthread_mutex_lock(&lock);
        notice.read(fd);
        if (notice.size) wake();
        pthread_mutex_unlock(&lock);
    }
};
