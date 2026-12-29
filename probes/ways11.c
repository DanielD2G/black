// Draws random scenes for many frames each, and every frame must look like the
// first one. They mix what decides how Black may draw a pass: two targets, stencil,
// discards, a clear or a timestamp in the middle, a depth drawn first in another
// buffer and one that is read later. Other passes come and go between them and
// change nothing. Every few scenes the targets are new and have another size. The
// reference blends every draw in a way that changes nothing, so that they all go in
// order.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
#define COUNT(a) (sizeof(a) / sizeof(*(a)))
#ifndef SCENES
#define SCENES 24
#endif
#ifndef FRAMES
#define FRAMES 60
#endif
enum { MOST = 160, ITEMS = 150, LATE = 3, SEEN = 4, KEEP = 3 };

typedef struct { float x, y, z, w, u, v; } Vertex;
typedef struct { float scale[4], offset[4]; } Place;
typedef struct { float color[4], params[4], tint[4]; } Look;
typedef struct { Place place; Look look; unsigned shader, blend, test, raster; } Item;

enum { PLAIN, CUT, DEEP, FLAT, PAIR, CUT_PAIR, SHADERS };
enum { SOLID, OVER, NOTHING, APART, BLENDS };
enum { NEARER, NEAREST, SEEN_ONLY, MARK, MARKED_ONLY, TESTS };

static uint32_t state;
static uint32_t next(uint32_t n) {
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return (state >> 8) % n;
}

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static IDXGISwapChain *chain;
static ID3D11PixelShader *pixel[SHADERS];
static ID3D11VertexShader *vertex;
static ID3D11BlendState *blends[BLENDS];
static ID3D11DepthStencilState *tests[TESTS], *none;
static ID3D11RasterizerState *rasters[2];
static ID3D11Buffer *place, *look;
static ID3D11InputLayout *layout;
static ID3D11ShaderResourceView *texture;
static ID3D11Query *stamps[LATE];

static struct {
    unsigned side;
    ID3D11Texture2D *color[2], *depth, *first, *seen[SEEN], *stage[LATE][SEEN];
    ID3D11RenderTargetView *views[2], *shown[SEEN];
    ID3D11DepthStencilView *dsv, *first_dsv;
    ID3D11ShaderResourceView *read;
} images;
static struct { unsigned items, pair, early, again, clear, reads, stamp, back; } scene;
static Item items[ITEMS];
static uint32_t reference[SEEN][MOST * MOST];

void *memset(void *to, int value, size_t size) {
    for (volatile uint8_t *p = to; size--;)
        *p++ = value;
    return to;
}

void *memcpy(void *to, const void *from, size_t size) {
    for (size_t i = 0; i < size; ++i)
        ((volatile uint8_t *)to)[i] = ((const uint8_t *)from)[i];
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

static void size_port(unsigned side) {
    const D3D11_VIEWPORT port = {0, 0, (float)side, (float)side, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
}

static int drop(void *thing) {
    if (thing)
        IUnknown_Release((IUnknown *)thing);
    return 0;
}

static void drop_images(void) {
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    for (unsigned i = 0; i < 2; ++i)
        drop(images.views[i]), drop(images.color[i]);
    for (unsigned i = 0; i < SEEN; ++i) {
        drop(images.shown[i]), drop(images.seen[i]);
        for (unsigned j = 0; j < LATE; ++j)
            drop(images.stage[j][i]);
    }
    drop(images.dsv), drop(images.first_dsv), drop(images.read), drop(images.depth), drop(images.first);
    memset(&images, 0, sizeof(images));
}

static int make_images(unsigned side, int small) {
    drop_images();
    images.side = side;
    D3D11_TEXTURE2D_DESC desc = {.Width = side, .Height = side, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    for (unsigned i = 0; i < 2; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &images.color[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(images.color[i]), NULL, &images.views[i])))
            return 0;
    for (unsigned i = 0; i < SEEN; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &images.seen[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(images.seen[i]), NULL, &images.shown[i])))
            return 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    for (unsigned i = 0; i < LATE * SEEN; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &images.stage[i / SEEN][i % SEEN])))
            return 0;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.Format = small ? DXGI_FORMAT_R24G8_TYPELESS : DXGI_FORMAT_R32G8X24_TYPELESS;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE;
    const D3D11_DEPTH_STENCIL_VIEW_DESC view = {
        .Format = small ? DXGI_FORMAT_D24_UNORM_S8_UINT : DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    const D3D11_SHADER_RESOURCE_VIEW_DESC read = {
        .Format = small ? DXGI_FORMAT_R24_UNORM_X8_TYPELESS : DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
    return SUCCEEDED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &images.depth)) &&
           SUCCEEDED(ID3D11Device_CreateDepthStencilView(dev, RES(images.depth), &view, &images.dsv)) &&
           SUCCEEDED(ID3D11Device_CreateShaderResourceView(dev, RES(images.depth), &read, &images.read)) &&
           SUCCEEDED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &images.first)) &&
           SUCCEEDED(ID3D11Device_CreateDepthStencilView(dev, RES(images.first), &view, &images.first_dsv));
}

