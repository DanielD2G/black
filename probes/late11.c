#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Random clears, passes, copies and reads over a few images. A model in memory
// says what every image must hold, so a clear that is done late, twice or never,
// or a depth that a pass did not load or store, shows up in the colors.

#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define TRY(call) do { if (FAILED(call)) return __LINE__; } while (0)
enum { SIDE = 16, COLORS = 11, DEPTHS = 10, SCREEN = COLORS - 1, NONE = -1, LONG_RUN = 140 };
// Each round has its own seed, so -DBASE=1000 -DROUNDS=500 checks other ones.
#ifndef BASE
#define BASE 0
#endif
#ifndef ROUNDS
#define ROUNDS 100
#endif
enum { STEPS = 600 };

typedef struct {
    ID3D11Texture2D *texture;
    ID3D11RenderTargetView *rtv[2]; // Linear and sRGB.
    ID3D11ShaderResourceView *srv[2];
    BYTE half[2][4];
} Color;

typedef struct {
    ID3D11Texture2D *texture;
    ID3D11DepthStencilView *dsv, *fixed;
    ID3D11ShaderResourceView *srv;
    int stencil;
    struct { BYTE z, s; } half[2];
} Depth;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *stage;
static Color colors[COLORS];
static Depth depths[DEPTHS];
static ID3D11VertexShader *blit, *triangle;
static ID3D11PixelShader *sample, *many;
static ID3D11BlendState *add;
static ID3D11DepthStencilState *states[5][3];
static ID3D11RasterizerState *cut;
static uint32_t seed;

// What is bound now. `source` is a color, or a depth after them.
static int target, second, srgb, depth, fixed, source;

static uint32_t roll(uint32_t n) {
    seed = seed * 1664525 + 1013904223;
    return (seed >> 16) % n;
}

// Mostly the first ones, so that they meet again.
static int pick(uint32_t n) { return (int)(roll(4) ? roll(3) : roll(n)); }

// The byte of a channel, and the linear value that an sRGB view turns into it.
static const struct { BYTE byte; float linear; } levels[] = {
    {0, 0}, {64, 0.0512695f}, {128, 0.2158605f}, {188, 0.5028865f}, {255, 1}};

static void clear_color(void) {
    Color *c = &colors[roll(5) ? pick(COLORS) : SCREEN];
    int view = c->rtv[1] && !roll(3);
    FLOAT value[4];
    BYTE bytes[4];
    for (UINT i = 0; i < 4; ++i) {
        UINT at = roll(5);
        bytes[i] = levels[at].byte;
        value[i] = view && i < 3 ? levels[at].linear : levels[at].byte / 255.0f;
        c->half[0][i] = c->half[1][i] = bytes[i];
    }
    ID3D11DeviceContext_ClearRenderTargetView(ctx, c->rtv[view], value);
}

static void clear_depth(void) {
    Depth *d = &depths[depth != NONE && roll(2) ? depth : pick(DEPTHS)];
    UINT flags = roll(3) + 1;
    BYTE z = (BYTE)(roll(6) * 51), s = (BYTE)roll(3);
    for (UINT h = 0; h < 2; ++h) {
        if (flags & D3D11_CLEAR_DEPTH)
            d->half[h].z = z;
        if (flags & D3D11_CLEAR_STENCIL && d->stencil)
            d->half[h].s = s;
    }
    ID3D11DeviceContext_ClearDepthStencilView(ctx, d->dsv, flags, z / 255.0f, s);
}

static void unbind(void) {
    ID3D11ShaderResourceView *none = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
    source = NONE;
}

static void turn(void) {
    unbind();
    target = roll(6) ? pick(COLORS) : SCREEN;
    srgb = colors[target].rtv[1] && !roll(4);
    second = roll(5) || target == SCREEN ? NONE : (target + 1) % SCREEN;
    depth = roll(4) ? pick(DEPTHS) : NONE;
    fixed = depth != NONE && !roll(5);
    ID3D11RenderTargetView *views[] = {colors[target].rtv[srgb], second == NONE ? NULL : colors[second].rtv[0]};
    ID3D11DepthStencilView *dsv = depth == NONE ? NULL : fixed ? depths[depth].fixed : depths[depth].dsv;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1 + (second != NONE), views, dsv);
}

static int choose_source(void) {
    if (source != NONE && roll(2))
        return 1;
    int id = roll(4) ? pick(SCREEN) : COLORS + pick(DEPTHS);
    // What goes through an sRGB target has to come from an sRGB view.
    if (srgb && (id >= COLORS || !colors[id].srv[1]))
        return 0;
    if (id == target || id == second || (id == COLORS + depth && depth != NONE && !fixed))
        return 0;
    source = id;
    return 1;
}

