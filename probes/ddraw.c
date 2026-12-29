// x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror -Wl,--entry,entry,--no-insert-timestamp probes/ddraw.c -lddraw -ldxguid -luser32 -o target/ddraw.exe
// Expected guest result 0xdd220708.
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <ddraw.h>
#include <stdint.h>
#include <stddef.h>

#ifdef _WIN64
_Static_assert(sizeof(DDSURFACEDESC) == 120 && sizeof(DDSURFACEDESC2) == 136, "x64 surface descriptors");
_Static_assert(offsetof(DDSURFACEDESC2, lpSurface) == 40 &&
               offsetof(DDSURFACEDESC2, ddpfPixelFormat) == 80 &&
               offsetof(DDSURFACEDESC2, ddsCaps) == 112, "x64 surface fields");
_Static_assert(sizeof(DDBLTFX) == 128 && offsetof(DDBLTFX, dwFillColor) == 104, "x64 blit effects");
#endif

#ifndef FRAMES
#define FRAMES 120
#endif

static BOOL WINAPI adapter(GUID *id, char *description, char *name, void *ctx) {
    if (!id && description && description[0] && name && name[0])
        ++*(int *)ctx;
    return DDENUMRET_CANCEL;
}

static HRESULT WINAPI mode(DDSURFACEDESC2 *d, void *ctx) {
    if (d->dwSize == sizeof(*d) && d->dwHeight == 480 && d->dwWidth == 640 &&
        d->ddpfPixelFormat.dwRGBBitCount == 16 && d->lPitch == 1280)
        ++*(int *)ctx;
    return DDENUMRET_CANCEL;
}

static HRESULT fill(IDirectDrawSurface7 *s, DWORD rgb) {
    DDBLTFX effect = { .dwSize = sizeof(effect), .dwFillColor = rgb };
    return IDirectDrawSurface7_Blt(s, NULL, NULL, NULL, DDBLT_COLORFILL | DDBLT_WAIT, &effect);
}

