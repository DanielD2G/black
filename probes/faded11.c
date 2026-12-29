#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Draws that blend something or nothing, by what is zero in the constants of
// both shaders. A model in memory says what each column of two targets and of a
// depth buffer must hold, so a draw that is left out although it did something
// shows up. Every number is zero or one, and then all of the blending is exact.

#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define TRY(call) do { if (FAILED(call)) return 0xbad0000 + __LINE__; } while (0)
// Each round has its own seed, so -DBASE=1000 -DROUNDS=500 checks other ones.
#ifndef BASE
#define BASE 0
#endif
#ifndef ROUNDS
#define ROUNDS 200
#endif
enum { SIDE = 32, DRAWS = 24, BLENDS = 160, TARGETS = 2, SHADERS = 4, LEVELS = 4 };
enum { SCALE, SUM, LIMIT, PAIR };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *textures[TARGETS], *stage;
static ID3D11RenderTargetView *views[TARGETS];
static ID3D11DepthStencilView *dsv;
static ID3D11PixelShader *pixels[SHADERS];
static ID3D11BlendState *blends[BLENDS];
static D3D11_BLEND_DESC descs[BLENDS];
static ID3D11DepthStencilState *states[2];
static ID3D11Buffer *scales, *looks; // Of the vertex shader and of the pixel shader.
static float held[TARGETS][SIDE][4], deep[SIDE];
static uint32_t seed;

static uint32_t roll(uint32_t n) {
    seed = seed * 1664525 + 1013904223;
    return (seed >> 16) % n;
}

// Mostly the blending of what fades, and anything else now and then.
static D3D11_BLEND blend(int alpha, int target) {
    static const D3D11_BLEND usual[2][3] = {{D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_ZERO},
                                            {D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR}};
    static const D3D11_BLEND all[] = {
        D3D11_BLEND_ZERO, D3D11_BLEND_ONE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA,
        D3D11_BLEND_DEST_ALPHA, D3D11_BLEND_INV_DEST_ALPHA, D3D11_BLEND_BLEND_FACTOR, D3D11_BLEND_INV_BLEND_FACTOR,
        D3D11_BLEND_SRC_ALPHA_SAT, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_DEST_COLOR,
        D3D11_BLEND_INV_DEST_COLOR};
    if (roll(4))
        return usual[target][roll(alpha ? 2 : 3)];
    return all[roll(alpha ? 9 : 13)];
}

static float factor(D3D11_BLEND kind, const float *s, const float *d, const float *constant, UINT c) {
    switch (kind) {
    case D3D11_BLEND_ONE: return 1;
    case D3D11_BLEND_SRC_COLOR: return s[c];
    case D3D11_BLEND_INV_SRC_COLOR: return 1 - s[c];
    case D3D11_BLEND_SRC_ALPHA: return s[3];
    case D3D11_BLEND_INV_SRC_ALPHA: return 1 - s[3];
    case D3D11_BLEND_DEST_ALPHA: return d[3];
    case D3D11_BLEND_INV_DEST_ALPHA: return 1 - d[3];
    case D3D11_BLEND_DEST_COLOR: return d[c];
    case D3D11_BLEND_INV_DEST_COLOR: return 1 - d[c];
    case D3D11_BLEND_SRC_ALPHA_SAT: return c == 3 ? 1 : s[3] < 1 - d[3] ? s[3] : 1 - d[3];
    case D3D11_BLEND_BLEND_FACTOR: return constant[c];
    case D3D11_BLEND_INV_BLEND_FACTOR: return 1 - constant[c];
    default: return 0;
    }
}

static float unit(float x) { return x < 0 ? 0 : x > 1 ? 1 : x; }

static float mix(D3D11_BLEND_OP op, float s, float sf, float d, float df) {
    switch (op) {
    case D3D11_BLEND_OP_SUBTRACT: return unit(s * sf - d * df);
    case D3D11_BLEND_OP_REV_SUBTRACT: return unit(d * df - s * sf);
    case D3D11_BLEND_OP_MIN: return s < d ? s : d;
    case D3D11_BLEND_OP_MAX: return s > d ? s : d;
    default: return unit(s * sf + d * df);
    }
}

// A zero of either sign, a one, or something else that ends up at either.
static float number(void) {
    static const float all[] = {0, 0, 0, -0.f, 1, 1, 1, 2};
    return all[roll(8)];
}

