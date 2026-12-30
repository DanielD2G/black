// Copy the default pbuffer into the display image, reversing Y on the GPU.
// Keep all objects private to this call: the next swap may use a different
// context, and the guest owns the GL namespace between calls.
#pragma once
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>

typedef void (*BitmapBlit)(GLint, GLint, GLint, GLint, GLint, GLint, GLint, GLint, GLbitfield, GLenum);

static int bitmap_blit(AHardwareBuffer *image, int w, int h) {
    const char *version = (const char *)glGetString(GL_VERSION);
    if (!version || strncmp(version, "OpenGL ES 3.", 12))
        return 0;
    EGLDisplay display = eglGetCurrentDisplay();
    PFNEGLGETNATIVECLIENTBUFFERANDROIDPROC client =
        (PFNEGLGETNATIVECLIENTBUFFERANDROIDPROC)eglGetProcAddress("eglGetNativeClientBufferANDROID");
    PFNEGLCREATEIMAGEKHRPROC create = (PFNEGLCREATEIMAGEKHRPROC)eglGetProcAddress("eglCreateImageKHR");
    PFNEGLDESTROYIMAGEKHRPROC destroy = (PFNEGLDESTROYIMAGEKHRPROC)eglGetProcAddress("eglDestroyImageKHR");
    PFNGLEGLIMAGETARGETRENDERBUFFERSTORAGEOESPROC storage =
        (PFNGLEGLIMAGETARGETRENDERBUFFERSTORAGEOESPROC)eglGetProcAddress("glEGLImageTargetRenderbufferStorageOES");
    BitmapBlit blit = (BitmapBlit)eglGetProcAddress("glBlitFramebuffer");
    if (!client || !create || !destroy || !storage || !blit)
        return 0;
    GLint fb = 0, rb = 0;
    glGetIntegerv(GL_FRAMEBUFFER_BINDING, &fb);
    if (fb)
        return 0;
    glGetIntegerv(GL_RENDERBUFFER_BINDING, &rb);
    EGLClientBuffer buffer = client(image);
    if (!buffer)
        return 0;
    EGLImageKHR target = create(display, EGL_NO_CONTEXT, EGL_NATIVE_BUFFER_ANDROID, buffer, NULL);
    if (target == EGL_NO_IMAGE_KHR)
        return 0;
    const GLenum draw = 0x8ca9; // GL_DRAW_FRAMEBUFFER
    GLuint dst = 0, color = 0;
    int copied = 0;
    glGenRenderbuffers(1, &color);
    glGenFramebuffers(1, &dst);
    if (color && dst) {
        glBindRenderbuffer(GL_RENDERBUFFER, color);
        storage(GL_RENDERBUFFER, target);
        glBindFramebuffer(draw, dst);
        glFramebufferRenderbuffer(draw, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, color);
        if (glCheckFramebufferStatus(draw) == GL_FRAMEBUFFER_COMPLETE && glGetError() == GL_NO_ERROR) {
            GLboolean scissor = glIsEnabled(GL_SCISSOR_TEST);
            if (scissor) glDisable(GL_SCISSOR_TEST);
            blit(0, 0, w, h, 0, h, w, 0, GL_COLOR_BUFFER_BIT, GL_NEAREST);
            if (scissor) glEnable(GL_SCISSOR_TEST);
            // Both the compositor and a subsequent GDI read must see this copy.
            glFinish();
            copied = glGetError() == GL_NO_ERROR;
        }
        glBindFramebuffer(draw, 0);
        glBindRenderbuffer(GL_RENDERBUFFER, rb);
    }
    glDeleteFramebuffers(1, &dst);
    glDeleteRenderbuffers(1, &color);
    destroy(display, target);
    return glGetError() == GL_NO_ERROR && copied;
}

int black_bitmap_read(AHardwareBuffer *image, uint32_t *rgba, uint32_t w, uint32_t h, int fence) {
    AHardwareBuffer_Desc desc;
    AHardwareBuffer_describe(image, &desc);
    if (desc.width != w || desc.height != h || desc.stride < w)
        return -EINVAL;
    // The front keeps its acquire fence for a possible retry. Only a GDI read
    // waits here. Ordinary display submissions pass the fence to Android.
    if (fence >= 0) {
        struct pollfd wait = {.fd = fence, .events = POLLIN};
        int n = TEMP_FAILURE_RETRY(poll(&wait, 1, 3000));
        if (n != 1 || wait.revents != POLLIN)
            return n < 0 ? -errno : n == 0 ? -ETIMEDOUT : -EIO;
    }
    void *ptr;
    int rc = AHardwareBuffer_lock(image, AHARDWAREBUFFER_USAGE_CPU_READ_RARELY, -1, NULL, &ptr);
    if (rc)
        return rc;
    for (size_t y = 0; y < h; ++y)
        memcpy(rgba + y * w, (const uint32_t *)ptr + y * desc.stride, w * sizeof(*rgba));
    return AHardwareBuffer_unlock(image, NULL);
}
