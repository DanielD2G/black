#include "../native/presenter.h"

#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <time.h>
#ifdef BLACK_SELF_TEST
#include <android/log.h>
#include <jni.h>
#endif

#define REQUIRE(test) do { if (!(test)) { \
    snprintf(report, capacity, "Error en la prueba (%d)\n%s", __LINE__, #test); goto done; \
} } while (0)
#define CHECK(call) do { int rc = (call); if (rc) { \
    snprintf(report, capacity, "Error en la prueba (%d)\n%s", __LINE__, strerror(-rc)); goto done; \
} } while (0)
#define EXT(type, name) type name = (type)eglGetProcAddress(#name); REQUIRE(name)
enum { WIDTH = 960, HEIGHT = 540 };

static void draw(unsigned frame, BlackPad pad) {
    static const GLfloat colors[][3] = {
        {1, .08f, .10f}, {.05f, .68f, .38f}, {.08f, .35f, 1}, {1, .71f, .02f}};
    glEnable(GL_SCISSOR_TEST);
    for (int i = 0; i < 4; ++i) {
        glScissor(i * WIDTH / 4, 0, WIDTH / 4, HEIGHT);
        glClearColor(colors[i][0], colors[i][1], colors[i][2], 1);
        glClear(GL_COLOR_BUFFER_BIT);
    }
    int x = (frame * 5) % (WIDTH - 60);
    int y = (HEIGHT - 60) / 2 - pad.ly * ((HEIGHT - 60) / 2) / 32767;
    glScissor(x, y, 60, 60);
    float v = pad.buttons ? 0 : 1;
    glClearColor(v, v, v, 1);
    glClear(GL_COLOR_BUFFER_BIT);
}

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec * 1e-9;
}