static uint32_t create(void) {
    const D3D11_TEXTURE2D_DESC color = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    D3D11_TEXTURE2D_DESC desc = color;
    for (UINT i = 0; i < TARGETS; ++i) {
        TRY(ID3D11Device_CreateTexture2D(dev, &color, NULL, &textures[i]));
        TRY(ID3D11Device_CreateRenderTargetView(dev, RES(textures[i]), NULL, &views[i]));
    }
    desc.Usage = D3D11_USAGE_STAGING, desc.BindFlags = 0, desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage));
    ID3D11Texture2D *depth;
    desc = color, desc.Format = FMT(D32_FLOAT), desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth));
    TRY(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv));
    const struct { const void *code; SIZE_T size; } programs[SHADERS] = {
        {faded_ps, sizeof(faded_ps)}, {faded_sum_ps, sizeof(faded_sum_ps)},
        {faded_limit_ps, sizeof(faded_limit_ps)}, {faded_pair_ps, sizeof(faded_pair_ps)}};
    for (UINT i = 0; i < SHADERS; ++i)
        TRY(ID3D11Device_CreatePixelShader(dev, programs[i].code, programs[i].size, NULL, &pixels[i]));
    static const D3D11_BLEND_OP ops[] = {D3D11_BLEND_OP_ADD, D3D11_BLEND_OP_SUBTRACT, D3D11_BLEND_OP_REV_SUBTRACT,
                                         D3D11_BLEND_OP_MIN, D3D11_BLEND_OP_MAX};
    for (UINT i = 0; i < BLENDS; ++i) {
        descs[i].IndependentBlendEnable = i & 1;
        for (UINT t = 0; t < 8; ++t)
            descs[i].RenderTarget[t] = (D3D11_RENDER_TARGET_BLEND_DESC){
                roll(12) != 0, blend(0, 0), blend(0, 1), ops[roll(4) ? 0 : roll(5)],
                blend(1, 0), blend(1, 1), ops[roll(4) ? 0 : roll(5)], roll(3) ? 15 : roll(16)};
        TRY(ID3D11Device_CreateBlendState(dev, &descs[i], &blends[i]));
    }
    for (UINT i = 0; i < 2; ++i) {
        const D3D11_DEPTH_STENCIL_DESC state = {.DepthEnable = TRUE, .DepthFunc = D3D11_COMPARISON_LESS_EQUAL,
            .DepthWriteMask = i ? D3D11_DEPTH_WRITE_MASK_ALL : D3D11_DEPTH_WRITE_MASK_ZERO};
        TRY(ID3D11Device_CreateDepthStencilState(dev, &state, &states[i]));
    }
    // A triangle for each color made of zeros and ones.
    static float vertices[16 * 3][8];
    for (UINT i = 0; i < 48; ++i) {
        vertices[i][0] = i % 3 == 2 ? 3 : -1;
        vertices[i][1] = i % 3 == 1 ? 3 : -1;
        vertices[i][3] = 1;
        for (UINT c = 0; c < 4; ++c)
            vertices[i][4 + c] = i / 3 >> c & 1;
    }
    const D3D11_BUFFER_DESC mesh = {.ByteWidth = sizeof(vertices), .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    const D3D11_SUBRESOURCE_DATA data = {vertices, 0, 0};
    const D3D11_BUFFER_DESC scale = {.ByteWidth = 16, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const D3D11_BUFFER_DESC look = {.ByteWidth = 48, .Usage = D3D11_USAGE_DYNAMIC,
        .BindFlags = D3D11_BIND_CONSTANT_BUFFER, .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    ID3D11Buffer *buffer;
    TRY(ID3D11Device_CreateBuffer(dev, &mesh, &data, &buffer));
    TRY(ID3D11Device_CreateBuffer(dev, &scale, NULL, &scales));
    TRY(ID3D11Device_CreateBuffer(dev, &look, NULL, &looks));
    const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, FMT(R32G32B32A32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    ID3D11InputLayout *layout;
    ID3D11VertexShader *vertex;
    TRY(ID3D11Device_CreateInputLayout(dev, elements, 2, faded_vs, sizeof(faded_vs), &layout));
    TRY(ID3D11Device_CreateVertexShader(dev, faded_vs, sizeof(faded_vs), NULL, &vertex));
    const UINT stride = 32, offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &buffer, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &scales);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks);
    return 0;
}

static uint32_t draw(int tested) {
    static float scale[4], look[3][4];
    const UINT shader = roll(SHADERS), of = roll(BLENDS), corner = roll(4) ? 15 : roll(16), writes = roll(2);
    const UINT first = roll(SIDE), end = first + 1 + roll(SIDE - first);
    const float z = (1 + roll(LEVELS)) / 8.f, constant[4] = {roll(2), roll(2), roll(2), roll(2)};
    // What does not change must count as well.
    if (roll(3)) {
        for (UINT c = 0; c < 4; ++c)
            scale[c] = number();
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(scales), 0, NULL, scale, 0, 0);
    }
    if (roll(3)) {
        D3D11_MAPPED_SUBRESOURCE map;
        TRY(ID3D11DeviceContext_Map(ctx, RES(looks), 0, D3D11_MAP_WRITE_DISCARD, 0, &map));
        for (UINT c = 0; c < 12; ++c)
            ((float *)map.pData)[c] = look[c / 4][c % 4] = number();
        ID3D11DeviceContext_Unmap(ctx, RES(looks), 0);
    }
    const D3D11_VIEWPORT viewport = {first, 0, end - first, SIDE, z, z};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_PSSetShader(ctx, pixels[shader], NULL, 0);
    ID3D11DeviceContext_OMSetBlendState(ctx, blends[of], constant, UINT32_MAX);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, states[writes], 0);
    ID3D11DeviceContext_Draw(ctx, 3, corner * 3);

    float colors[TARGETS][4];
    for (UINT c = 0; c < 4; ++c) {
        const float in = (corner >> c & 1) * scale[c], alpha = (corner >> 3 & 1) * scale[3], one = in * look[0][c];
        const float more = look[2][c];
        colors[0][c] = unit(shader == SUM ? one + more : shader == LIMIT ? (one > more ? one : more) : one);
        colors[1][c] = c == 3 ? 0 : unit(alpha * look[1][c]);
    }
    for (UINT x = first; x < end; ++x) {
        if (tested && z > deep[x])
            continue;
        if (tested && writes)
            deep[x] = z;
        for (UINT t = 0; t < (shader == PAIR ? TARGETS : 1); ++t) {
            const D3D11_RENDER_TARGET_BLEND_DESC *b =
                &descs[of].RenderTarget[descs[of].IndependentBlendEnable ? t : 0];
            const float *s = colors[t], d[4] = {held[t][x][0], held[t][x][1], held[t][x][2], held[t][x][3]};
            for (UINT c = 0; c < 4; ++c) {
                const int a = c == 3;
                if (!(b->RenderTargetWriteMask >> c & 1))
                    continue;
                held[t][x][c] = !b->BlendEnable ? s[c] :
                    mix(a ? b->BlendOpAlpha : b->BlendOp, s[c],
                        factor(a ? b->SrcBlendAlpha : b->SrcBlend, s, d, constant, c), d[c],
                        factor(a ? b->DestBlendAlpha : b->DestBlend, s, d, constant, c));
            }
        }
    }
    return 0;
}