static int close_to(BYTE a, BYTE b) { return a < b + 2 && b < a + 2; }

// 0: no test, 1: always, 2: less or equal, 3: the same and writes, 4: always and writes.
static void draw(void) {
    if (second == NONE && !choose_source())
        return;
    UINT test = roll(2) ? 0 : roll(5), stencil = roll(3) ? 0 : 1 + roll(2);
    if (depth == NONE || (fixed && test > 2))
        test = 0;
    if (depth == NONE || !depths[depth].stencil || (fixed && stencil == 2))
        stencil = 0;
    const int blend = !srgb && roll(2);
    const UINT ref = roll(3), side = roll(3), times = roll(48) ? 1 + roll(3) : LONG_RUN;
    // Rasterizing may change the last bit of a depth, so it is never equal to the old one.
    BYTE z;
    do
        z = (BYTE)roll(256);
    while (depth != NONE && (close_to(z, depths[depth].half[0].z) || close_to(z, depths[depth].half[1].z)));
    const D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, z / 255.0f, z / 255.0f};
    const D3D11_RECT rect = {side == 2 ? SIDE / 2 : 0, 0, side == 1 ? SIDE / 2 : SIDE, SIDE};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &rect);
    ID3D11DeviceContext_OMSetBlendState(ctx, blend ? add : NULL, NULL, UINT32_MAX);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, states[test][stencil], ref);
    ID3D11DeviceContext_VSSetShader(ctx, second == NONE ? blit : triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, second == NONE ? sample : many, NULL, 0);
    if (second == NONE) {
        ID3D11ShaderResourceView *view = source < COLORS ? colors[source].srv[srgb]
                                                         : depths[source - COLORS].srv;
        ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &view);
    }
    for (UINT i = 0; i < times; ++i) {
        if (second == NONE)
            ID3D11DeviceContext_Draw(ctx, 6, 0);
        else
            ID3D11DeviceContext_Draw(ctx, 3, 1);
        for (UINT h = 0; h < 2; ++h) {
            if (side == 2 - h)
                continue;
            if (depth != NONE) {
                Depth *d = &depths[depth];
                if ((stencil == 1 && d->half[h].s != ref) || ((test == 2 || test == 3) && z > d->half[h].z))
                    continue;
                if (test > 2)
                    d->half[h].z = z;
                if (stencil == 2)
                    d->half[h].s = (BYTE)ref;
            }
            static const BYTE fill[2][4] = {{255, 0, 0, 255}, {0, 255, 0, 255}};
            for (UINT t = 0; t < 1 + (second != NONE); ++t) {
                BYTE from[4] = {0, 0, 0, 255}, *to = colors[t ? second : target].half[h];
                if (second != NONE)
                    for (UINT c = 0; c < 4; ++c)
                        from[c] = fill[t][c];
                else if (source < COLORS)
                    for (UINT c = 0; c < 4; ++c)
                        from[c] = colors[source].half[h][c];
                else
                    from[0] = depths[source - COLORS].half[h].z;
                for (UINT c = 0; c < 4; ++c) {
                    UINT sum = from[c] + (blend ? to[c] : 0);
                    to[c] = (BYTE)(sum > 255 ? 255 : sum);
                }
            }
        }
    }
}

static void copy(void) {
    int from = pick(COLORS), to = roll(4) ? pick(COLORS) : SCREEN;
    if (from == to)
        return;
    ID3D11DeviceContext_CopyResource(ctx, RES(colors[to].texture), RES(colors[from].texture));
    for (UINT i = 0; i < 8; ++i)
        colors[to].half[i / 4][i % 4] = colors[from].half[i / 4][i % 4];
}

