#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// A frame as many games make it: every target is cleared first, and drawn on
// after another one was bound. A clear is part of the pass that draws, so the
// frame has two passes and neither reads back what a clear left. The suite
// counts them.
#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define TRY(call) do { if (FAILED(call)) return 0xbad0000 + __LINE__; } while (0)
enum { SIDE = 32, FRAMES = 6 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;

static HRESULT open(IDXGISwapChain **chain) {
    IDXGIDevice *owner;
    IDXGIAdapter *adapter;
    IDXGIFactory *factory;
    DXGI_SWAP_CHAIN_DESC desc = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = FMT(R8G8B8A8_UNORM)}, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .OutputWindow = GetDesktopWindow(),
        .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_DISCARD};
    HRESULT hr = ID3D11Device_QueryInterface(dev, &IID_IDXGIDevice, (void **)&owner);
    if (!hr)
        hr = IDXGIDevice_GetAdapter(owner, &adapter);
    if (!hr)
        hr = IDXGIAdapter_GetParent(adapter, &IID_IDXGIFactory, (void **)&factory);
    return hr ? hr : IDXGIFactory_CreateSwapChain(factory, (IUnknown *)dev, &desc, chain);
}

// Green over the left half of a target.
static HRESULT pipeline(void) {
    static const float vertices[6][8] = {
        {-1, -1, .5f, 1, 0, 1, 0, 1}, {-1, 1, .5f, 1, 0, 1, 0, 1}, {0, 1, .5f, 1, 0, 1, 0, 1},
        {-1, -1, .5f, 1, 0, 1, 0, 1}, {0, 1, .5f, 1, 0, 1, 0, 1}, {0, -1, .5f, 1, 0, 1, 0, 1}};
    static const float scale[4] = {1, 1, 1, 1}, look[3][4] = {{1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}};
    const D3D11_BUFFER_DESC mesh = {.ByteWidth = sizeof(vertices), .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC constants = {.ByteWidth = sizeof(scale), .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const D3D11_SUBRESOURCE_DATA corners = {vertices, 0, 0}, scaled = {scale, 0, 0}, looked = {look, 0, 0};
    const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, FMT(R32G32B32A32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    const D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const UINT stride = sizeof(*vertices), offset = 0;
    ID3D11Buffer *buffer, *scales, *looks;
    ID3D11InputLayout *layout;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    HRESULT hr = ID3D11Device_CreateBuffer(dev, &mesh, &corners, &buffer);
    if (!hr)
        hr = ID3D11Device_CreateBuffer(dev, &constants, &scaled, &scales);
    constants.ByteWidth = sizeof(look);
    if (!hr)
        hr = ID3D11Device_CreateBuffer(dev, &constants, &looked, &looks);
    if (!hr)
        hr = ID3D11Device_CreateInputLayout(dev, elements, 2, faded_vs, sizeof(faded_vs), &layout);
    if (!hr)
        hr = ID3D11Device_CreateVertexShader(dev, faded_vs, sizeof(faded_vs), NULL, &vertex);
    if (!hr)
        hr = ID3D11Device_CreatePixelShader(dev, faded_ps, sizeof(faded_ps), NULL, &pixel);
    if (hr)
        return hr;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &buffer, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &scales);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    return S_OK;
}

uint64_t entry(void) {
    static const FLOAT red[4] = {1, 0, 0, 1}, blue[4] = {0, 0, 1, 1};
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    IDXGISwapChain *chain;
    ID3D11Texture2D *back, *texture, *depth, *stage;
    ID3D11RenderTargetView *window, *view;
    ID3D11DepthStencilView *deep;
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx));
    TRY(pipeline());
    TRY(open(&chain));
    TRY(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back));
    TRY(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &window));
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &texture));
    TRY(ID3D11Device_CreateRenderTargetView(dev, RES(texture), NULL, &view));
    desc.Format = FMT(D24_UNORM_S8_UINT);
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth));
    TRY(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &deep));

    for (UINT i = 0; i < FRAMES; ++i) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, deep);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, red);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, deep, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &window, NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, window, blue);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, deep);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &window, NULL);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    }

    desc.Format = FMT(R8G8B8A8_UNORM);
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage));
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(texture));
    D3D11_MAPPED_SUBRESOURCE map;
    TRY(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map));
    for (UINT i = 0; i < SIDE * SIDE; ++i)
        if (((const uint32_t *)((const BYTE *)map.pData + i / SIDE * map.RowPitch))[i % SIDE] !=
            (i % SIDE < SIDE / 2 ? 0xff00ff00 : 0xff0000ff))
            return (uint64_t)(i + 1) << 32 | 0xbad0000;
    return 0xba55e511;
}
