#include "../native/presenter.h"

#include <android/asset_manager_jni.h>
#include <android/log.h>
#include <errno.h>
#include <stdio.h>
#include <unistd.h>

typedef struct Gpu Gpu;
void black_gpu_buffered(int enabled);
int black_gpu_export(Gpu *gpu, AHardwareBuffer **buffer, int *fence);
int black_run_apk(const void *file, size_t size, int (*present)(void *), char *message,
                  size_t capacity);

static int present(void *gpu) {
    AHardwareBuffer *buffer;
    int acquire = -1;
    int rc = black_gpu_export(gpu, &buffer, &acquire);
    if (rc)
        return rc;
    BlackPresenter *p = black_present_open(getuid());
    rc = p ? black_present_register(p, 0, buffer) : -errno;
    if (!rc)
        rc = black_present_submit(p, 0, acquire);
    if (acquire >= 0)
        close(acquire);
    BlackFrame frame;
    if (!rc)
        rc = black_present_wait(p, &frame, 5000);
    if (!rc) {
        // Keep this single diagnostic image visible until the screen closes or six seconds pass.
        rc = black_present_wait(p, &frame, 6000);
        if (rc == -ETIMEDOUT)
            rc = 0;
        else if (!rc) {
            if (frame.release_fd >= 0)
                close(frame.release_fd);
            rc = -EPROTO;
        }
    }
    black_present_close(p);
    return rc;
}

JNIEXPORT jstring JNICALL Java_com_danielg_droiddeck_black_PatternService_runProbe(
    JNIEnv *env, jclass cls, jobject assets, jboolean interactive, jboolean queued) {
    (void)cls;
    AAssetManager *manager = AAssetManager_fromJava(env, assets);
    const char *name = interactive ? "triangle.exe" : "clear12.exe";
    AAsset *exe = AAssetManager_open(manager, name, AASSET_MODE_BUFFER);
    char message[512] = "Error al leer el programa x64";
    int rc = -1;
    if (exe) {
        const void *file = AAsset_getBuffer(exe);
        if (file) {
            black_gpu_buffered(interactive && queued);
            rc = black_run_apk(file, (size_t)AAsset_getLength64(exe), present, message, sizeof(message));
            black_gpu_buffered(0);
        }
        AAsset_close(exe);
    }
    __android_log_print(rc ? ANDROID_LOG_ERROR : ANDROID_LOG_INFO, "BlackJIT", "%s", message);
    return (*env)->NewStringUTF(env, message);
}
