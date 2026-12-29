#include "channel.h"
#include "shared_input.h"
#include "frame_pacing.h"
#include "player.h"

#include <android/log.h>
#include <android/native_window_jni.h>
#include <android/sharedmem.h>
#include <android/surface_control.h>
#include <pthread.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <time.h>

#define JNI(name) extern "C" JNIEXPORT void JNICALL Java_com_danielg_droiddeck_black_BlackActivity_##name
#define LOG(...) __android_log_print(ANDROID_LOG_INFO, "BlackScreen", __VA_ARGS__)

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static ANativeWindow *window;
static int width, height, primary = -1, alternate = -1, active = -1;
static BlackPad pad;
static bool attached, touchscreen;
static BlackInput *input;
// The last SCALER of the game and when it came, and whether the player wants GSR 2 instead.
static Message scaler;
static int64_t scaler_at;
static bool replaces_scaler;
static DisplayTiming timing;
static Player player;

static int64_t monotonic_ns() {
    timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * INT64_C(1000000000) + t.tv_nsec;
}

// Under the lock.
static void write_input(bool connected) {
    uint32_t replaces = scaler_at && replaces_scaler ? BLACK_REPLACES_SCALER : 0;
    if (input) black_input_write(input, replaces | (connected ? BLACK_CONNECTED : 0), &pad);
}

static void hear_scaler(const Message &msg) {
    pthread_mutex_lock(&lock);
    bool first = !scaler_at;
    scaler = msg;
    scaler_at = monotonic_ns();
    if (first) write_input(attached || touchscreen);
    pthread_mutex_unlock(&lock);
}

JNI(vsync)(JNIEnv *, jclass, jlong timestamp) {
    pthread_mutex_lock(&lock);
    timing.vsync = timestamp;
    pthread_mutex_unlock(&lock);
}

JNI(refresh)(JNIEnv *, jclass, jfloat requested, jlong period) {
    pthread_mutex_lock(&lock);
    ANativeWindow *parent = window;
    if (parent) ANativeWindow_acquire(parent);
    timing = {0, period, requested};
    pthread_mutex_unlock(&lock);
    // The activity is going away.
    if (!period) player.vibrate({});
    if (parent) {
        int rc = ANativeWindow_setFrameRate(parent, requested,
                                            ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_DEFAULT);
        LOG("requested_hz=%.2f period_ns=%lld status=%d", requested, (long long)period, rc);
        ANativeWindow_release(parent);
    }
}

