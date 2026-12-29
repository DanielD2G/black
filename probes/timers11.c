// What an engine with a GPU timer does: every pass has a timestamp in front of its
// draws and another one behind them, and they are read some frames later. Black
// measures the same passes to choose how to draw them, with timestamps of its own,
// and the program may not notice.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
enum { SIDE = 256, PASSES = 20, DRAWS = 4, FRAMES = 60, LATE = 4 };

typedef struct { float x, y, z, w, u, v; } Vertex;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Query *stamps[LATE][PASSES][2];

void *memset(void *to, int value, size_t size) {
    for (volatile uint8_t *p = to; size--;)
        *p++ = value;
    return to;
}

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, &init, out));
}

static uint64_t read(uint32_t frame) {
    for (uint32_t pass = 0; pass < PASSES; ++pass) {
        UINT64 ticks[2] = {0, 0};
        for (uint32_t i = 0; i < 2; ++i) {
            const ULONGLONG start = GetTickCount64();
            HRESULT hr;
            while ((hr = ID3D11DeviceContext_GetData(ctx, (ID3D11Asynchronous *)stamps[frame % LATE][pass][i],
                                                     &ticks[i], sizeof(ticks[i]), 0)) == S_FALSE)
                if (GetTickCount64() - start > 5000)
                    return 0x20000 + frame * 256 + pass;
            if (hr != S_OK || !ticks[i])
                return 0x30000 + frame * 256 + pass;
        }
        if (ticks[1] < ticks[0])
            return 0x40000 + frame * 256 + pass;
    }
    return 0;
}

uint64_t entry(void) {
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *color, *depth, *texture;
    ID3D11RenderTargetView *targets[PASSES];
    ID3D11DepthStencilView *dsv;
    for (uint32_t i = 0; i < PASSES; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &color)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(color), NULL, &targets[i])))
            return 2;
    desc.Format = DXGI_FORMAT_D32_FLOAT;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)))
        return 3;
    static uint32_t texels[32 * 32];
    for (uint32_t i = 0; i < 32 * 32; ++i)
        texels[i] = i * 2654435761u;
    desc.Width = desc.Height = 32;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = texels, .SysMemPitch = 32 * 4};
    D3D11_SAMPLER_DESC smooth = {.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        .AddressU = D3D11_TEXTURE_ADDRESS_WRAP, .AddressV = D3D11_TEXTURE_ADDRESS_WRAP,
        .AddressW = D3D11_TEXTURE_ADDRESS_WRAP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    D3D11_DEPTH_STENCIL_DESC less = {.DepthEnable = TRUE, .DepthFunc = D3D11_COMPARISON_LESS_EQUAL,
                                     .DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ALL};
    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const Vertex quad[] = {{-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {-1, -1, 0, 1, 0, 1},
                                  {-1, -1, 0, 1, 0, 1}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1}};
    static const float at[] = {1, 1, 1, 1, 0, 0, .25f, 0}, how[] = {1, 1, 1, 1, 1, .5f, .5f, .5f, .25f, .25f, .25f, .25f};
    ID3D11ShaderResourceView *srv;
    ID3D11SamplerState *sampler;
    ID3D11DepthStencilState *test;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *shade;
    ID3D11InputLayout *layout;
    ID3D11Buffer *vertices, *place, *look;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &data, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(texture), NULL, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &smooth, &sampler)) ||
        FAILED(ID3D11Device_CreateDepthStencilState(dev, &less, &test)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, prime_vs, sizeof(prime_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, prime_vs, sizeof(prime_vs), &layout)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, prime_long_ps, sizeof(prime_long_ps), NULL, &shade)) ||
        !buffer(&vertices, sizeof(quad), D3D11_BIND_VERTEX_BUFFER, quad) ||
        !buffer(&place, sizeof(at), D3D11_BIND_CONSTANT_BUFFER, at) ||
        !buffer(&look, sizeof(how), D3D11_BIND_CONSTANT_BUFFER, how))
        return 4;
    const D3D11_QUERY_DESC query = {.Query = D3D11_QUERY_TIMESTAMP};
    for (uint32_t i = 0; i < LATE * PASSES * 2; ++i)
        if (FAILED(ID3D11Device_CreateQuery(dev, &query, &(&stamps[0][0][0])[i])))
            return 5;
    const UINT stride = sizeof(Vertex), zero = 0;
    const FLOAT back[] = {.125f, .25f, .5f, .75f};
    const D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices, &stride, &zero);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, shade, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &place);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &look);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, test, 0);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);

    for (uint32_t frame = 0; frame < FRAMES + LATE; ++frame) {
        const uint64_t error = frame < LATE ? 0 : read(frame);
        if (error)
            return error;
        if (frame >= FRAMES)
            continue;
        for (uint32_t pass = 0; pass < PASSES; ++pass) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &targets[pass], dsv);
            ID3D11DeviceContext_ClearRenderTargetView(ctx, targets[pass], back);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)stamps[frame % LATE][pass][0]);
            for (uint32_t i = 0; i < DRAWS; ++i)
                ID3D11DeviceContext_Draw(ctx, 6, 0);
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)stamps[frame % LATE][pass][1]);
        }
        ID3D11Texture2D *shown;
        ID3D11RenderTargetView *view;
        if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&shown)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(shown), NULL, &view)))
            return 6;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, back);
        ID3D11RenderTargetView_Release(view);
        ID3D11Texture2D_Release(shown);
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 0x10000 + frame;
    }
    return 0x54494d45;
}
