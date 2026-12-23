// Three passes of many draws, the shape of a frame that a busy scene records.
// Returns how long the draw thread took for a frame, in tenths of a
// microsecond, under a checksum of every pixel. The first half of the frames
// only warms up. BLACK_IMAGE keeps a few frames and returns only the checksum.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#ifndef BLACK_IMAGE
#define BLACK_IMAGE 0
#endif
#ifndef BLACK_FRAMES
#define BLACK_FRAMES (BLACK_IMAGE ? 6 : 60)
#endif
#define RES(t) ((ID3D11Resource *)(t))
#define COUNT(a) (sizeof(a) / sizeof(*(a)))
enum { SIDE = 512, PASSES = 3, DRAWS = 880, MESHES = 512, QUADS = 16, FRAMES = BLACK_FRAMES, LOOKS = 24,
       IMAGES = 7 };

typedef struct { float x, y, z, w, u, v; } Vertex;
// Of four rows, like every constant buffer of the shaders.
typedef struct { float scale[4], offset[4], rest[8]; } Place;
typedef struct { float color[4], params[4], tint[4], rest[4]; } Look;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;

static int64_t now(void) {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, int moving, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind,
        .Usage = moving ? D3D11_USAGE_DYNAMIC : D3D11_USAGE_DEFAULT,
        .CPUAccessFlags = moving ? D3D11_CPU_ACCESS_WRITE : 0};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, data ? &init : NULL, out));
}

static Vertex vertices[MESHES * QUADS * 4];
static uint16_t order[MESHES * QUADS * 6];