uint64_t entry(void) {
    int count = 0;
    if (DirectDrawEnumerateA(adapter, &count) || count != 1) return 1;
    IDirectDraw *legacy;
    if (DirectDrawCreate(NULL, &legacy, NULL)) return 2;
    IDirectDraw7 *dd;
    if (IDirectDraw_QueryInterface(legacy, &IID_IDirectDraw7, (void **)&dd)) return 3;
    DDSURFACEDESC old = { .dwSize = sizeof(old) };
    if (IDirectDraw_GetDisplayMode(legacy, &old) || !old.dwWidth || old.ddpfPixelFormat.dwRGBBitCount != 32)
        return 4;
    IDirectDraw7_Release(dd);
    IDirectDraw_Release(legacy);

    if (DirectDrawCreateEx(NULL, (void **)&dd, &IID_IDirectDraw7, NULL)) return 5;
    DDSURFACEDESC2 info = { .dwSize = sizeof(info), .dwFlags = DDSD_WIDTH | DDSD_HEIGHT | DDSD_PIXELFORMAT,
        .dwWidth = 640, .dwHeight = 480, .ddpfPixelFormat = { .dwRGBBitCount = 16 } };
    if (IDirectDraw7_EnumDisplayModes(dd, 0, &info, &count, mode) || count != 2) return 6;
    if (IDirectDraw7_SetCooperativeLevel(dd, GetDesktopWindow(), DDSCL_EXCLUSIVE | DDSCL_FULLSCREEN) ||
        IDirectDraw7_SetDisplayMode(dd, 640, 480, 32, 60, 0)) return 7;
    DDSURFACEDESC2 primary = { .dwSize = sizeof(primary), .dwFlags = DDSD_CAPS | DDSD_BACKBUFFERCOUNT,
        .dwBackBufferCount = 1, .ddsCaps = { .dwCaps = DDSCAPS_PRIMARYSURFACE | DDSCAPS_COMPLEX | DDSCAPS_FLIP } };
    IDirectDrawSurface7 *front, *back, *frame, *small;
    DDSCAPS2 caps = { .dwCaps = DDSCAPS_BACKBUFFER };
    if (IDirectDraw7_CreateSurface(dd, &primary, &front, NULL) ||
        IDirectDrawSurface7_GetAttachedSurface(front, &caps, &back) ||
        IDirectDrawSurface7_GetSurfaceDesc(front, &info) || info.dwWidth != 640 ||
        info.dwHeight != 480 || info.lPitch != 2560 || info.dwBackBufferCount != 1 ||
        !(info.ddsCaps.dwCaps & DDSCAPS_FRONTBUFFER)) return 8;

    DDSURFACEDESC2 desc = { .dwSize = sizeof(desc), .dwFlags = DDSD_CAPS | DDSD_WIDTH | DDSD_HEIGHT,
        .dwWidth = 640, .dwHeight = 480, .ddsCaps = { .dwCaps = DDSCAPS_OFFSCREENPLAIN | DDSCAPS_SYSTEMMEMORY } };
    if (IDirectDraw7_CreateSurface(dd, &desc, &frame, NULL)) return 9;
    desc.dwWidth = 3;
    desc.dwHeight = 2;
    desc.dwFlags |= DDSD_PIXELFORMAT;
    desc.ddpfPixelFormat = (DDPIXELFORMAT){ .dwSize = sizeof(DDPIXELFORMAT), .dwFlags = DDPF_RGB,
        .dwRGBBitCount = 16, .dwRBitMask = 0xf800, .dwGBitMask = 0x07e0, .dwBBitMask = 0x001f };
    if (IDirectDraw7_CreateSurface(dd, &desc, &small, NULL) || fill(small, 0x001f)) return 10;
    RECT piece = {1, 0, 3, 2};
    if (IDirectDrawSurface7_Lock(small, &piece, &info, DDLOCK_WAIT, NULL) || info.lPitch != 8 ||
        info.dwWidth != 3 || (info.dwFlags & DDSD_LPSURFACE) || !info.lpSurface) return 11;
    WORD *row = info.lpSurface;
    if (row[0] != 0x001f || row[1] != 0x001f || row[4] != 0x001f || row[5] != 0x001f) return 12;
    row[0] = 0xf800;
    row[1] = 0x07e0;
    row[4] = 0xffff;
    if (fill(small, 0) != DDERR_SURFACEBUSY || IDirectDrawSurface7_Unlock(small, &piece)) return 13;
    DDCOLORKEY key = {0x001f, 0x001f};
    if (IDirectDrawSurface7_SetColorKey(small, DDCKEY_SRCBLT, &key)) return 14;
    RECT target = {1, 1, 7, 5};
    IDirectDrawClipper *clip;
    struct {
        RGNDATAHEADER header;
        RECT rects[2];
    } region = {
        {sizeof(RGNDATAHEADER), RDH_RECTANGLES, 2, 2 * sizeof(RECT), {1, 1, 7, 4}},
        {{1, 1, 5, 3}, {3, 2, 7, 4}}
    };
    DWORD bytes = 0;
    if (DirectDrawCreateClipper(0, &clip, NULL) ||
        IDirectDrawClipper_SetClipList(clip, (RGNDATA *)&region, 0) ||
        IDirectDrawClipper_GetClipList(clip, NULL, NULL, &bytes) ||
        bytes != sizeof(RGNDATAHEADER) + 3 * sizeof(RECT)) return 20;
    if (fill(frame, 0x123456) || IDirectDrawSurface7_SetClipper(frame, clip) ||
        IDirectDrawSurface7_BltFast(frame, 0, 0, small, NULL, 0) != DDERR_BLTFASTCANTCLIP ||
        IDirectDrawSurface7_Blt(frame, &target, small, NULL, 0, NULL) ||
        IDirectDrawSurface7_Lock(frame, NULL, &info, DDLOCK_READONLY, NULL)) return 21;
    DWORD *clipped = info.lpSurface;
    if (clipped[641] != 0xff || clipped[643] != 0xff0000 || clipped[645] != 0x123456 ||
        clipped[2*640+6] != 0x00ff00 || clipped[3*640+1] != 0x123456 ||
        clipped[3*640+4] != 0xffffff || clipped[4*640+4] != 0x123456) return 22;
    if (IDirectDrawSurface7_Unlock(frame, NULL) || IDirectDrawSurface7_SetClipper(frame, NULL) ||
        IDirectDrawClipper_Release(clip)) return 23;

    for (unsigned i = 0; i < FRAMES; ++i) {
        DWORD background = 0x203040 + i;
        if (fill(frame, background) ||
            IDirectDrawSurface7_Blt(frame, &target, small, NULL, DDBLT_KEYSRC, NULL) ||
            IDirectDrawSurface7_BltFast(back, 0, 0, frame, NULL, DDBLTFAST_WAIT) ||
            IDirectDrawSurface7_Flip(front, NULL, DDFLIP_WAIT)) return 15;
        if (IDirectDrawSurface7_Lock(front, NULL, &info, DDLOCK_READONLY, NULL)) return 16;
        DWORD *pixels = info.lpSurface;
        if (pixels[0] != background || pixels[641] != background || pixels[643] != 0xff0000 ||
            pixels[2*640+6] != 0x00ff00 || pixels[3*640+4] != 0xffffff ||
            pixels[4*640+6] != background || pixels[640*480-1] != background) return 17;
        if (IDirectDrawSurface7_Unlock(front, NULL)) return 18;
    }
    if (IDirectDrawSurface7_Release(small) || IDirectDrawSurface7_Release(frame) ||
        IDirectDrawSurface7_Release(back) || IDirectDrawSurface7_Release(front) ||
        IDirectDraw7_RestoreDisplayMode(dd) || IDirectDraw7_Release(dd)) return 19;
    return 0xdd220708;
}
