#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Images that nobody has written: they are copied, shown, or drawn on with
// something that has faded away. All of them hold zeros, and a frame can be
// shown whatever was done in it.
#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define TRY(call) do { if (FAILED(call)) return 0xbad0000 + __LINE__; } while (0)
#define EXPECT(value, want) do { uint32_t at_; if ((at_ = differs(value, want))) \
    return (uint64_t)at_ << 32 | (0xbad0000 + __LINE__); } while (0)
enum { SIDE = 32, FRAMES = 5, LEVELS = 3 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *stage;
static ID3D11BlendState *blended;

// 0, or 1 and the first texel of the copy that is not WANT.
static uint32_t differs(ID3D11Texture2D *texture, uint32_t want) {
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(texture));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return ~0u;
    uint32_t found = 0;
    for (UINT i = 0; !found && i < SIDE * SIDE; ++i)
        if (((const uint32_t *)((const BYTE *)map.pData + i / SIDE * map.RowPitch))[i % SIDE] != want)
            found = i + 1;
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return found;
}

static HRESULT target(ID3D11Texture2D **texture, ID3D11RenderTargetView **view) {
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    HRESULT hr = ID3D11Device_CreateTexture2D(dev, &desc, NULL, texture);
    return hr ? hr : ID3D11Device_CreateRenderTargetView(dev, RES(*texture), NULL, view);
}

static HRESULT buffer(IDXGISwapChain *chain, ID3D11Texture2D **back, ID3D11RenderTargetView **view) {
    HRESULT hr = IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)back);
    return hr ? hr : ID3D11Device_CreateRenderTargetView(dev, RES(*back), NULL, view);
}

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

// A triangle over the whole target, whose constants give it an opacity of zero.
static HRESULT pipeline(void) {
    static float vertices[3][8];
    for (UINT i = 0; i < 3; ++i) {
        vertices[i][0] = i == 2 ? 3 : -1;
        vertices[i][1] = i == 1 ? 3 : -1;
        vertices[i][3] = 1;
        for (UINT c = 4; c < 8; ++c)
            vertices[i][c] = 1;
    }
    static const float scale[4] = {1, 1, 1, 1}, look[3][4];
    const D3D11_BUFFER_DESC mesh = {.ByteWidth = sizeof(vertices), .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC constants = {.ByteWidth = sizeof(scale), .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const D3D11_SUBRESOURCE_DATA corners = {vertices, 0, 0}, scaled = {scale, 0, 0}, looked = {look, 0, 0};
    const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, FMT(R32G32B32A32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const D3D11_BLEND_DESC blend = {.RenderTarget[0] = {TRUE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA,
        D3D11_BLEND_OP_ADD, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD, 15}};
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
    if (!hr)
        hr = ID3D11Device_CreateBlendState(dev, &blend, &blended);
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
    ID3D11DeviceContext_OMSetBlendState(ctx, blended, NULL, UINT32_MAX);
    return S_OK;
}

static void faded(ID3D11RenderTargetView *view) {
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
}

uint64_t entry(void) {
    static const FLOAT white[4] = {1, 1, 1, 1}, color[4] = {1, 0, 1, 1};
    IDXGISwapChain *chain;
    ID3D11Texture2D *back, *kept, *drawn, *never, *pair, *levels, *blocks;
    ID3D11RenderTargetView *window, *keep, *draw, *none, *both[2];
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .Usage = D3D11_USAGE_STAGING,
        .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx));
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage));
    TRY(pipeline());

    // The window before anything was drawn on it: copied, and shown.
    TRY(open(&chain));
    TRY(buffer(chain, &back, &window));
    TRY(target(&kept, &keep));
    ID3D11DeviceContext_ClearRenderTargetView(ctx, keep, white);
    ID3D11DeviceContext_CopyResource(ctx, RES(kept), RES(back));
    EXPECT(kept, 0);
    for (UINT i = 0; i < FRAMES; ++i)
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    EXPECT(back, 0);

    // New images, where all that is drawn in a frame has faded away.
    ID3D11RenderTargetView_Release(window);
    ID3D11Texture2D_Release(back);
    TRY(IDXGISwapChain_ResizeBuffers(chain, 0, SIDE, SIDE, DXGI_FORMAT_UNKNOWN, 0));
    TRY(buffer(chain, &back, &window));
    for (UINT i = 0; i < FRAMES; ++i) {
        faded(window);
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    }
    faded(window);
    EXPECT(back, 0);

    // Once all of them hold a color, it stays.
    for (UINT i = 0; i < FRAMES; ++i) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, window, color);
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    }
    for (UINT i = 0; i < FRAMES; ++i) {
        faded(window);
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    }
    for (UINT i = 0; i < FRAMES; ++i)
        TRY(IDXGISwapChain_Present(chain, 0, 0));
    EXPECT(back, 0xffff00ff);

    // Textures: one that only got such a draw, one that got nothing, and two at
    // once of which one had contents.
    TRY(target(&drawn, &draw));
    faded(draw);
    EXPECT(drawn, 0);
    TRY(target(&never, &none));
    ID3D11DeviceContext_CopyResource(ctx, RES(back), RES(never));
    EXPECT(back, 0);
    TRY(target(&never, &none));
    EXPECT(never, 0);
    TRY(target(&pair, &both[1]));
    both[0] = keep;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, keep, color);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 2, both, NULL);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    EXPECT(pair, 0);
    EXPECT(kept, 0xffff00ff);

    // A level of a layer, plain and in blocks.
    desc = (D3D11_TEXTURE2D_DESC){.Width = SIDE << 1, .Height = SIDE << 1, .MipLevels = LEVELS, .ArraySize = 2,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &levels));
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(stage), 0, 0, 0, 0, RES(levels), LEVELS + 1, NULL);
    D3D11_MAPPED_SUBRESOURCE map;
    TRY(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map));
    for (UINT i = 0; i < SIDE * 4; ++i)
        if (((const BYTE *)map.pData)[(SIDE - 1) * map.RowPitch + i])
            return 0xbad0000 + __LINE__;
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    desc.Format = FMT(BC1_UNORM);
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &blocks));
    desc = (D3D11_TEXTURE2D_DESC){.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(BC1_UNORM), .SampleDesc = {1, 0}, .Usage = D3D11_USAGE_STAGING,
        .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    ID3D11Texture2D *packed;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &packed));
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(packed), 0, 0, 0, 0, RES(blocks), LEVELS + 1, NULL);
    TRY(ID3D11DeviceContext_Map(ctx, RES(packed), 0, D3D11_MAP_READ, 0, &map));
    for (UINT i = 0; i < SIDE / 4 * 8; ++i)
        if (((const BYTE *)map.pData)[(SIDE / 4 - 1) * map.RowPitch + i])
            return 0xbad0000 + __LINE__;
    ID3D11DeviceContext_Unmap(ctx, RES(packed), 0);
    return 0x0b1a4c11;
}