uint64_t entry(void) {
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)))
        return 1;
    ID3D11Texture2D *colors[PASSES], *stage, *depth;
    ID3D11RenderTargetView *views[PASSES];
    ID3D11DepthStencilView *dsv;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    for (uint32_t i = 0; i < PASSES; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &colors[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(colors[i]), NULL, &views[i])))
            return 2;
    D3D11_TEXTURE2D_DESC other = desc;
    other.Usage = D3D11_USAGE_STAGING;
    other.BindFlags = 0;
    other.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &other, NULL, &stage)))
        return 3;
    other = desc;
    other.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    other.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    D3D11_DEPTH_STENCIL_VIEW_DESC view = {
        .Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT, .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &other, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &dsv)))
        return 4;
    ID3D11ShaderResourceView *textures[LOOKS];
    static uint32_t texels[32 * 32];
    for (uint32_t t = 0; t < LOOKS; ++t) {
        for (uint32_t i = 0; i < COUNT(texels); ++i)
            texels[i] = (i + 1) * (2 * t + 1) * 2654435761u;
        D3D11_SUBRESOURCE_DATA data = {.pSysMem = texels, .SysMemPitch = 32 * 4};
        ID3D11Texture2D *texture;
        desc.Width = desc.Height = 32;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &data, &texture)) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(texture), NULL, &textures[t])))
            return 5;
    }
    D3D11_SAMPLER_DESC smooth = {.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        .AddressU = D3D11_TEXTURE_ADDRESS_WRAP, .AddressV = D3D11_TEXTURE_ADDRESS_WRAP,
        .AddressW = D3D11_TEXTURE_ADDRESS_WRAP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    ID3D11SamplerState *samplers[IMAGES];
    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    ID3D11VertexShader *vertex;
    ID3D11InputLayout *layout;
    ID3D11PixelShader *pixel[2];
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &smooth, &samplers[0])) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, crowd_vs, sizeof(crowd_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, crowd_vs, sizeof(crowd_vs), &layout)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, crowd_ps, sizeof(crowd_ps), NULL, &pixel[0])) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, crowd_cut_ps, sizeof(crowd_cut_ps), NULL, &pixel[1])))
        return 6;
    for (uint32_t i = 1; i < IMAGES; ++i)
        samplers[i] = samplers[0];
    D3D11_DEPTH_STENCIL_DESC test = {.DepthEnable = TRUE, .DepthFunc = D3D11_COMPARISON_LESS_EQUAL,
                                     .DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ALL};
    D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE,
                                    .DepthClipEnable = TRUE};
    ID3D11DepthStencilState *tested;
    ID3D11RasterizerState *solid;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &test, &tested)) ||
        FAILED(ID3D11Device_CreateRasterizerState(dev, &raster, &solid)))
        return 7;
    for (uint32_t i = 0; i < MESHES * QUADS; ++i) {
        float x = (float)(i * 37 % 64) / 32 - 1, y = (float)(i * 11 % 61) / 32 - 1;
        for (uint32_t j = 0; j < 4; ++j)
            vertices[4 * i + j] = (Vertex){x + (j & 1) * .125f, y + (j >> 1) * .125f, 0, 1, j & 1, j >> 1};
        for (uint32_t j = 0; j < 6; ++j)
            order[6 * i + j] = 4 * (i % QUADS) + (uint8_t[]){0, 1, 2, 2, 1, 3}[j];
    }
    static const float zeros[16];
    ID3D11Buffer *vb, *ib, *place, *shared, *looks[LOOKS];
    if (!buffer(&vb, sizeof(vertices), D3D11_BIND_VERTEX_BUFFER, 0, vertices) ||
        !buffer(&ib, sizeof(order), D3D11_BIND_INDEX_BUFFER, 0, order) ||
        !buffer(&place, sizeof(Place), D3D11_BIND_CONSTANT_BUFFER, 1, NULL) ||
        !buffer(&shared, sizeof(zeros), D3D11_BIND_CONSTANT_BUFFER, 0, zeros))
        return 8;
    for (uint32_t i = 0; i < LOOKS; ++i) {
        Look look = {{(i & 7) / 8.f, (i & 3) / 4.f, .5f, 1}, {0}, {.4f, .4f, .4f, .4f}, {0}};
        if (!buffer(&looks[i], sizeof(look), D3D11_BIND_CONSTANT_BUFFER, 0, &look))
            return 9;
    }

    const UINT stride = sizeof(Vertex), zero = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11Buffer *const vertex_constants[] = {shared, place, shared, shared};
    ID3D11Buffer *const pixel_constants[] = {shared, looks[0], shared, shared};
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 0, 4, vertex_constants);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 0, 4, pixel_constants);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, IMAGES, samplers);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, tested, 0);
    ID3D11DeviceContext_RSSetState(ctx, solid);
    D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
    const FLOAT gray[] = {.25f, .25f, .25f, 1};
    LARGE_INTEGER hz;
    QueryPerformanceFrequency(&hz);
    int64_t spent = 0;
    for (uint32_t f = 0; f < FRAMES; ++f) {
        int64_t start = now();
        for (uint32_t p = 0; p < PASSES; ++p) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &views[p], dsv);
            ID3D11DeviceContext_ClearRenderTargetView(ctx, views[p], gray);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
            for (uint32_t i = 0; i < DRAWS; ++i) {
                uint32_t mesh = (i * 7 + p) % MESHES, look = i / 4 % LOOKS;
                D3D11_MAPPED_SUBRESOURCE map;
                if (FAILED(ID3D11DeviceContext_Map(ctx, RES(place), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
                    return 10;
                *(volatile Place *)map.pData = (Place){{1, 1, 1, 1},
                    {(i % 9) / 64.f, (i % 5) / 64.f, (float)(i * 31 % DRAWS) / DRAWS, 0}, {0}};
                ID3D11DeviceContext_Unmap(ctx, RES(place), 0);
                if (i % 4 == 0) {
                    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[look]);
                    ID3D11ShaderResourceView *images[IMAGES];
                    for (uint32_t t = 0; t < IMAGES; ++t)
                        images[t] = textures[(look + t * 5) % LOOKS];
                    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, IMAGES, images);
                    ID3D11DeviceContext_PSSetShader(ctx, pixel[look & 1], NULL, 0);
                }
                UINT at = mesh * QUADS * 4 * sizeof(Vertex);
                ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, i & 1 ? &at : &zero);
                ID3D11DeviceContext_DrawIndexed(ctx, QUADS * 6, mesh * QUADS * 6, 0);
            }
        }
        ID3D11Texture2D *back;
        if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)))
            return 11;
        ID3D11DeviceContext_CopyResource(ctx, RES(back), RES(colors[f % PASSES]));
        ID3D11Texture2D_Release(back);
        // Submits, which waits for whatever is still being recorded.
        ID3D11DeviceContext_Flush(ctx);
        if (f >= FRAMES / 2)
            spent += now() - start;
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 12;
    }
    uint32_t hash = 2166136261u;
    for (uint32_t t = 0; t < PASSES; ++t) {
        D3D11_MAPPED_SUBRESOURCE map;
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(colors[t]));
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 13;
        for (uint32_t y = 0; y < SIDE; ++y)
            for (uint32_t x = 0; x < SIDE; ++x)
                hash = (hash ^ ((uint32_t *)((uint8_t *)map.pData + y * map.RowPitch))[x]) * 16777619u;
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    }
    if (BLACK_IMAGE)
        return hash;
    return (uint64_t)hash << 32 | (uint32_t)(spent * 10000000 / hz.QuadPart / (FRAMES - FRAMES / 2));
}
