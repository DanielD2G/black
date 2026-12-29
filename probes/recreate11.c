#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

// Releases a device that still has work nobody submitted and creates another
// one, as a renderer that restarts does. The new one may get the addresses of
// the old one, and must know nothing of what it left behind.
#define RES(p) ((ID3D11Resource *)(p))
enum { SIDE = 16, DEVICES = 8, PAINTS = 30 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *image, *stage;
static ID3D11RenderTargetView *view;
static ID3D11Buffer *constants;

static int start(void) {
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    const D3D11_BUFFER_DESC buffer = {.ByteWidth = 256, .Usage = D3D11_USAGE_DYNAMIC,
        .BindFlags = D3D11_BIND_CONSTANT_BUFFER, .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &image)))
        return 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    return SUCCEEDED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) &&
           SUCCEEDED(ID3D11Device_CreateRenderTargetView(dev, RES(image), NULL, &view)) &&
           SUCCEEDED(ID3D11Device_CreateBuffer(dev, &buffer, NULL, &constants));
}

static void stop(void) {
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11Buffer_Release(constants);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(image);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
}

static int clear(UINT i) {
    const FLOAT color[4] = {(i & 1) ? 1.f : 0.f, (i & 2) ? 1.f : 0.f, (i & 4) ? 1.f : 0.f, 1};
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(constants), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
        return 0;
    *(UINT *)map.pData = i;
    ID3D11DeviceContext_Unmap(ctx, RES(constants), 0);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, color);
    return 1;
}

static int shows(UINT i) {
    const UINT want = 0xff000000u | ((i & 1) ? 0xff : 0) | ((i & 2) ? 0xff00 : 0) | ((i & 4) ? 0xff0000 : 0);
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(image));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 0;
    const UINT got = ((const UINT *)((const BYTE *)map.pData + (SIDE - 1) * map.RowPitch))[SIDE - 1];
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return got == want;
}

uint64_t entry(void) {
    UINT color = 0;
    for (UINT i = 0; i < DEVICES; ++i) {
        if (!start())
            return 0x100 + i;
        for (UINT j = 0; j < PAINTS; ++j)
            if (!clear(++color) || !shows(color))
                return 0x200 + i;
        // Nothing submits this one.
        if (!clear(++color))
            return 0x300 + i;
        stop();
    }
    return 0x4ec4ea7e;
}
