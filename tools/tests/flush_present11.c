#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    ID3D11Texture2D *target;
    ID3D11RenderTargetView *view;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 1;
    const FLOAT colors[][4] = {{1,0,0,1}, {0,1,0,1}, {0,0,1,1}};
    for (UINT i = 0; i < 6; ++i) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, colors[i % 3]);
        ID3D11DeviceContext_Flush(ctx);
        if (i % 3 == 1)
            ID3D11DeviceContext_Flush(ctx); // No new work.
        if (i % 3 == 2)
            ID3D11DeviceContext_ClearRenderTargetView(ctx, view, colors[0]);
        if (FAILED(IDXGISwapChain_Present(chain, i % 2, 0)))
            return 2;
    }
    UINT count;
    if (FAILED(IDXGISwapChain_GetLastPresentCount(chain, &count)) || count != 6)
        return 3;
    return 0xf1100000 | count;
}