static void make_scene(uint32_t seed) {
    state = seed * 2654435761u + 1;
    memset(&scene, 0, sizeof(scene));
    scene.items = next(3) ? 80 + next(ITEMS - 80) : 2 + next(40);
    scene.pair = next(3) == 0;
    scene.early = next(2);
    scene.again = next(2) ? 1 + next(12) : 0;
    scene.clear = next(4) == 0 ? 1 + next(scene.items) : 0;
    scene.reads = next(3) != 0;
    scene.stamp = next(3) == 0 ? 1 + next(scene.items) : 0;
    scene.back = next(3) != 0;
    const unsigned plain = next(3) == 0;
    for (unsigned i = 0; i < scene.items; ++i) {
        // Mostly from the back to the front, so that many pixels are drawn in vain.
        const float far_away = scene.back ? 1 - (float)i / ITEMS : (float)next(64) / 64;
        Item *t = &items[i];
        *t = (Item){.place = {{.25f + .25f * next(4), .25f + .25f * next(4), 1, 1},
                              {.125f * next(9) - .5f, .125f * next(9) - .5f, .05f + .9f * far_away, 0}},
                    .look = {{.125f * next(8), .125f * next(8), .125f * next(8), .125f * next(8)},
                             {1, .5f, .25f + .0625f * next(9), .125f * next(8)},
                             {.0625f * next(8), .0625f * next(8), .0625f * next(8), .0625f}}};
        const unsigned kind = plain ? 9 : next(12);
        t->shader = scene.pair ? kind < 4 ? CUT_PAIR : PAIR : kind < 4 ? CUT : PLAIN;
        t->blend = kind == 6 ? OVER : kind == 7 ? NOTHING : SOLID;
        t->test = kind == 6 ? SEEN_ONLY : kind == 8 ? MARK : kind == 10 ? MARKED_ONLY : kind == 11 ? NEAREST : NEARER;
        t->raster = next(8) == 0;
        if (!scene.pair && kind == 11 && next(2))
            t->shader = DEEP;
    }
}

static int draw_item(const Item *t, int early, int apart) {
    unsigned blend = early ? NOTHING : t->blend;
    if (apart && blend == SOLID)
        blend = APART;
    if (!update(place, &t->place, sizeof(t->place)) || !update(look, &t->look, sizeof(t->look)))
        return 0;
    const FLOAT factors[4] = {1, 1, 1, 1};
    ID3D11DeviceContext_PSSetShader(ctx, pixel[t->shader], NULL, 0);
    ID3D11DeviceContext_OMSetBlendState(ctx, blends[blend], factors, ~0u);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, tests[early ? NEARER : t->test], 1 + t->raster);
    ID3D11DeviceContext_RSSetState(ctx, rasters[t->raster]);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    return 1;
}

// Draws that leave no mark. How many there are changes in each frame.
static int idle(uint32_t count) {
    static const Item quiet = {.place = {{1, 1, 1, 1}, {0, 0, .5f, 0}}, .look = {{1, 1, 1, 1}}, .shader = FLAT,
                               .blend = NOTHING, .test = SEEN_ONLY};
    while (count--)
        if (!draw_item(&quiet, 0, 0))
            return 0;
    return 1;
}

