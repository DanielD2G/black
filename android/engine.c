#include "../native/presenter.h"

#include <android/asset_manager_jni.h>
#include <android/log.h>
#include <errno.h>
#include <stdio.h>
#include <unistd.h>

void black_crash_fd(int fd);
void black_apk_cache(const char *directory, const char *apk);
int black_apk_progress(void);

JNIEXPORT void JNICALL Java_com_danielg_droiddeck_black_PatternService_configureCache(
    JNIEnv *env, jclass cls, jstring directory, jstring apk) {
    (void)cls;
    const char *root = (*env)->GetStringUTFChars(env, directory, NULL);
    if (!root) return;
    const char *package = (*env)->GetStringUTFChars(env, apk, NULL);
    if (package) {
        black_apk_cache(root, package);
        (*env)->ReleaseStringUTFChars(env, apk, package);
    }
    (*env)->ReleaseStringUTFChars(env, directory, root);
}

JNIEXPORT jint JNICALL Java_com_danielg_droiddeck_black_PatternService_cacheProgress(
    JNIEnv *env, jclass cls) {
    (void)env;
    (void)cls;
    return black_apk_progress();
}
int black_native_probe(char *out, size_t capacity, int fatal);

JNIEXPORT void JNICALL Java_com_danielg_droiddeck_black_PatternService_crashLog(
    JNIEnv *env, jclass cls, jint fd) {
    (void)env;
    (void)cls;
    black_crash_fd(fd);
}

JNIEXPORT jstring JNICALL Java_com_danielg_droiddeck_black_PatternService_nativeCheck(
    JNIEnv *env, jclass cls, jboolean fatal) {
    (void)cls;
    char result[512] = {0};
    int rc = black_native_probe(result, sizeof(result), fatal);
    __android_log_print(rc ? ANDROID_LOG_ERROR : ANDROID_LOG_INFO, "BlackJIT",
                        "native_check=%d %s", rc, result);
    return (*env)->NewStringUTF(env, result);
}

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
    JNIEnv *env, jclass cls, jobject assets, jboolean interactive, jboolean queued, jboolean cpu) {
    (void)cls;
    AAssetManager *manager = AAssetManager_fromJava(env, assets);
    const char *name = cpu ? "thread-code.exe" : interactive ? "triangle.exe" : "clear12.exe";
    AAsset *exe = AAssetManager_open(manager, name, AASSET_MODE_BUFFER);
    char message[512] = "Error al leer el programa x64";
    int rc = -1;
    if (exe) {
        const void *file = AAsset_getBuffer(exe);
        if (file) {
            black_gpu_buffered(interactive && queued);
            rc = black_run_apk(file, (size_t)AAsset_getLength64(exe), cpu ? NULL : present,
                               message, sizeof(message));
            black_gpu_buffered(0);
        }
        AAsset_close(exe);
    }
    __android_log_print(rc ? ANDROID_LOG_ERROR : ANDROID_LOG_INFO, "BlackJIT", "%s", message);
    return (*env)->NewStringUTF(env, message);
}
