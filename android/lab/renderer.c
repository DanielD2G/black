#include <jni.h>
#include <stdint.h>
#include "../channel.h"

JNIEXPORT jint JNICALL Java_com_danielg_droiddeck_black_LabProvider_connectDisplay(
    JNIEnv *env, jclass klass) {
    (void)env;
    (void)klass;
    return channel(getuid(), 0);
}

typedef uint8_t Key[32];
int black_lab_prepare(Key *local);
void black_lab_cancel(const Key *local);
int black_lab_run(const Key *local, const Key *peer, uint16_t port);

static int valid(JNIEnv *env, jbyteArray b) {
    return b && (*env)->GetArrayLength(env, b) == 32;
}
static int read_key(JNIEnv *env, jbyteArray b, Key *dest) {
    if (!valid(env, b))
        return 0;
    (*env)->GetByteArrayRegion(env, b, 0, 32, (jbyte *)dest);
    return !(*env)->ExceptionCheck(env);
}
JNIEXPORT jint JNICALL Java_com_danielg_droiddeck_black_LabSession_issue(
    JNIEnv *env, jclass klass, jbyteArray b) {
    (void)klass;
    Key local;
    if (!valid(env, b) || black_lab_prepare(&local))
        return -1;
    (*env)->SetByteArrayRegion(env, b, 0, 32, (const jbyte *)local);
    if ((*env)->ExceptionCheck(env)) {
        black_lab_cancel(&local);
        return -1;
    }
    return 0;
}
JNIEXPORT void JNICALL Java_com_danielg_droiddeck_black_LabSession_cancel(
    JNIEnv *env, jclass klass, jbyteArray b) {
    (void)klass;
    Key local;
    if (read_key(env, b, &local))
        black_lab_cancel(&local);
}
JNIEXPORT jint JNICALL Java_com_danielg_droiddeck_black_LabSession_receive(
    JNIEnv *env, jclass klass, jbyteArray b, jbyteArray remote, jint port) {
    (void)klass;
    Key local, peer;
    if (port < 1024 || port > 65535 || !read_key(env, b, &local) ||
        !read_key(env, remote, &peer))
        return -1;
    return black_lab_run(&local, &peer, (uint16_t)port);
}
