#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// One call makes the device and the chain, as most samples of Microsoft do, and
// the chain has a single buffer that Present copies. What is bound stays bound.
enum { WIDTH = 96, HEIGHT = 64, FRAMES = 9 };
#define RES(p) ((ID3D11Resource *)(p))

static HRESULT create(const D3D_FEATURE_LEVEL *levels, UINT count, DXGI_SWAP_CHAIN_DESC *desc,
                      IDXGISwapChain **chain, ID3D11Device **dev, ID3D11DeviceContext **ctx) {
    D3D_FEATURE_LEVEL level = 0;
    HRESULT hr = D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, levels, count,
                                               D3D11_SDK_VERSION, desc, chain, dev, &level, ctx);
    return hr || level == D3D_FEATURE_LEVEL_11_0 ? hr : E_FAIL;
}

uint64_t entry(void) {
    static const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1,
                                               D3D_FEATURE_LEVEL_10_0};
    DXGI_SWAP_CHAIN_DESC desc = {
        .BufferDesc = {.Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 1,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_DISCARD};
    ID3D11Device *dev, *owner;
    ID3D11DeviceContext *ctx;
    IDXGISwapChain *chain;
    ID3D11Texture2D *back, *stage;
    ID3D11RenderTargetView *rtv;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    D3D11_MAPPED_SUBRESOURCE map;

    // Nothing is left behind when the chain is not possible.
    DXGI_SWAP_CHAIN_DESC bad = desc;
    bad.OutputWindow = (HWND)(uintptr_t)0x1234;
    if (SUCCEEDED(create(levels, 3, &bad, &chain, &dev, &ctx)) || chain || dev || ctx)
        return 1;
    // The chain alone keeps the device.
    if (create(levels, 3, &desc, &chain, NULL, NULL))
        return 2;
    if (IDXGISwapChain_GetDevice(chain, &IID_ID3D11Device, (void **)&owner))
        return 3;
    ID3D11Device_Release(owner);
    IDXGISwapChain_Release(chain);
    if (create(levels, 3, &desc, &chain, &dev, &ctx) || !chain || !dev || !ctx)
        return 4;
    if (IDXGISwapChain_GetDesc(chain, &bad) || bad.BufferCount != 1 || bad.SwapEffect != DXGI_SWAP_EFFECT_DISCARD)
        return 5;
    if (IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back) ||
        ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &rtv))
        return 6;
    D3D11_TEXTURE2D_DESC info;
    ID3D11Texture2D_GetDesc(back, &info);
    info.Usage = D3D11_USAGE_STAGING;
    info.BindFlags = 0;
    info.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (info.Width != WIDTH || info.Height != HEIGHT || ID3D11Device_CreateTexture2D(dev, &info, NULL, &stage))
        return 7;
    if (ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs) ||
        ID3D11Device_CreatePixelShader(dev, red11_ps, sizeof(red11_ps), NULL, &ps))
        return 10;
    D3D11_VIEWPORT half = {0, 0, WIDTH / 2, HEIGHT, 0, 1};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &half);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    for (UINT i = 0; i < FRAMES; ++i) {
        const FLOAT color[4] = {(i & 1) ? 1.f : 0.f, (i & 2) ? 1.f : 0.f, 1, 1};
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, color);
        ID3D11DeviceContext_Draw(ctx, 3, 1);
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(back));
        if (ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map))
            return 8;
        const UINT *row = (const UINT *)((const BYTE *)map.pData + (HEIGHT - 1) * map.RowPitch);
        UINT first = row[0], last = row[WIDTH - 1];
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
        if (last != (0xffff0000u | ((i & 1) ? 0xff : 0) | ((i & 2) ? 0xff00 : 0)))
            return 0x20 + i;
        // The shader only writes red.
        if (first != (last | 0xff))
            return 0x10 + i;
        if (IDXGISwapChain_Present(chain, 0, 0))
            return 9;
    }
    return 0xc4a1b011;
}