static int run(uid_t app, int frames, char *report, size_t capacity) {
    int status = 1;
    int release[BLACK_SLOTS];
    for (int i = 0; i < BLACK_SLOTS; ++i)
        release[i] = -1;
    EGLContext context = EGL_NO_CONTEXT;
    EGLSurface surface = EGL_NO_SURFACE;
    BlackPresenter *p = black_present_open(app);
    if (!p) {
        snprintf(report, capacity, "No se pudo abrir la pantalla\n%s", strerror(errno));
        return 1;
    }
    EGLDisplay d = eglGetDisplay(EGL_DEFAULT_DISPLAY);
    REQUIRE(eglInitialize(d, NULL, NULL));
    EGLint attrs[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
                      EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_NONE};
    EGLint n;
    EGLConfig config;
    REQUIRE(eglChooseConfig(d, attrs, &config, 1, &n) && n == 1);
    EGLint version[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
    context = eglCreateContext(d, config, EGL_NO_CONTEXT, version);
    EGLint extent[] = {EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE};
    surface = eglCreatePbufferSurface(d, config, extent);
    REQUIRE(context && surface && eglMakeCurrent(d, surface, surface, context));
    EXT(PFNEGLGETNATIVECLIENTBUFFERANDROIDPROC, eglGetNativeClientBufferANDROID);
    EXT(PFNEGLCREATEIMAGEKHRPROC, eglCreateImageKHR);
    EXT(PFNEGLDESTROYIMAGEKHRPROC, eglDestroyImageKHR);
    EXT(PFNGLEGLIMAGETARGETRENDERBUFFERSTORAGEOESPROC, glEGLImageTargetRenderbufferStorageOES);
    EXT(PFNEGLCREATESYNCKHRPROC, eglCreateSyncKHR);
    EXT(PFNEGLDESTROYSYNCKHRPROC, eglDestroySyncKHR);
    EXT(PFNEGLDUPNATIVEFENCEFDANDROIDPROC, eglDupNativeFenceFDANDROID);
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    REQUIRE(renderer);
    AHardwareBuffer_Desc desc = {
        .width = WIDTH, .height = HEIGHT, .layers = 1,
        .format = AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
        .usage = AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE |
                 AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY};
    GLuint fb[BLACK_SLOTS], rb[BLACK_SLOTS];
    glGenFramebuffers(BLACK_SLOTS, fb);
    glGenRenderbuffers(BLACK_SLOTS, rb);
    for (int i = 0; i < BLACK_SLOTS; ++i) {
        AHardwareBuffer *buffer;
        REQUIRE(AHardwareBuffer_allocate(&desc, &buffer) == 0);
        EGLClientBuffer client = eglGetNativeClientBufferANDROID(buffer);
        EGLImageKHR image = eglCreateImageKHR(d, EGL_NO_CONTEXT, EGL_NATIVE_BUFFER_ANDROID, client, NULL);
        if (!image) {
            AHardwareBuffer_release(buffer);
            REQUIRE(image != EGL_NO_IMAGE_KHR);
        }
        glBindFramebuffer(GL_FRAMEBUFFER, fb[i]);
        glBindRenderbuffer(GL_RENDERBUFFER, rb[i]);
        glEGLImageTargetRenderbufferStorageOES(GL_RENDERBUFFER, image);
        glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rb[i]);
        eglDestroyImageKHR(d, image);
        int registered = black_present_register(p, i, buffer);
        AHardwareBuffer_release(buffer);
        CHECK(registered);
        REQUIRE(glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE);
    }
    int previous = -1, fences = 0;
    BlackPad pad = {0};
    unsigned buttons = 0;
    int stick = 0, connected = 0;
    double start = now();
    for (int i = 0; i < frames; ++i) {
        int slot = i % BLACK_SLOTS;
        if (release[slot] >= 0) {
            struct pollfd wait = {.fd = release[slot], .events = POLLIN};
            REQUIRE(TEMP_FAILURE_RETRY(poll(&wait, 1, 3000)) == 1 && wait.revents == POLLIN);
            close(release[slot]);
            release[slot] = -1;
        }
        glBindFramebuffer(GL_FRAMEBUFFER, fb[slot]);
        draw(i, pad);
        REQUIRE(glGetError() == GL_NO_ERROR);
        EGLSyncKHR sync = eglCreateSyncKHR(d, EGL_SYNC_NATIVE_FENCE_ANDROID, NULL);
        REQUIRE(sync != EGL_NO_SYNC_KHR);
        glFlush();
        int fence = eglDupNativeFenceFDANDROID(d, sync);
        eglDestroySyncKHR(d, sync);
        REQUIRE(fence >= 0);
        int submitted = black_present_submit(p, slot, fence);
        close(fence);
        CHECK(submitted);
        BlackFrame frame;
        CHECK(black_present_wait(p, &frame, 5000));
        if (frame.shown != slot || frame.released != previous) {
            if (frame.release_fd >= 0)
                close(frame.release_fd);
            REQUIRE(frame.shown == slot && frame.released == previous);
        }
        if (previous >= 0) {
            release[previous] = frame.release_fd;
            fences += frame.release_fd >= 0;
        }
        previous = slot;
        pad = frame.pad;
        connected |= frame.connected;
        buttons |= pad.buttons;
        stick |= abs(pad.lx) > 4096 || abs(pad.ly) > 4096 ||
                 abs(pad.rx) > 4096 || abs(pad.ry) > 4096;
    }
    double fps = frames / (now() - start);
    snprintf(report, capacity, "%s\n%d cuadros a %.1f FPS · %d liberaciones (%d con señal)\n"
             "%s · Botones 0x%04x · %s", renderer, frames, fps, frames - 1, fences,
             connected ? "Mando conectado" : "Sin mando", buttons,
             stick ? "Movimiento de stick detectado" : "Sin movimiento de stick");
    status = 0;
done:
    for (int i = 0; i < BLACK_SLOTS; ++i)
        if (release[i] >= 0)
            close(release[i]);
    black_present_close(p);
    if (d) {
        eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
        if (surface)
            eglDestroySurface(d, surface);
        if (context)
            eglDestroyContext(d, context);
        eglTerminate(d);
    }
    eglReleaseThread();
    return status;
}

#ifdef BLACK_SELF_TEST
JNIEXPORT jstring JNICALL Java_com_danielg_droiddeck_black_PatternService_runPattern(JNIEnv *env,
                                                                                     jclass cls) {
    (void)cls;
    char report[512];
    run(getuid(), 900, report, sizeof(report));
    __android_log_print(ANDROID_LOG_INFO, "BlackPattern", "%s", report);
    return (*env)->NewStringUTF(env, report);
}
#else
int main(int argc, char **argv) {
    const char *uid = getenv("BLACK_PRESENT_UID");
    if (!uid || !*uid || strspn(uid, "0123456789") != strlen(uid))
        return 2;
    long app = strtol(uid, NULL, 10);
    long frames = argc == 2 ? strtol(argv[1], NULL, 10) : 1200;
    if (app < 10000 || app > INT32_MAX || frames < 2 || frames > 100000)
        return 2;
    char report[512];
    int rc = run((uid_t)app, frames, report, sizeof(report));
    puts(report);
    return rc;
}
#endif