// The place of the difference, and what it was and had to be.
static uint64_t verify(int id) {
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(colors[id].texture));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 1;
    uint64_t error = 0;
    for (UINT i = 0; i < SIDE * SIDE * 4 && !error; ++i) {
        UINT x = i / 4 % SIDE, y = i / 4 / SIDE;
        BYTE got = ((const BYTE *)map.pData)[y * map.RowPitch + x * 4 + i % 4];
        BYTE want = colors[id].half[x >= SIDE / 2][i % 4];
        if (got > want + 3 || want > got + 3)
            error = 0x80000000u | (UINT)id << 24 | (x >= SIDE / 2) << 20 | (i % 4) << 16 | (UINT)want << 8 | got;
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

static UINT create_color(UINT i) {
    // The first color texture without a shader view becomes the display target.
    const int typeless = i != SCREEN && i % 3 != 2;
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = typeless ? FMT(R8G8B8A8_TYPELESS) : FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | (i == SCREEN ? 0 : D3D11_BIND_SHADER_RESOURCE)};
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &colors[i].texture));
    for (UINT v = 0; v < 1u + typeless; ++v) {
        const DXGI_FORMAT format = v ? FMT(R8G8B8A8_UNORM_SRGB) : FMT(R8G8B8A8_UNORM);
        const D3D11_RENDER_TARGET_VIEW_DESC rt = {.Format = format,
            .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
        const D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = format,
            .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
        TRY(ID3D11Device_CreateRenderTargetView(dev, RES(colors[i].texture), &rt, &colors[i].rtv[v]));
        if (i != SCREEN)
            TRY(ID3D11Device_CreateShaderResourceView(dev, RES(colors[i].texture), &sr, &colors[i].srv[v]));
    }
    static const FLOAT zero[4];
    ID3D11DeviceContext_ClearRenderTargetView(ctx, colors[i].rtv[0], zero);
    for (UINT c = 0; c < 8; ++c)
        colors[i].half[c / 4][c % 4] = 0;
    return 0;
}

static UINT create_depth(UINT i) {
    Depth *d = &depths[i];
    d->stencil = i % 3 != 1;
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = d->stencil ? FMT(R32G8X24_TYPELESS) : FMT(R32_TYPELESS), .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE};
    D3D11_DEPTH_STENCIL_VIEW_DESC view = {
        .Format = d->stencil ? FMT(D32_FLOAT_S8X24_UINT) : FMT(D32_FLOAT),
        .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    const D3D11_SHADER_RESOURCE_VIEW_DESC sr = {
        .Format = d->stencil ? FMT(R32_FLOAT_X8X24_TYPELESS) : FMT(R32_FLOAT),
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &d->texture));
    TRY(ID3D11Device_CreateDepthStencilView(dev, RES(d->texture), &view, &d->dsv));
    view.Flags = D3D11_DSV_READ_ONLY_DEPTH | (d->stencil ? D3D11_DSV_READ_ONLY_STENCIL : 0);
    TRY(ID3D11Device_CreateDepthStencilView(dev, RES(d->texture), &view, &d->fixed));
    TRY(ID3D11Device_CreateShaderResourceView(dev, RES(d->texture), &sr, &d->srv));
    ID3D11DeviceContext_ClearDepthStencilView(ctx, d->dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 0, 0);
    for (UINT h = 0; h < 2; ++h)
        d->half[h].z = d->half[h].s = 0;
    return 0;
}

static UINT create(void) {
    UINT line = 0;
    for (UINT i = 0; i < COLORS && !line; ++i)
        line = create_color(i);
    for (UINT i = 0; i < DEPTHS && !line; ++i)
        line = create_depth(i);
    return line;
}

// Another image in the place of one that may have a clear to do.
static UINT replace_color(void) {
    const int id = pick(SCREEN);
    if (id == target || id == second || id == source)
        return 0;
    Color *c = &colors[id];
    for (UINT v = 0; v < 2 && c->rtv[v]; ++v) {
        ID3D11RenderTargetView_Release(c->rtv[v]);
        ID3D11ShaderResourceView_Release(c->srv[v]);
    }
    ID3D11Texture2D_Release(c->texture);
    return create_color((UINT)id);
}

static UINT replace_depth(void) {
    const int id = pick(DEPTHS);
    if (id == depth || id + COLORS == source)
        return 0;
    Depth *d = &depths[id];
    ID3D11DepthStencilView_Release(d->dsv);
    ID3D11DepthStencilView_Release(d->fixed);
    ID3D11ShaderResourceView_Release(d->srv);
    ID3D11Texture2D_Release(d->texture);
    return create_depth((UINT)id);
}

static void copy_depth(void) {
    const int from = pick(DEPTHS), to = pick(DEPTHS);
    if (from == to || depths[from].stencil != depths[to].stencil)
        return;
    ID3D11DeviceContext_CopyResource(ctx, RES(depths[to].texture), RES(depths[from].texture));
    for (UINT h = 0; h < 2; ++h)
        depths[to].half[h] = depths[from].half[h];
}

