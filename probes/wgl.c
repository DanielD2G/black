// x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror -Wl,--entry,entry,--no-insert-timestamp probes/wgl.c -lopengl32 -lgdi32 -luser32 -lkernel32 -o target/wgl.exe
// Expected guest result 0x474c2201.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <GL/gl.h>
#include <stdint.h>

#ifndef FRAMES
#define FRAMES 120
#endif

_Static_assert(sizeof(PIXELFORMATDESCRIPTOR) == 40, "Win64 PFD");
enum { WIDTH = 640, HEIGHT = 480 };
static HDC dc;
static HGLRC main_rc, other_rc;
static uint32_t pixels[32 * 32];

static DWORD WINAPI worker(void *unused) {
    (void)unused;
    if (wglGetCurrentContext() || wglGetCurrentDC() || wglGetProcAddress("glBlendColorEXT"))
        return 1;
    if (wglMakeCurrent(dc, main_rc) || GetLastError() != ERROR_BUSY) return 2;
    if (wglDeleteContext(main_rc) || GetLastError() != ERROR_BUSY) return 3;
    other_rc = wglCreateContext(dc);
    if (!other_rc || !wglMakeCurrent(dc, other_rc)) return 4;
    glViewport(1, 2, 30, 40);
    glClearColor(0, 1, 0, 1);
    return glGetError() || wglGetCurrentContext() != other_rc ? 5 : 0;
}

static LRESULT CALLBACK window_proc(HWND hwnd, UINT msg, WPARAM w, LPARAM l) {
    return DefWindowProcA(hwnd, msg, w, l);
}

