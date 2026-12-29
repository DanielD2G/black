// Draws the same scene for many frames, first its depth and then its colors,
// with small passes that use the images of the scene too and come and go. What
// Black learns from a pass, such as whether its depth should go first, must
// stay with that pass, and the image may not depend on it. The reference blends
// every draw in a way that changes nothing, so that they all go in order.
//
// With SPRITES, that many of them come between the clear and the scene, on the same
// images. They have no use for the depth, so its clear goes on waiting for the scene,
// and what has faded away among them is not drawn at all. Every fifth frame is a menu:
// instead of the scene it has a small picture with a depth of its own, so the clear
// waits until the next frame, which may use it for something else.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
#ifndef FRAMES
#define FRAMES 160
#endif
#ifndef SPRITES
#define SPRITES 0
#endif
enum { SIDE = 384, DRAWS = 192, FEW = 3, LATE = 3 };

typedef struct { float x, y, z, w, u, v; } Vertex;
typedef struct { float scale[4], offset[4]; } Place;
typedef struct { float color[4], params[4], tint[4]; } Look;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11PixelShader *shade, *flat;
static ID3D11BlendState *solid, *apart, *nothing, *over;
static ID3D11DepthStencilState *test, *none;
static ID3D11Buffer *place, *look;
static ID3D11RenderTargetView *scene, *side, *photo;
static ID3D11DepthStencilView *depth, *first, *close;
static uint32_t reference[2][SIDE * SIDE];

void *memset(void *to, int value, size_t size) {
    for (volatile uint8_t *p = to; size--;)
        *p++ = value;
    return to;
}

static int update(ID3D11Buffer *buffer, const void *data, uint32_t size) {
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(buffer), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
        return 0;
    for (uint32_t i = 0; i < size / 4; ++i)
        ((uint32_t *)map.pData)[i] = ((const uint32_t *)data)[i];
    ID3D11DeviceContext_Unmap(ctx, RES(buffer), 0);
    return 1;
}

// The later ones are nearer, so in this order every pixel is shaded many times.
static int draw(uint32_t from, uint32_t count, int colors) {
    for (uint32_t i = from; i < from + count; ++i) {
        const float x = (float)(i * 37 % 64) / 64 - .5f, y = (float)(i * 23 % 64) / 64 - .5f;
        const Place at = {{.75f, .75f, 1, 1}, {x, y, .9f - (float)i / 256, 0}};
        const Look how = {{(float)(i % 8) / 8, (float)(i % 5) / 5, (float)(i % 3) / 3, 1},
                          {1, .5f, .5f, .5f}, {.25f, .5f, .25f, .25f}};
        if (!update(place, &at, sizeof(at)) || (colors && !update(look, &how, sizeof(how))))
            return 0;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    return 1;
}

// The reference does without those that have faded away.
static int sprites(int plain) {
    ID3D11DeviceContext_OMSetBlendState(ctx, over, NULL, ~0u);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, none, 0);
    ID3D11DeviceContext_PSSetShader(ctx, flat, NULL, 0);
    for (int i = 0; i < SPRITES; ++i) {
        const int faded = i % 4 == 1;
        const Place at = {{.25f, .25f, 1, 1}, {(float)(i * 29 % 32) / 16 - 1, (float)(i * 11 % 32) / 16 - 1, .5f, 0}};
        const Look how = {{(float)(i % 7) / 7, (float)(i % 5) / 5, (float)(i % 3) / 3, faded ? 0 : .5f}, {0}, {0}};
        if (plain && faded)
            continue;
        if (!update(place, &at, sizeof(at)) || !update(look, &how, sizeof(how)))
            return 0;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    ID3D11DeviceContext_OMSetBlendState(ctx, plain ? apart : solid, NULL, ~0u);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, test, 0);
    ID3D11DeviceContext_PSSetShader(ctx, shade, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &side, NULL);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &scene, depth);
    return 1;
}

static int small(void) {
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &side, NULL);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &scene, depth);
    return draw(DRAWS, FEW, 1);
}

static int picture(void) {
    const FLOAT back[4] = {0};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &photo, close);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, photo, back);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, close, D3D11_CLEAR_DEPTH, 1, 0);
    return draw(0, FEW, 1);
}

static int frame(uint32_t i, int plain) {
    const FLOAT back[] = {.125f, .25f, .5f, .75f};
    ID3D11DeviceContext_OMSetBlendState(ctx, nothing, NULL, ~0u);
    ID3D11DeviceContext_PSSetShader(ctx, flat, NULL, 0);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, first, D3D11_CLEAR_DEPTH, 1, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, first);
    if (!draw(0, DRAWS, 0))
        return 0;
    ID3D11DeviceContext_OMSetBlendState(ctx, plain ? apart : solid, NULL, ~0u);
    ID3D11DeviceContext_PSSetShader(ctx, shade, NULL, 0);
    // What this one draws is cleared before the scene.
    if (i % 7 == 2 && !small())
        return 0;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &side, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, scene, back);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, depth, D3D11_CLEAR_DEPTH, 1, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &scene, depth);
    if (SPRITES && !sprites(plain))
        return 0;
    if (SPRITES && i % 5 == 3)
        return picture();
    if (!draw(0, DRAWS, 1))
        return 0;
    return i % 5 == 3 || (small() && (i % 11 != 5 || small()));
}

