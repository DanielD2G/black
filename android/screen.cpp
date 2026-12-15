#include "channel.h"

#include <android/log.h>
#include <android/native_window_jni.h>
#include <android/surface_control.h>
#include <pthread.h>
#include <stdlib.h>

#define JNI(name) extern "C" JNIEXPORT void JNICALL Java_com_danielg_droiddeck_black_BlackActivity_##name
#define LOG(...) __android_log_print(ANDROID_LOG_INFO, "BlackScreen", __VA_ARGS__)

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static ANativeWindow *window;
static int width, height, primary = -1, alternate = -1, active = -1;
static BlackPad pad;
static bool attached;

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
    if (active >= 0)
        shutdown(active, SHUT_RDWR);
    ANativeWindow *old = window;
    window = next;
    width = w;
    height = h;
    primary = first;
    alternate = second;
    pad = {};
    pthread_mutex_unlock(&lock);
    if (old)
        ANativeWindow_release(old);
    if (next)
        LOG("Ready %dx%d uid=%u", w, h, getuid());
}

JNI(controller)(JNIEnv *, jclass, jboolean connected, jint buttons, jshort lx, jshort ly,
                jshort rx, jshort ry, jint lt, jint rt) {
    pthread_mutex_lock(&lock);
    attached = connected;
    pad = {(uint16_t)buttons, lx, ly, rx, ry, (uint8_t)lt, (uint8_t)rt};
    pthread_mutex_unlock(&lock);
}

#include "frame_session.h"

JNI(serve)(JNIEnv *env, jclass activity) {
    jmethodID session = env->GetStaticMethodID(activity, "session", "(Z)V");
    if (!session)
        return;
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
            env->CallStaticVoidMethod(activity, session, JNI_TRUE);
            if (!frames(s, w, h))
                LOG("Invalid frame or channel error");
            detach(s);
            env->CallStaticVoidMethod(activity, session, JNI_FALSE);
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