uint64_t entry(void) {
    HINSTANCE module = GetModuleHandleA(NULL);
    WNDCLASSA cls = {.style = CS_OWNDC, .lpfnWndProc = window_proc, .hInstance = module,
                     .lpszClassName = "BlackGL"};
    if (!RegisterClassA(&cls)) return 1;
    HWND hwnd = CreateWindowExA(0, cls.lpszClassName, "WGL", WS_POPUP, 0, 0,
                                WIDTH, HEIGHT, NULL, NULL, module, NULL);
    if (!hwnd || !(dc = GetDC(hwnd))) return 2;
    PIXELFORMATDESCRIPTOR req = {
        .nSize = sizeof(req), .nVersion = 1,
        .dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        .iPixelType = PFD_TYPE_RGBA, .cColorBits = 32, .cDepthBits = 24, .cStencilBits = 8
    }, desc;
    int format = ChoosePixelFormat(dc, &req);
    if (format != 1 || GetPixelFormat(dc) || wglCreateContext(dc)) return 3;
    if (DescribePixelFormat(dc, 0, 0, NULL) != 1 ||
        DescribePixelFormat(dc, format, sizeof(desc), &desc) != 1 ||
        desc.nSize != sizeof(desc) || (desc.dwFlags & req.dwFlags) != req.dwFlags ||
        desc.cAlphaBits != 8 || desc.cDepthBits != 24 || desc.cStencilBits != 8) return 4;
    if (!SetPixelFormat(dc, format, &desc) || GetPixelFormat(dc) != format ||
        SetPixelFormat(dc, 2, &desc) || !SetPixelFormat(dc, format, NULL)) return 5;
    HDC second = GetDC(hwnd);
    if (!second || GetPixelFormat(second) != format) return 6;
    main_rc = wglCreateContext(dc);
    if (!main_rc || wglGetCurrentContext() || wglGetProcAddress("glBlendColorEXT") ||
        glGetString(GL_VENDOR) || !wglMakeCurrent(dc, main_rc)) return 7;
    if (wglGetCurrentDC() != dc || wglGetCurrentContext() != main_rc ||
        !glGetString(GL_VERSION) || !glGetString(GL_RENDERER) || !glGetString(GL_EXTENSIONS)) return 8;
    union { FARPROC raw; void (APIENTRY *vertex)(GLfloat, GLfloat); } proc;
    HMODULE gl = GetModuleHandleA("opengl32.dll");
    proc.raw = GetProcAddress(gl, "glVertex2f");
    if (!proc.raw || GetProcAddress(gl, "glBlendColorEXT") || GetProcAddress(gl, "glCreateShader") ||
        wglGetProcAddress("glEnable") || wglGetProcAddress("wglCreateContextAttribsARB")) return 9;
    union { PROC raw; void (APIENTRY *blend)(GLfloat, GLfloat, GLfloat, GLfloat); } ext;
    ext.raw = wglGetProcAddress("glBlendColorEXT");
    if (!ext.raw || ext.raw != wglGetProcAddress("glBlendColorEXT")) return 10;
    ext.blend(0.125f, 0.25f, 0.75f, 1.0f);
    GLfloat color[4];
    glGetFloatv(0x8005, color);
    if (color[0] != 0.125f || color[1] != 0.25f || color[2] != 0.75f || color[3] != 1.0f)
        return 11;
    glClearColor(0, 0, 1, 1);
    DWORD code = 99;
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!thread || WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || !CloseHandle(thread)) return 12;
    if (code) return 100 + code;
    GLint viewport[4];
    glGetIntegerv(GL_VIEWPORT, viewport);
    if (viewport[0] || viewport[1] || viewport[2] != WIDTH || viewport[3] != HEIGHT ||
        wglGetCurrentContext() != main_rc || !wglDeleteContext(other_rc)) return 13;
    glViewport(0, 0, WIDTH, HEIGHT);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(0, WIDTH, 0, HEIGHT, -1, 1);
    glMatrixMode(GL_MODELVIEW);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glEnable(GL_DEPTH_TEST);
    glBegin(GL_TRIANGLES);
    glColor4ub(17, 92, 213, 153);
    glVertex2i(0, 0);
    proc.vertex(32, 0);
    const GLfloat third[] = {0, 16, 0};
    glVertex3fv(third);
    glColor3f(1, 0, 0);
    glVertex3f(0, 0, -0.5f);
    glVertex3f(32, 0, -0.5f);
    glVertex3f(0, 16, -0.5f);
    glEnd();
    glDisable(GL_DEPTH_TEST);
    glReadPixels(0, 0, 32, 32, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
    if (glGetError() != GL_NO_ERROR) return 14;
    for (unsigned y = 0; y < 32; ++y)
        for (unsigned x = 0; x < 32; ++x)
            if (pixels[32*y+x] != (x + 2*y < 31 ? 0x99d55c11u : 0xffff0000u))
                return 15;
    if (!SwapBuffers(dc) || GetPixel(second, 2, HEIGHT-3) != RGB(17,92,213) ||
        GetPixel(second, 2, 2) != RGB(0,0,255)) return 16;
    if (!wglMakeCurrent(second, main_rc) || wglGetCurrentDC() != second) return 17;
    GLuint texture;
    GLint width = 0, filter = 0;
    GLubyte texels[8] = {1,2,3,4,5,6,7,8};
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glGetTexParameteriv(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, &filter);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 2, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, texels);
    glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH, &width);
    if (!texture || width != 2 || filter != GL_NEAREST || glGetError()) return 24;
    glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, NULL);
    if (glGetError() != GL_INVALID_OPERATION) return 25;
    GLfloat size = 0;
    glReadBuffer(GL_BACK);
    glDrawBuffer(GL_BACK);
    glCopyTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 0, 0, 4, 4, 0);
    glCopyTexSubImage2D(GL_TEXTURE_2D, 0, 1, 1, 0, 0, 2, 2);
    glGetTexLevelParameterfv(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH, &size);
    if (size != 4 || glGetError()) return 26;
    glDrawElements(GL_TRIANGLES, 3, GL_UNSIGNED_BYTE, NULL);
    if (glGetError() != GL_INVALID_OPERATION) return 27;
    glDeleteTextures(1, &texture);
    GLubyte rgb[8] = {0,0,0,77,0,0,0,88};
    glReadPixels(1, 14, 1, 2, GL_RGB, GL_UNSIGNED_BYTE, rgb);
    if (rgb[0] != 17 || rgb[1] != 92 || rgb[2] != 213 || rgb[3] != 77 ||
        rgb[4] || rgb[5] || rgb[6] != 255 || rgb[7] != 88) return 18;
    glPixelStorei(GL_PACK_ALIGNMENT, 3);
    if (glGetError() != GL_INVALID_VALUE || glGetError() != GL_NO_ERROR) return 19;
    for (unsigned frame = 0; frame < FRAMES; ++frame) {
        GLubyte red = (GLubyte)(frame + 1);
        glClear(GL_COLOR_BUFFER_BIT);
        glBegin(GL_TRIANGLES);
        glColor3ub(red, 33, 77);
        glVertex2f(0, 0);
        glVertex2f(WIDTH, 0);
        glVertex2f(0, HEIGHT);
        glEnd();
        if (!SwapBuffers(second) || GetPixel(dc, 8, HEIGHT-9) != RGB(red,33,77) ||
            GetPixel(dc, WIDTH-9, 8) != RGB(0,0,255)) return 20;
    }
    if (glGetError() || !wglMakeCurrent(NULL, NULL) || wglGetCurrentDC() ||
        wglGetCurrentContext() || wglGetProcAddress("glBlendColorEXT")) return 21;
    if (wglMakeCurrent(NULL, NULL) || GetLastError() != ERROR_INVALID_HANDLE ||
        !wglMakeCurrent(dc, main_rc) || !wglDeleteContext(main_rc) ||
        wglGetCurrentContext() || wglDeleteContext(main_rc)) return 22;
    if (!ReleaseDC(hwnd, second) || !ReleaseDC(hwnd, dc) || !DestroyWindow(hwnd)) return 23;
    return 0x474c2201;
}