static uint64_t check(UINT round) {
    for (UINT t = 0; t < TARGETS; ++t) {
        D3D11_MAPPED_SUBRESOURCE map;
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(textures[t]));
        TRY(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map));
        for (UINT y = 0; y < SIDE; ++y) {
            const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
            for (UINT i = 0; i < SIDE * 4; ++i)
                if (row[i] != (BYTE)(held[t][i / 4][i % 4] * 255))
                    return (uint64_t)(round + 1) << 32 | t << 24 | y << 16 | i << 8 | row[i];
        }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    }
    return 0;
}

uint64_t entry(void) {
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx));
    seed = 1;
    uint64_t wrong = create();
    for (UINT round = BASE; !wrong && round < BASE + ROUNDS; ++round) {
        seed = round * 7919 + 1;
        const int tested = roll(2);
        for (UINT t = 0; t < TARGETS; ++t) {
            const FLOAT value[4] = {roll(2), roll(2), roll(2), roll(2)};
            for (UINT i = 0; i < SIDE * 4; ++i)
                held[t][i / 4][i % 4] = value[i % 4];
            ID3D11DeviceContext_ClearRenderTargetView(ctx, views[t], value);
        }
        for (UINT x = 0; x < SIDE; ++x)
            deep[x] = 1;
        ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, TARGETS, views, tested ? dsv : NULL);
        for (UINT i = 0; !wrong && i < DRAWS; ++i)
            wrong = draw(tested);
        wrong = wrong ? wrong : check(round);
    }
    return wrong ? wrong : 0xfaded110;
}
