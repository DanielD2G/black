#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <dxgi1_5.h>
#include <stdint.h>

// A game changes its resolution without a new swap chain. The buffers have the
// new size from the first frame, and nothing is left of the ones before.
#define RES(p) ((ID3D11Resource *)(p))
enum { FLAGS = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static IDXGISwapChain *chain;

// The corner that only the larger size has shows whether the images grew too.
static int corner(ID3D11Texture2D *back, UINT width, UINT height, UINT want) {
    D3D11_TEXTURE2D_DESC desc = {.Width = width, .Height = height, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Usage = D3D11_USAGE_STAGING, .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    ID3D11Texture2D *stage;
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 1;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(back));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 2;
    const BYTE *p = map.pData;
    UINT first = *(const UINT *)p, last = *(const UINT *)(p + (height - 1) * map.RowPitch + (width - 1) * 4);
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11Texture2D_Release(stage);
    return first == want && last == want ? 0 : 3;
}

// Draws frames of one size, with a depth buffer that forces a framebuffer of its own.
static uint64_t play(UINT width, UINT height, UINT frames) {
    ID3D11Texture2D *back, *depth;
    ID3D11RenderTargetView *rtv, *none = NULL;
    ID3D11DepthStencilView *dsv;
    D3D11_TEXTURE2D_DESC desc;
    DXGI_SWAP_CHAIN_DESC swap;
    if (FAILED(IDXGISwapChain_GetDesc(chain, &swap)) || swap.BufferDesc.Width != width ||
        swap.BufferDesc.Height != height)
        return 1;
    if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)))
        return 2;
    ID3D11Texture2D_GetDesc(back, &desc);
    if (desc.Width != width || desc.Height != height)
        return 3;
    desc.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &rtv)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)))
        return 4;
    // The old images still belong to the program, so nothing may change.
    if (IDXGISwapChain_ResizeBuffers(chain, 0, 32, 32, DXGI_FORMAT_UNKNOWN, FLAGS) != DXGI_ERROR_INVALID_CALL)
        return 5;
    for (UINT i = 0; i < frames; ++i) {
        const FLOAT color[4] = {(i & 1) ? 1.f : 0.f, (i & 2) ? 1.f : 0.f, 1, 1};
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, color);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 0);
        UINT want = 0xffff0000u | ((i & 1) ? 0xff : 0) | ((i & 2) ? 0xff00 : 0);
        if (i % 3 == 0 && corner(back, width, height, want))
            return 6;
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 7;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &none, NULL);
    ID3D11DepthStencilView_Release(dsv);
    ID3D11Texture2D_Release(depth);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(back);
    return 0;
}

uint64_t entry(void) {
    static const struct { UINT width, height, count, frames; } sizes[] = {
        {96, 64, 0, 0}, {128, 72, 2, 7}, {64, 128, 3, 8}, {64, 128, 0, 1}, {320, 180, 2, 9}};
    IDXGIFactory1 *factory;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD,
        .Flags = FLAGS};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)))
        return 1;
    // A chain that never showed a frame changes too. Unity does it as it starts.
    for (UINT i = 0; i < sizeof(sizes) / sizeof(*sizes); ++i) {
        if (FAILED(IDXGISwapChain_ResizeBuffers(chain, sizes[i].count, sizes[i].width, sizes[i].height,
                                                DXGI_FORMAT_UNKNOWN, FLAGS)))
            return 0x100 + i;
        uint64_t rc = play(sizes[i].width, sizes[i].height, sizes[i].frames);
        if (rc)
            return 0x1000 + i * 16 + rc;
    }
    // Zero is the size of the window.
    RECT client;
    if (FAILED(IDXGISwapChain_ResizeBuffers(chain, 0, 0, 0, DXGI_FORMAT_UNKNOWN, FLAGS)) ||
        !GetClientRect(swap.OutputWindow, &client))
        return 2;
    if (play(client.right, client.bottom, 2))
        return 3;
    if (IDXGISwapChain_ResizeBuffers(chain, 0, 64, 64, DXGI_FORMAT_UNKNOWN,
                                     FLAGS | DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT) !=
        DXGI_ERROR_INVALID_CALL)
        return 4;
    return 0x7e512e11;
}
