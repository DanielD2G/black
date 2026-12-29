// x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror -Wl,--entry,entry,--no-insert-timestamp probes/d3d9.c -ld3d9 -ldxguid -luser32 -o target/d3d9.exe
// Expected guest result 0xd3090708.
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <d3d9.h>
#include <stddef.h>
#include <stdint.h>

#ifndef FRAMES
#define FRAMES 120
#endif

struct vertex {
    float x, y, z, rhw;
    DWORD color;
};

_Static_assert(sizeof(D3DPRESENT_PARAMETERS) == 64 &&
               offsetof(D3DPRESENT_PARAMETERS, hDeviceWindow) == 32 &&
               offsetof(D3DPRESENT_PARAMETERS, Flags) == 52, "D3D9 x64 presentation parameters");
_Static_assert(sizeof(D3DCAPS9) == 304 && offsetof(D3DCAPS9, NumSimultaneousRTs) == 240, "D3D9 caps");
_Static_assert(sizeof(D3DSURFACE_DESC) == 32 && sizeof(D3DLOCKED_RECT) == 16 &&
               sizeof(struct vertex) == 20, "D3D9 x64 surfaces and vertices");

static const struct vertex gradient[] = {
    {1, 1, 0, 1, 0xffff0000}, {9, 1, 0, 1, 0xff00ff00}, {1, 9, 0, 1, 0xff0000ff}
};

static const struct vertex quad[] = {
    {520, 300, 0, 1, 0x80ff0000}, {528, 300, 0, 1, 0x80ff0000},
    {520, 308, 0, 1, 0x80ff0000}, {528, 308, 0, 1, 0x80ff0000}
};
static const WORD indices[] = {0, 1, 2, 2, 1, 3};