static void targets(int early) {
    ID3D11DeviceContext_OMSetRenderTargets(ctx, early ? 0 : 1 + scene.pair, images.views, early ? images.first_dsv : images.dsv);
}

static int frame(uint32_t noise, int apart, ID3D11Query *stamp) {
    const FLOAT back[] = {.125f, .25f, .5f, .75f}, black[4] = {0};
    const uint32_t kept = state;
    state = noise * 2654435761u + 77;
    size_port(images.side);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &texture);
    if (scene.early) {
        ID3D11DeviceContext_ClearDepthStencilView(ctx, images.first_dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 0);
        targets(1);
        for (unsigned i = 0; i < scene.items; ++i) {
            const Item *t = &items[i];
            if ((t->test == NEARER || t->test == MARK) && t->shader != DEEP && !draw_item(t, 1, apart))
                return 0;
        }
    }
    // Something else comes first on the same images. What it leaves is cleared.
    if (!apart && next(5) == 0) {
        targets(0);
        if (!idle(1 + next(4)))
            return 0;
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    }
    for (unsigned i = 0; i <= scene.pair; ++i)
        ID3D11DeviceContext_ClearRenderTargetView(ctx, images.views[i], back);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, images.dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 1);
    targets(0);
    for (unsigned i = 0; i < scene.items; ++i) {
        if (scene.stamp && i == scene.stamp)
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)stamp);
        if (scene.clear && i == scene.clear)
            ID3D11DeviceContext_ClearDepthStencilView(ctx, images.dsv, D3D11_CLEAR_DEPTH, .75f, 0);
        if (!draw_item(&items[i], 0, apart))
            return 0;
    }
    if (!apart && next(3) == 0 && !idle(next(20)))
        return 0;
    if (scene.again) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &images.shown[KEEP], NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, images.shown[KEEP], black);
        targets(0);
        for (unsigned i = 0; i < scene.again && i < scene.items; ++i)
            if (!draw_item(&items[scene.items - 1 - i], 0, apart))
                return 0;
    }
    if (!apart && next(4) == 0) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
        targets(0);
        if (!idle(1 + next(9)))
            return 0;
    }
    for (unsigned i = 0; i < 2; ++i) {
        if (i > scene.pair)
            ID3D11DeviceContext_ClearRenderTargetView(ctx, images.shown[i], black);
        else
            ID3D11DeviceContext_CopyResource(ctx, RES(images.seen[i]), RES(images.color[i]));
    }
    ID3D11DeviceContext_ClearRenderTargetView(ctx, images.shown[2], black);
    if (scene.reads) {
        ID3D11ShaderResourceView *nothing = NULL;
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &images.shown[2], NULL);
        ID3D11DeviceContext_OMSetBlendState(ctx, blends[SOLID], black, ~0u);
        ID3D11DeviceContext_OMSetDepthStencilState(ctx, none, 0);
        ID3D11DeviceContext_RSSetState(ctx, rasters[0]);
        static const Place all = {{1, 1, 1, 1}, {0, 0, .5f, 0}};
        static const Look bare = {{1, 1, 1, 1}, {1, .5f, .5f, .5f}, {.25f, .25f, .25f, .25f}};
        if (!update(place, &all, sizeof(all)) || !update(look, &bare, sizeof(bare)))
            return 0;
        ID3D11DeviceContext_PSSetShader(ctx, pixel[PLAIN], NULL, 0);
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &images.read);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &nothing);
    }
    state = kept;
    return 1;
}

static void keep(unsigned slot) {
    for (unsigned i = 0; i < KEEP; ++i)
        ID3D11DeviceContext_CopyResource(ctx, RES(images.stage[slot][i]), RES(images.seen[i]));
}