static uint64_t compare(ID3D11Texture2D *stage, uint32_t i, int fill) {
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 20;
    uint32_t *known = reference[i % 5 == 3];
    uint64_t error = 0;
    for (uint32_t y = 0; y < SIDE && !error; ++y)
        for (uint32_t x = 0; x < SIDE && !error; ++x) {
            const uint32_t value = ((uint32_t *)((uint8_t *)map.pData + y * map.RowPitch))[x];
            if (fill)
                known[y * SIDE + x] = value;
            else if (known[y * SIDE + x] != value)
                error = 0xeeull << 56 | (uint64_t)i << 32 | y << 16 | x;
        }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind, .Usage = data ? D3D11_USAGE_DEFAULT : D3D11_USAGE_DYNAMIC,
        .CPUAccessFlags = data ? 0 : D3D11_CPU_ACCESS_WRITE};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, data ? &init : NULL, out));
}

static int blend(ID3D11BlendState **out, int enable, int mask, D3D11_BLEND from, D3D11_BLEND to) {
    D3D11_BLEND_DESC desc = {.RenderTarget = {{.BlendEnable = enable, .SrcBlend = from,
        .DestBlend = to, .BlendOp = D3D11_BLEND_OP_ADD, .SrcBlendAlpha = D3D11_BLEND_ONE,
        .DestBlendAlpha = to, .BlendOpAlpha = D3D11_BLEND_OP_ADD, .RenderTargetWriteMask = (UINT8)mask}}};
    return SUCCEEDED(ID3D11Device_CreateBlendState(dev, &desc, out));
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
    ID3D11Texture2D *color, *other, *little, *depths[3], *stage[LATE], *texture;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &color)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(color), NULL, &scene)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &other)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(other), NULL, &side)))
        return 2;
    desc.Width = desc.Height = SIDE / 4;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &little)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(little), NULL, &photo)))
        return 2;
    desc.Width = desc.Height = SIDE;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    for (int i = 0; i < LATE; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage[i])))
            return 3;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    desc.Format = DXGI_FORMAT_D32_FLOAT;
    ID3D11DepthStencilView **const deep[] = {&depth, &first, &close};
    for (int i = 0; i < 3; ++i) {
        desc.Width = desc.Height = i < 2 ? SIDE : SIDE / 4;
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depths[i])) ||
            FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depths[i]), NULL, deep[i])))
            return 4;
    }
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
    D3D11_DEPTH_STENCIL_DESC off = {.DepthEnable = FALSE, .DepthFunc = D3D11_COMPARISON_ALWAYS};
    D3D11_RASTERIZER_DESC both = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE, .DepthClipEnable = TRUE};
    ID3D11ShaderResourceView *srv;
    ID3D11SamplerState *sampler;
    ID3D11RasterizerState *raster;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &data, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(texture), NULL, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &smooth, &sampler)) ||
        FAILED(ID3D11Device_CreateDepthStencilState(dev, &less, &test)) ||
        FAILED(ID3D11Device_CreateDepthStencilState(dev, &off, &none)) ||
        FAILED(ID3D11Device_CreateRasterizerState(dev, &both, &raster)) ||
        !blend(&solid, 0, 15, D3D11_BLEND_ONE, D3D11_BLEND_ZERO) ||
        !blend(&apart, 1, 15, D3D11_BLEND_ONE, D3D11_BLEND_ZERO) ||
        !blend(&nothing, 0, 0, D3D11_BLEND_ONE, D3D11_BLEND_ZERO) ||
        !blend(&over, 1, 15, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA))
        return 5;
    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const Vertex quad[] = {{-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {-1, -1, 0, 1, 0, 1},
                                  {-1, -1, 0, 1, 0, 1}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1}};
    ID3D11InputLayout *layout;
    ID3D11VertexShader *vertex;
    ID3D11Buffer *vertices;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, prime_vs, sizeof(prime_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, prime_vs, sizeof(prime_vs), &layout)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, prime_long_ps, sizeof(prime_long_ps), NULL, &shade)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, prime_flat_ps, sizeof(prime_flat_ps), NULL, &flat)) ||
        !buffer(&vertices, sizeof(quad), D3D11_BIND_VERTEX_BUFFER, quad) ||
        !buffer(&place, sizeof(Place), D3D11_BIND_CONSTANT_BUFFER, NULL) ||
        !buffer(&look, sizeof(Look), D3D11_BIND_CONSTANT_BUFFER, NULL))
        return 6;
    const UINT stride = sizeof(Vertex), zero = 0;
    const FLOAT blue[] = {0, 0, 1, 1};
    const D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices, &stride, &zero);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &place);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &look);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, test, 0);
    ID3D11DeviceContext_RSSetState(ctx, raster);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);

    for (uint32_t i = 3; i < 5; ++i) {
        if (!frame(i, 1))
            return 7;
        ID3D11DeviceContext_CopyResource(ctx, RES(stage[0]), RES(color));
        if (compare(stage[0], i, 1))
            return 8;
    }
    // A frame is looked at when the GPU is done with it, some frames later.
    for (uint32_t i = 0; i < FRAMES + LATE; ++i) {
        const uint64_t error = i < LATE ? 0 : compare(stage[i % LATE], i - LATE, 0);
        if (error)
            return error;
        if (i >= FRAMES)
            continue;
        if (!frame(i, 0))
            return 9;
        ID3D11DeviceContext_CopyResource(ctx, RES(stage[i % LATE]), RES(color));
        ID3D11Texture2D *back;
        ID3D11RenderTargetView *shown;
        if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &shown)))
            return 10;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, shown, blue);
        ID3D11RenderTargetView_Release(shown);
        ID3D11Texture2D_Release(back);
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 11;
    }
    return 0x50415353;
}