uint64_t entry(void) {
    IDirect3D9 *d3d = Direct3DCreate9(D3D_SDK_VERSION);
    D3DDISPLAYMODE mode;
    if (!d3d || IDirect3D9_GetAdapterCount(d3d) != 1 ||
        IDirect3D9_GetAdapterDisplayMode(d3d, 0, &mode) || mode.Format != D3DFMT_X8R8G8B8 ||
        IDirect3D9_CheckDeviceType(d3d, 0, D3DDEVTYPE_HAL, mode.Format, D3DFMT_A8R8G8B8, TRUE))
        return 1;
    HWND window = GetDesktopWindow();
    D3DPRESENT_PARAMETERS pp = {
        .BackBufferWidth = 64, .BackBufferHeight = 48, .BackBufferFormat = D3DFMT_UNKNOWN,
        .SwapEffect = D3DSWAPEFFECT_DISCARD, .hDeviceWindow = window, .Windowed = TRUE
    };
    IDirect3DDevice9 *dev;
    if (IDirect3D9_CreateDevice(d3d, 0, D3DDEVTYPE_HAL, window, D3DCREATE_SOFTWARE_VERTEXPROCESSING, &pp, &dev) ||
        pp.BackBufferFormat != mode.Format || pp.BackBufferCount != 1) return 2;
    D3DCAPS9 caps;
    if (IDirect3D9_GetDeviceCaps(d3d, 0, D3DDEVTYPE_HAL, &caps) || caps.NumSimultaneousRTs != 1 ||
        caps.PixelShaderVersion || caps.VertexShaderVersion ||
        IDirect3DDevice9_GetDeviceCaps(dev, &caps) || !(caps.RasterCaps & D3DPRASTERCAPS_SCISSORTEST) ||
        !(caps.SrcBlendCaps & D3DPBLENDCAPS_SRCALPHA) || !(caps.DestBlendCaps & D3DPBLENDCAPS_INVSRCALPHA) ||
        !(caps.ShadeCaps & D3DPSHADECAPS_COLORGOURAUDRGB) || caps.MaxStreamStride < sizeof(struct vertex))
        return 16;
    IDirect3DSurface9 *back, *rt, *copy;
    if (IDirect3DDevice9_GetBackBuffer(dev, 0, 0, D3DBACKBUFFER_TYPE_MONO, &back) ||
        IDirect3DDevice9_CreateRenderTarget(dev, 640, 480, D3DFMT_A8R8G8B8,
                                           D3DMULTISAMPLE_NONE, 0, FALSE, &rt, NULL) ||
        IDirect3DDevice9_CreateOffscreenPlainSurface(dev, 640, 480, D3DFMT_A8R8G8B8,
                                                    D3DPOOL_SYSTEMMEM, &copy, NULL)) return 3;
    IDirect3DResource9 *resource;
    if (IDirect3DSurface9_QueryInterface(copy, &IID_IDirect3DResource9, (void **)&resource) ||
        IDirect3DResource9_GetType(resource) != D3DRTYPE_SURFACE || IDirect3DResource9_Release(resource) != 1)
        return 4;
    D3DSURFACE_DESC desc;
    D3DLOCKED_RECT map;
    D3DVIEWPORT9 viewport;
    if (IDirect3DSurface9_GetDesc(rt, &desc) || desc.Width != 640 || desc.Height != 480 ||
        desc.Format != D3DFMT_A8R8G8B8 || desc.Usage != D3DUSAGE_RENDERTARGET ||
        IDirect3DSurface9_LockRect(rt, &map, NULL, 0) != D3DERR_INVALIDCALL ||
        IDirect3DDevice9_GetRenderTargetData(dev, back, copy) != D3DERR_INVALIDCALL ||
        IDirect3DDevice9_SetRenderTarget(dev, 0, rt) ||
        IDirect3DDevice9_GetViewport(dev, &viewport) || viewport.Width != 640 || viewport.Height != 480)
        return 5;
    if (IDirect3DDevice9_SetFVF(dev, D3DFVF_XYZRHW | D3DFVF_DIFFUSE) ||
        IDirect3DDevice9_SetRenderState(dev, D3DRS_LIGHTING, FALSE) ||
        IDirect3DDevice9_SetRenderState(dev, D3DRS_SRCBLEND, D3DBLEND_SRCALPHA) ||
        IDirect3DDevice9_SetRenderState(dev, D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA)) return 6;

    struct vertex large[3] = {{0, 0, 0, 1, 0}, {640, 0, 0, 1, 0}, {0, 480, 0, 1, 0}};
    for (unsigned i = 0; i < FRAMES; ++i) {
        DWORD color = 0xff205040 + i;
        large[0].color = large[1].color = large[2].color = color;
        if (IDirect3DDevice9_Clear(dev, 0, NULL, D3DCLEAR_TARGET, 0xff000000, 1.0f, 0) ||
            IDirect3DDevice9_BeginScene(dev) ||
            IDirect3DDevice9_DrawPrimitiveUP(dev, D3DPT_TRIANGLELIST, 1, large, sizeof(*large)) ||
            IDirect3DDevice9_DrawPrimitiveUP(dev, D3DPT_TRIANGLELIST, 1, gradient, sizeof(*gradient)) ||
            IDirect3DDevice9_SetRenderState(dev, D3DRS_ALPHABLENDENABLE, TRUE) ||
            IDirect3DDevice9_DrawIndexedPrimitiveUP(dev, D3DPT_TRIANGLELIST, 0, 4, 2, indices,
                                                    D3DFMT_INDEX16, quad, sizeof(*quad)) ||
            IDirect3DDevice9_SetRenderState(dev, D3DRS_ALPHABLENDENABLE, FALSE) ||
            IDirect3DDevice9_EndScene(dev)) return 7;
        if (IDirect3DDevice9_GetRenderTargetData(dev, rt, copy) ||
            IDirect3DSurface9_LockRect(copy, &map, NULL, D3DLOCK_READONLY) || map.Pitch != 2560) return 8;
        const DWORD *p = map.pBits;
        if (p[0] != color || p[640*240+319] != color || p[640*240+320] != 0xff000000 ||
            p[640*480-1] != 0xff000000) return 9;
        if (p[641] != 0xffff0000 || p[640*3+3] != 0xff804040 || p[640*5+5] != color) return 10;
        if (p[640*300+520] != 0xbf800000 || p[640*304+524] != 0xbf800000 ||
            p[640*307+527] != 0xbf800000 || p[640*308+528] != 0xff000000) return 11;
        if (IDirect3DSurface9_UnlockRect(copy)) return 12;
    }
    RECT part = {5, 7, 7, 8};
    if (IDirect3DDevice9_ColorFill(dev, rt, &part, 0x10203040) ||
        IDirect3DDevice9_GetRenderTargetData(dev, rt, copy) ||
        IDirect3DSurface9_LockRect(copy, &map, &part, D3DLOCK_READONLY) ||
        ((DWORD *)map.pBits)[0] != 0x10203040 || ((DWORD *)map.pBits)[1] != 0x10203040 ||
        IDirect3DSurface9_UnlockRect(copy) || IDirect3DDevice9_SetRenderTarget(dev, 0, back)) return 13;
    if (IDirect3DDevice9_Present(dev, NULL, NULL, NULL, NULL) != D3DERR_NOTAVAILABLE) return 14;
    if (IDirect3DSurface9_Release(back) || IDirect3DSurface9_Release(rt) || IDirect3DSurface9_Release(copy) ||
        IDirect3DDevice9_Release(dev) || IDirect3D9_Release(d3d)) return 15;
    return 0xd3090708;
}