static uint64_t compare(unsigned slot, uint32_t which, uint32_t round, int fill) {
    for (unsigned t = 0; t < KEEP; ++t) {
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(images.stage[slot][t]), 0, D3D11_MAP_READ, 0, &map)))
            return 20;
        uint64_t error = 0;
        for (uint32_t y = 0; y < images.side && !error; ++y)
            for (uint32_t x = 0; x < images.side && !error; ++x) {
                const uint32_t value = ((uint32_t *)((uint8_t *)map.pData + y * map.RowPitch))[x];
                uint32_t *known = &reference[t][y * images.side + x];
                if (fill)
                    *known = value;
                else if (*known != value)
                    error = 0xeull << 60 | (uint64_t)t << 56 | (uint64_t)which << 40 | (uint64_t)round << 24 | y << 12 | x;
            }
        ID3D11DeviceContext_Unmap(ctx, RES(images.stage[slot][t]), 0);
        if (error)
            return error;
    }
    return 0;
}

static int show(void) {
    ID3D11Texture2D *back;
    ID3D11RenderTargetView *shown;
    const FLOAT blue[] = {0, 0, 1, 1};
    if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &shown)))
        return 0;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, shown, blue);
    ID3D11RenderTargetView_Release(shown);
    ID3D11Texture2D_Release(back);
    return SUCCEEDED(IDXGISwapChain_Present(chain, 0, 0));
}

static int make_states(void) {
    for (unsigned i = 0; i < BLENDS; ++i) {
        const int over = i == OVER, apart = i == APART;
        const D3D11_BLEND_DESC desc = {.RenderTarget = {{.BlendEnable = over || apart, .SrcBlend = over ? D3D11_BLEND_SRC_ALPHA : D3D11_BLEND_ONE,
                .DestBlend = over ? D3D11_BLEND_INV_SRC_ALPHA : D3D11_BLEND_ZERO, .BlendOp = D3D11_BLEND_OP_ADD,
                .SrcBlendAlpha = D3D11_BLEND_ONE, .DestBlendAlpha = D3D11_BLEND_ZERO, .BlendOpAlpha = D3D11_BLEND_OP_ADD,
                .RenderTargetWriteMask = i == NOTHING ? 0 : 15}}};
        if (FAILED(ID3D11Device_CreateBlendState(dev, &desc, &blends[i])))
            return 0;
    }
    for (unsigned i = 0; i <= TESTS; ++i) {
        const D3D11_DEPTH_STENCILOP_DESC face = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
            i == MARK ? D3D11_STENCIL_OP_REPLACE : D3D11_STENCIL_OP_KEEP,
            i == MARKED_ONLY ? D3D11_COMPARISON_LESS_EQUAL : D3D11_COMPARISON_ALWAYS};
        const D3D11_DEPTH_STENCIL_DESC desc = {.DepthEnable = i != TESTS,
            .DepthWriteMask = i == SEEN_ONLY ? D3D11_DEPTH_WRITE_MASK_ZERO : D3D11_DEPTH_WRITE_MASK_ALL,
            .DepthFunc = i == NEAREST ? D3D11_COMPARISON_LESS : D3D11_COMPARISON_LESS_EQUAL,
            .StencilEnable = i == MARK || i == MARKED_ONLY, .StencilReadMask = 255, .StencilWriteMask = 255,
            .FrontFace = face, .BackFace = face};
        if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &desc, i == TESTS ? &none : &tests[i])))
            return 0;
    }
    for (unsigned i = 0; i < 2; ++i) {
        const D3D11_RASTERIZER_DESC desc = {.FillMode = D3D11_FILL_SOLID, .CullMode = i ? D3D11_CULL_BACK : D3D11_CULL_NONE,
                                            .DepthClipEnable = TRUE};
        if (FAILED(ID3D11Device_CreateRasterizerState(dev, &desc, &rasters[i])))
            return 0;
    }
    return 1;
}

static int make_shaders(void) {
    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    const struct { const void *code; SIZE_T size; } codes[SHADERS] = {
        [PLAIN] = {prime_long_ps, sizeof(prime_long_ps)}, [CUT] = {prime_cut_ps, sizeof(prime_cut_ps)},
        [DEEP] = {prime_depth_ps, sizeof(prime_depth_ps)}, [FLAT] = {prime_flat_ps, sizeof(prime_flat_ps)},
        [PAIR] = {prime_pair_ps, sizeof(prime_pair_ps)}, [CUT_PAIR] = {prime_cut_pair_ps, sizeof(prime_cut_pair_ps)}};
    for (unsigned i = 0; i < SHADERS; ++i)
        if (FAILED(ID3D11Device_CreatePixelShader(dev, codes[i].code, codes[i].size, NULL, &pixel[i])))
            return 0;
    return SUCCEEDED(ID3D11Device_CreateVertexShader(dev, prime_vs, sizeof(prime_vs), NULL, &vertex)) &&
           SUCCEEDED(ID3D11Device_CreateInputLayout(dev, elements, 2, prime_vs, sizeof(prime_vs), &layout));
}

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind, .Usage = data ? D3D11_USAGE_DEFAULT : D3D11_USAGE_DYNAMIC,
        .CPUAccessFlags = data ? 0 : D3D11_CPU_ACCESS_WRITE};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, data ? &init : NULL, out));
}