// Writes one half of an image. The other one keeps what a clear left.
static void write_half(void) {
    static BYTE pixels[SIDE * SIDE * 4];
    const int from = pick(SCREEN), to = pick(SCREEN);
    const UINT h = roll(2), upload = roll(2);
    D3D11_BOX box = {h * SIDE / 2, 0, 0, h * SIDE / 2 + SIDE / 2, SIDE, 1};
    if (!upload && from == to)
        return;
    BYTE *half = colors[to].half[h];
    for (UINT c = 0; c < 4; ++c)
        half[c] = upload ? levels[roll(5)].byte : colors[from].half[!h][c];
    if (upload) {
        for (UINT i = 0; i < sizeof(pixels); ++i)
            pixels[i] = half[i % 4];
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(colors[to].texture), 0, &box, pixels, SIDE * 4, 0);
        return;
    }
    const UINT left = box.left;
    box.left = SIDE / 2 - left;
    box.right = box.left + SIDE / 2;
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(colors[to].texture), 0, left, 0, 0,
                                              RES(colors[from].texture), 0, &box);
}

static UINT create_states(void) {
    static const D3D11_COMPARISON_FUNC functions[] = {D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_ALWAYS,
        D3D11_COMPARISON_LESS_EQUAL, D3D11_COMPARISON_LESS_EQUAL, D3D11_COMPARISON_ALWAYS};
    for (UINT i = 0; i < 15; ++i) {
        const UINT test = i / 3, stencil = i % 3;
        const D3D11_DEPTH_STENCILOP_DESC face = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
            stencil == 2 ? D3D11_STENCIL_OP_REPLACE : D3D11_STENCIL_OP_KEEP,
            stencil == 1 ? D3D11_COMPARISON_EQUAL : D3D11_COMPARISON_ALWAYS};
        const D3D11_DEPTH_STENCIL_DESC desc = {.DepthEnable = test != 0,
            .DepthWriteMask = test > 2 ? D3D11_DEPTH_WRITE_MASK_ALL : D3D11_DEPTH_WRITE_MASK_ZERO,
            .DepthFunc = functions[test], .StencilEnable = stencil != 0, .StencilReadMask = 255,
            .StencilWriteMask = stencil == 2 ? 255 : 0, .FrontFace = face, .BackFace = face};
        TRY(ID3D11Device_CreateDepthStencilState(dev, &desc, &states[test][stencil]));
    }
    return 0;
}

uint64_t entry(void) {
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx));
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .Usage = D3D11_USAGE_STAGING,
        .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, FMT(R32G32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    const D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                                     .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    const D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    const D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER};
    static const D3D11_BLEND_DESC blend = {.RenderTarget = {{TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE,
        D3D11_BLEND_OP_ADD, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
        D3D11_COLOR_WRITE_ENABLE_ALL}}};
    const D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE,
                                          .DepthClipEnable = TRUE, .ScissorEnable = TRUE};
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    ID3D11SamplerState *point;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage));
    TRY(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &blit));
    TRY(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &triangle));
    TRY(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &sample));
    TRY(ID3D11Device_CreatePixelShader(dev, mrt11_ps, sizeof(mrt11_ps), NULL, &many));
    TRY(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input));
    TRY(ID3D11Device_CreateBuffer(dev, &verts, &data, &vb));
    TRY(ID3D11Device_CreateSamplerState(dev, &filter, &point));
    TRY(ID3D11Device_CreateBlendState(dev, &blend, &add));
    TRY(ID3D11Device_CreateRasterizerState(dev, &raster, &cut));
    UINT line = create_states();
    if (line || (line = create()))
        return line;
    const UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &point);
    ID3D11DeviceContext_RSSetState(ctx, cut);
    for (UINT round = 0; round < ROUNDS; ++round) {
        seed = (round + BASE) * 7919 + 1;
        turn();
        for (UINT step = 0; step < STEPS; ++step) {
            const UINT what = roll(100);
            uint64_t error = 0;
            if (what < 45)
                draw();
            else if (what < 62)
                turn();
            else if (what < 76)
                clear_color();
            else if (what < 92)
                clear_depth();
            else if (what < 95)
                copy();
            else if (what < 96)
                ID3D11DeviceContext_Flush(ctx);
            else if (what < 97)
                error = roll(3) ? replace_color() : replace_depth();
            else if (what < 98)
                roll(3) ? write_half() : copy_depth();
            else
                error = verify(pick(COLORS));
            if (error)
                return (uint64_t)(round + 1) << 44 | (uint64_t)step << 32 | error;
        }
        for (int i = 0; i < COLORS; ++i) {
            uint64_t error = verify(i);
            if (error)
                return (uint64_t)(round + 1) << 44 | (uint64_t)0xfff << 32 | error;
        }
    }
    return 0x1a7e1100;
}