static int share_input() {
    int fd = ASharedMemory_create("BlackInput", sizeof(BlackInput));
    if (fd < 0) return -1;
    void *p = mmap(nullptr, sizeof(BlackInput), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (p == MAP_FAILED || ASharedMemory_setProt(fd, PROT_READ)) {
        if (p != MAP_FAILED) munmap(p, sizeof(BlackInput));
        close(fd);
        return -1;
    }
    pthread_mutex_lock(&lock);
    input = static_cast<BlackInput *>(p);
    // The game may enumerate controllers before the main thread handles session().
    scaler_at = 0;
    write_input(attached || touchscreen);
    pthread_mutex_unlock(&lock);
    return fd;
}

static void unshare_input() {
    player.vibrate({});
    pthread_mutex_lock(&lock);
    BlackInput *old = input;
    input = nullptr;
    scaler_at = 0;
    pthread_mutex_unlock(&lock);
    if (old) {
        black_input_write(old, 0, nullptr);
        munmap(old, sizeof(BlackInput));
    }
}

extern "C" int black_controller_snapshot(BlackPad *out) {
    pthread_mutex_lock(&lock);
    bool connected = attached;
    *out = connected ? pad : BlackPad{};
    pthread_mutex_unlock(&lock);
    return connected;
}

JNI(display)(JNIEnv *env, jclass, jobject surface, jint w, jint h, jint first, jint second) {
    ANativeWindow *next = surface ? ANativeWindow_fromSurface(env, surface) : nullptr;
    pthread_mutex_lock(&lock);
    if (next && next == window && w == width && h == height) {
        pthread_mutex_unlock(&lock);
        ANativeWindow_release(next);
        return;
    }
    if (active >= 0)
        shutdown(active, SHUT_RDWR);
    ANativeWindow *old = window;
    window = next;
    width = w;
    height = h;
    primary = first;
    alternate = second;
    pad = {};
    write_input(false);
    pthread_mutex_unlock(&lock);
    player.vibrate({});
    if (old)
        ANativeWindow_release(old);
    if (next)
        LOG("Ready %dx%d uid=%u", w, h, getuid());
}

JNI(controller)(JNIEnv *, jclass, jboolean connected, jboolean touch, jint buttons, jshort lx, jshort ly,
                jshort rx, jshort ry, jint lt, jint rt) {
    pthread_mutex_lock(&lock);
    bool lost = attached && !connected;
    attached = connected;
    touchscreen = touch;
    pad = {(uint16_t)buttons, lx, ly, rx, ry, (uint8_t)lt, (uint8_t)rt};
    write_input(attached || touchscreen);
    pthread_mutex_unlock(&lock);
    if (lost) player.vibrate({});
}

JNI(replaceScaler)(JNIEnv *, jclass, jboolean on) {
    pthread_mutex_lock(&lock);
    replaces_scaler = on;
    write_input(attached || touchscreen);
    pthread_mutex_unlock(&lock);
}

// The library, its state, the size that the game draws and the one that it gets, as in
// black_scaler_message. All zeros if it has not upscaled for a while.
JNI(gameScaler)(JNIEnv *env, jclass, jintArray out) {
    pthread_mutex_lock(&lock);
    Message msg = scaler;
    bool now = scaler_at && monotonic_ns() - scaler_at < INT64_C(2000000000);
    pthread_mutex_unlock(&lock);
    uint16_t sizes[4];
    memcpy(sizes, &msg.pad, sizeof(sizes));
    const jint values[] = {msg.slot, msg.connected, sizes[0], sizes[1], sizes[2], sizes[3]};
    const jint none[6] = {};
    if (env->GetArrayLength(out) >= 6) env->SetIntArrayRegion(out, 0, 6, now ? values : none);
}

#include "frame_session.h"

JNI(serve)(JNIEnv *env, jclass activity) {
    jmethodID session = env->GetStaticMethodID(activity, "session", "(ZZI)V");
    if (!session)
        return;
    player.attach(env);
    int listener = channel(getuid(), 1);
    if (listener < 0) {
        LOG("Cannot listen: %s", strerror(errno));
        return;
    }
    for (;;) {
        int fd = TEMP_FAILURE_RETRY(accept4(listener, nullptr, nullptr, SOCK_CLOEXEC));
        if (fd < 0)
            break;
        int uid = peer_uid(fd);
        pthread_mutex_lock(&lock);
        bool allowed = window && uid >= 0 && (uid == (int)getuid() || uid == 2000 ||
                                              uid == primary || uid == alternate);
        int w = width, h = height;
        ANativeWindow *parent = window;
        if (allowed) {
            ANativeWindow_acquire(parent);
            active = fd;
        }
        pthread_mutex_unlock(&lock);
        if (!allowed) {
            close(fd);
            continue;
        }
        auto *s = (Session *)calloc(1, sizeof(Session));
        if (s)
            s->layer = ASurfaceControl_createFromWindow(parent, "Black");
        ANativeWindow_release(parent);
        if (s && s->layer) {
            s->fd = fd;
            s->refs = 1;
            auto start = [&](bool local) {
                env->CallStaticVoidMethod(activity, session, JNI_TRUE, (jboolean)local, (jint)s->preferred);
            };
            if (!frames(s, w, h, start))
                LOG("Invalid frame or channel error");
            detach(s);
            if (s->local) unshare_input();
            env->CallStaticVoidMethod(activity, session, JNI_FALSE, (jboolean)s->local, (jint)0);
        } else {
            LOG("Cannot create SurfaceControl");
        }
        pthread_mutex_lock(&lock);
        active = -1;
        pthread_mutex_unlock(&lock);
        shutdown(fd, SHUT_RDWR);
        if (s && s->layer) {
            release(s);
        } else {
            free(s);
            close(fd);
        }
    }
    close(listener);
}