uint64_t entry(void) {
    IDXGIFactory1 *factory;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)))
        return 1;
    static uint32_t texels[32 * 32];
    state = 77;
    for (uint32_t i = 0; i < COUNT(texels); ++i)
        texels[i] = next(1 << 24) | next(256) << 24;
    const D3D11_TEXTURE2D_DESC desc = {.Width = 32, .Height = 32, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    const D3D11_SUBRESOURCE_DATA data = {.pSysMem = texels, .SysMemPitch = 32 * 4};
    const D3D11_SAMPLER_DESC sharp = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT, .AddressU = D3D11_TEXTURE_ADDRESS_WRAP,
        .AddressV = D3D11_TEXTURE_ADDRESS_WRAP, .AddressW = D3D11_TEXTURE_ADDRESS_WRAP,
        .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    const D3D11_QUERY_DESC query = {D3D11_QUERY_TIMESTAMP, 0};
    static const Vertex quad[] = {{-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {-1, -1, 0, 1, 0, 1},
                                  {-1, -1, 0, 1, 0, 1}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1}};
    ID3D11Texture2D *pattern;
    ID3D11SamplerState *sampler;
    ID3D11Buffer *vertices;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &data, &pattern)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(pattern), NULL, &texture)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &sharp, &sampler)))
        return 2;
    for (unsigned i = 0; i < LATE; ++i)
        if (FAILED(ID3D11Device_CreateQuery(dev, &query, &stamps[i])))
            return 3;
    if (!make_states() || !make_shaders() || !buffer(&vertices, sizeof(quad), D3D11_BIND_VERTEX_BUFFER, quad) ||
        !buffer(&place, sizeof(Place), D3D11_BIND_CONSTANT_BUFFER, NULL) ||
        !buffer(&look, sizeof(Look), D3D11_BIND_CONSTANT_BUFFER, NULL))
        return 4;
    const UINT stride = sizeof(Vertex), zero = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices, &stride, &zero);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &place);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &look);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
#ifdef HASH
    uint64_t hash = 14695981039346656037u;
#endif
    for (uint32_t which = 0; which < SCENES; ++which) {
        // The images of the last frames go away while the GPU still uses them.
        if (which % 3 == 0 && !make_images(MOST - 16 * (which / 3 % 4), which / 6 % 2))
            return 5;
        make_scene(which + 1);
        if (!frame(0, 1, stamps[0]))
            return 6;
        keep(0);
        uint64_t error = compare(0, which, 0xffff, 1);
        if (error)
            return error;
        for (uint32_t i = 0; i < FRAMES; ++i) {
            if (i >= LATE && (error = compare(i % LATE, which, i - LATE, 0)))
                return error;
            if (!frame(which << 16 | i, 0, stamps[i % LATE]))
                return 7;
            keep(i % LATE);
            // Some frames are never shown.
            if (next(7) == 0)
                ID3D11DeviceContext_Flush(ctx);
            else if (!show())
                return 8;
        }
        for (uint32_t i = FRAMES; i < FRAMES + LATE; ++i)
            if ((error = compare(i % LATE, which, i - LATE, 0)))
                return error;
#ifdef HASH
        for (uint32_t t = 0; t < KEEP; ++t)
            for (uint32_t i = 0; i < images.side * images.side; ++i)
                hash = (hash ^ reference[t][i]) * 1099511628211u;
#endif
    }
#ifdef HASH
    return hash >> 1;
#endif
    return 0x57415953;
}
