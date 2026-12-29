// Draws random scenes that test and write depth and stencil, most of them without a
// color to write, and works out on its own what Direct3D says that they leave. A driver
// may take a draw without color for one that only wants the depth, and drop fragments
// early that still have to change the stencil.
//
// Every edge is on the border of a pixel and every depth is one of a few that both
// formats hold exactly. BLACK_GUEST_DEBUG=1 lists the wrong scenes. With BLACK_SEARCH the
// program also repeats each one with fewer draws, and names the first that goes wrong.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "shaders12.h"
#define vs12 vs66
#define ps12 ps66
#define linear12 linear66
#include "dxil/shaders12.h"
#undef vs12
#undef ps12
#undef linear12
#include "dxil/cutout.h"

#define COUNT(a) (sizeof(a) / sizeof(*(a)))
enum { SIDE = 96, SCENES = 320, STEPS = 24, PARTS = 3, PLAIN = 48, PAIRS = 256, POOL = PLAIN + PAIRS + 128,
       LEVELS = 6, CUT_ROWS = 48, VERTICES = 6 * PARTS, SHOWN = 40, LISTED = 40 };
// What a draw does with the color: writes it, has a target and writes none of it, or has no target.
enum { COLOR, MASKED, BARE, KINDS };
// Black translates the two languages in different ways. CUT discards the upper rows.
enum { DXBC, DXIL, CUT, NO_PIXEL, SHADERS };
enum { CLEAR, QUADS, SCISSOR, PORT };
enum { MISSED, DISCARDED, STENCIL_FAIL, DEPTH_FAIL, PASS, FATES };

typedef struct {
    D3D12_DEPTH_STENCIL_DESC test;
    uint8_t kind, shader, mask;
    uint8_t alone; // Goes to the scenes without a target.
    ID3D12PipelineState *made[2];
} State;

typedef struct {
    uint8_t left, top, right, bottom, level, back;
} Part;

typedef struct {
    uint32_t color;
    uint16_t state;
    uint8_t what, parts, ref;
    uint8_t planes; // of a clear. It covers everything if it has no parts.
    uint8_t level;
    Part part[PARTS];
} Step;

typedef struct {
    uint32_t stencils, depths, colors, x, y, fates[FATES];
    uint32_t got[3], want[3]; // The stencil, the depth and the color of the first wrong pixel.
} Report;

static const DXGI_FORMAT formats[2] = {DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_D24_UNORM_S8_UINT};
static const float levels[LEVELS] = {0, .2f, .4f, .6f, .8f, 1};

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *allocator;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12Resource *color, *shown, *depths[2], *upload, *readback;
static ID3D12PipelineState *show;
static D3D12_CPU_DESCRIPTOR_HANDLE rtvs[2], dsvs[2];
static D3D12_PLACED_SUBRESOURCE_FOOTPRINT places[4]; // The color, the depth, the stencil and the depth as a color.
static float (*vertices)[VERTICES][8];
static const uint8_t *results;
static UINT64 serial;

static State pool[POOL];
static Step steps[STEPS];
static uint32_t step_count, format;
static uint8_t want_stencil[SIDE][SIDE], want_level[SIDE][SIDE], fates[SIDE][SIDE];
static uint32_t want_color[SIDE][SIDE];

static uint32_t seed;
static uint32_t next(uint32_t n) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return (seed >> 8) % n;
}

static int passes(uint32_t func, uint32_t a, uint32_t b) {
    return (func - 1) >> (a < b ? 0 : a == b ? 1 : 2) & 1;
}

static uint32_t change(D3D12_STENCIL_OP op, uint32_t old, uint32_t ref) {
    switch (op) {
    case D3D12_STENCIL_OP_ZERO: return 0;
    case D3D12_STENCIL_OP_REPLACE: return ref;
    case D3D12_STENCIL_OP_INCR_SAT: return old == 255 ? 255 : old + 1;
    case D3D12_STENCIL_OP_DECR_SAT: return old ? old - 1 : 0;
    case D3D12_STENCIL_OP_INVERT: return old ^ 255;
    case D3D12_STENCIL_OP_INCR: return (old + 1) & 255;
    case D3D12_STENCIL_OP_DECR: return (old - 1) & 255;
    default: return old;
    }
}

// The shader that discards has the place of the pixel in its color.
static uint32_t shaded(const State *t, uint32_t rgba, uint32_t x, uint32_t y) {
    if (t->shader != CUT)
        return rgba;
    const uint32_t r = (uint32_t)((x + .5f) / 128 * 255 + .5f), g = (uint32_t)((y + .5f) / 96 * 255 + .5f);
    return r | g << 8 | (rgba & 0xff0000) | 0xff000000;
}

static void fragment(const State *t, const Step *s, const Part *p, uint32_t x, uint32_t y) {
    const D3D12_DEPTH_STENCIL_DESC *d = &t->test;
    const D3D12_DEPTH_STENCILOP_DESC *face = p->back ? &d->BackFace : &d->FrontFace;
    const uint32_t old = want_stencil[y][x];
    D3D12_STENCIL_OP op;
    if (t->shader == CUT && y < CUT_ROWS) {
        fates[y][x] = DISCARDED;
        return;
    }
    if (d->StencilEnable && !passes(face->StencilFunc, s->ref & d->StencilReadMask, old & d->StencilReadMask)) {
        fates[y][x] = STENCIL_FAIL;
        op = face->StencilFailOp;
    } else if (d->DepthEnable && !passes(d->DepthFunc, p->level, want_level[y][x])) {
        fates[y][x] = DEPTH_FAIL;
        op = face->StencilDepthFailOp;
    } else {
        fates[y][x] = PASS;
        op = face->StencilPassOp;
        if (d->DepthEnable && d->DepthWriteMask)
            want_level[y][x] = p->level;
        for (uint32_t i = 0; i < 4 && t->kind == COLOR; ++i)
            if (t->mask >> i & 1)
                ((uint8_t *)&want_color[y][x])[i] = shaded(t, s->color, x, y) >> 8 * i;
    }
    if (d->StencilEnable)
        want_stencil[y][x] = (old & ~d->StencilWriteMask) | (change(op, old, s->ref) & d->StencilWriteMask);
}

static void expect(const Step *s) {
    static const Part all = {.right = SIDE, .bottom = SIDE};
    memset(fates, MISSED, sizeof(fates));
    for (uint32_t i = 0; i < (s->parts ? s->parts : 1u); ++i) {
        const Part *p = s->parts ? &s->part[i] : &all;
        for (uint32_t y = p->top; y < p->bottom; ++y)
            for (uint32_t x = p->left; x < p->right; ++x) {
                if (s->what != CLEAR) {
                    fragment(&pool[s->state], s, p, x, y);
                    continue;
                }
                fates[y][x] = PASS;
                if (s->planes & D3D12_CLEAR_FLAG_DEPTH)
                    want_level[y][x] = s->level;
                if (s->planes & D3D12_CLEAR_FLAG_STENCIL)
                    want_stencil[y][x] = s->ref;
            }
    }
}

static HRESULT make_pipeline(const State *t, uint32_t f, ID3D12PipelineState **out) {
    static const D3D12_INPUT_ELEMENT_DESC input[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
    static const D3D12_SHADER_BYTECODE pixels[SHADERS] = {[DXBC] = {linear12, sizeof(linear12)},
                                                          [DXIL] = {linear66, sizeof(linear66)},
                                                          [CUT] = {cutout66, sizeof(cutout66)}};
    static D3D12_GRAPHICS_PIPELINE_STATE_DESC desc;
    desc = (D3D12_GRAPHICS_PIPELINE_STATE_DESC){.pRootSignature = root, .PS = pixels[t->shader],
        .VS = {t->shader == DXBC ? vs12 : vs66, t->shader == DXBC ? sizeof(vs12) : sizeof(vs66)},
        .SampleMask = UINT_MAX, .DepthStencilState = t->test,
        .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE,
                            .DepthClipEnable = TRUE},
        .InputLayout = {input, COUNT(input)}, .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        .NumRenderTargets = t->kind != BARE, .DSVFormat = formats[f], .SampleDesc = {1, 0}};
    desc.RTVFormats[0] = t->kind == BARE ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = t->kind == COLOR ? t->mask : 0;
    return ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)out);
}

// The first ones are what a renderer sends for its opaque geometry, or before it. Then comes
// every pair of tests without a color, in both languages and with and without writing the depth.
static void random_state(State *t, uint32_t i) {
    static const uint8_t masks[] = {255, 255, 255, 15, 240, 60, 1, 128, 0};
    static const uint8_t ops[] = {D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_ZERO,
                                  D3D12_STENCIL_OP_REPLACE, D3D12_STENCIL_OP_REPLACE, D3D12_STENCIL_OP_INCR_SAT,
                                  D3D12_STENCIL_OP_DECR_SAT, D3D12_STENCIL_OP_INVERT, D3D12_STENCIL_OP_INCR,
                                  D3D12_STENCIL_OP_DECR};
    static const uint8_t ordered[] = {D3D12_COMPARISON_FUNC_LESS_EQUAL, D3D12_COMPARISON_FUNC_GREATER_EQUAL,
                                      D3D12_COMPARISON_FUNC_LESS, D3D12_COMPARISON_FUNC_GREATER};
    D3D12_DEPTH_STENCIL_DESC *d = &t->test;
    const uint32_t n = i - PLAIN;
    const int plain = i < PLAIN, pair = !plain && n < PAIRS;
    t->kind = plain ? (i / 4) % KINDS : pair ? MASKED : next(3) ? 1 + next(2) : COLOR;
    t->alone = t->kind == BARE;
    t->shader = pair ? n / 128 : next(plain ? 2 : t->kind == BARE ? 4 : 3);
    t->mask = next(3) ? 15 : 1 + next(14);
    d->DepthEnable = plain || pair || next(6);
    d->DepthFunc = plain ? ordered[i % 4] : pair ? 1 + n % 8 : 1 + next(8);
    d->DepthWriteMask = plain || (pair ? n / 64 % 2 : next(2));
    d->StencilEnable = plain ? i / 24 : pair || next(8);
    d->StencilReadMask = masks[plain ? 0 : next(pair ? 6 : COUNT(masks))];
    d->StencilWriteMask = masks[plain ? 0 : next(pair ? 6 : COUNT(masks))];
    const int same = next(2);
    D3D12_DEPTH_STENCILOP_DESC *faces[] = {&d->FrontFace, &d->BackFace};
    const uint32_t kept = pair && (n / 64 + n / 128) % 2 ? 2 : 0; // Half of the pairs change it in every case.
    for (uint32_t f = 0; f < 2; ++f)
        *faces[f] = plain ? (D3D12_DEPTH_STENCILOP_DESC){D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP,
                                                         D3D12_STENCIL_OP_REPLACE, D3D12_COMPARISON_FUNC_ALWAYS}
                          : (D3D12_DEPTH_STENCILOP_DESC){ops[kept + next(COUNT(ops) - kept)],
                                                         ops[kept + next(COUNT(ops) - kept)],
                                                         ops[kept + next(COUNT(ops) - kept)], 1 + next(8)};
    if (pair)
        d->FrontFace.StencilFunc = 1 + n / 8 % 8;
    if (same)
        d->BackFace = d->FrontFace;
}

// Often one of a few, so that they meet.
static uint8_t random_stencil(void) {
    static const uint8_t few[] = {0, 1, 2, 16, 127, 128, 254, 255};
    return next(4) ? few[next(COUNT(few))] : next(256);
}

static Part random_part(void) {
    const uint32_t x = next(SIDE), y = next(SIDE), w = 1 + next(SIDE - x), h = 1 + next(SIDE - y);
    // Some of them start at a corner, and are larger for it.
    return (Part){next(4) ? x : 0, next(4) ? y : 0, x + w, y + h, 1 + next(LEVELS - 2), next(2)};
}

static void random_clear(Step *s, uint32_t parts) {
    *s = (Step){.what = CLEAR, .parts = parts, .planes = 1 + next(3), .level = next(LEVELS), .ref = random_stencil()};
    for (uint32_t i = 0; i < parts; ++i)
        s->part[i] = random_part();
}

// Whether the depth only moves one way in the scene. A coarse test of the GPU needs that.
static int follows(const D3D12_DEPTH_STENCIL_DESC *d, uint32_t order) {
    return !order || !d->DepthEnable || !d->DepthWriteMask || d->DepthFunc == D3D12_COMPARISON_FUNC_NEVER ||
           d->DepthFunc == D3D12_COMPARISON_FUNC_EQUAL ||
           (d->DepthFunc - 1) == (order == 1 ? 1u : 4u) || (d->DepthFunc - 1) == (order == 1 ? 3u : 6u);
}

static void random_scene(uint32_t n) {
    seed = n * 2654435761u + 1;
    format = n & 1;
    const uint32_t order = next(3), targets = next(4), opaque = next(6), patches = next(2) * (1 + next(3));
    step_count = STEPS - next(8);
    for (uint32_t i = 0; i < step_count; ++i) {
        Step *s = &steps[i];
        if (!i || i <= patches || next(24) == 0) {
            random_clear(s, i && next(8) ? 1 + next(PARTS) : 0);
            if (!i) {
                s->planes = D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL;
                if (order && next(4))
                    s->level = order == 1 ? LEVELS - 1 : 0;
            }
            continue;
        }
        *s = (Step){.what = QUADS + next(3), .parts = 1, .ref = random_stencil()};
        for (uint32_t j = 0; j < 4; ++j)
            s->color |= 17u * next(16) << 8 * j;
        const int first = i <= patches + opaque;
        const State *t;
        // Some scenes always have a target, and some never do.
        do {
            s->state = first ? next(PLAIN) : PLAIN + next(POOL - PLAIN);
            t = &pool[s->state];
        } while (!follows(&t->test, order) || (targets < 2 && targets != t->alone));
        if (s->what == QUADS)
            s->parts += next(PARTS);
        for (uint32_t j = 0; j < s->parts; ++j)
            s->part[j] = random_part();
        if (first && next(2))
            s->part[0] = (Part){.right = SIDE, .bottom = SIDE, .level = s->part[0].level, .back = s->part[0].back};
    }
}

static void corner(float *v, float x, float y, uint32_t level, uint32_t rgba) {
    v[0] = x, v[1] = y, v[2] = levels[level], v[3] = 1;
    for (uint32_t i = 0; i < 4; ++i)
        v[4 + i] = (rgba >> 8 * i & 255) / 255.f;
}

// One triangle over everything.
static void triangle_corner(float *v, uint32_t i, const Part *p, uint32_t level, uint32_t rgba) {
    static const float at[3][2] = {{-1, 1}, {3, 1}, {-1, -3}};
    i = p->back && i ? 3 - i : i;
    corner(v, at[i][0], at[i][1], level, rgba);
}

static void draw(const Step *s, uint32_t slot, ID3D12PipelineState *pipeline) {
    static const uint8_t corners[2][6] = {{0, 1, 2, 2, 1, 3}, {0, 2, 1, 1, 2, 3}};
    const Part *p = s->part;
    D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    D3D12_RECT rect = {0, 0, SIDE, SIDE};
    uint32_t count = 0;
    if (s->what == SCISSOR) {
        rect = (D3D12_RECT){p->left, p->top, p->right, p->bottom};
        for (; count < 3; ++count)
            triangle_corner(vertices[slot][count], count, p, p->level, s->color);
    } else {
        for (; p < s->part + s->parts; ++p) {
            float x[2] = {p->left / (SIDE / 2.f) - 1, p->right / (SIDE / 2.f) - 1};
            float y[2] = {1 - p->top / (SIDE / 2.f), 1 - p->bottom / (SIDE / 2.f)};
            if (s->what == PORT) {
                port = (D3D12_VIEWPORT){p->left, p->top, p->right - p->left, p->bottom - p->top, 0, 1};
                x[0] = y[1] = -1, x[1] = y[0] = 1;
            }
            for (uint32_t i = 0; i < 6; ++i, ++count) {
                const uint32_t at = corners[p->back][i];
                corner(vertices[slot][count], x[at & 1], y[at >> 1], p->level, s->color);
            }
        }
    }
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_OMSetStencilRef(list, s->ref);
    ID3D12GraphicsCommandList_DrawInstanced(list, count, 1, VERTICES * slot, 0);
}

static void turn(ID3D12Resource *r, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER b = {.Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static void fetch(ID3D12Resource *image, uint32_t sub, const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *place) {
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = image, .SubresourceIndex = sub};
    const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                            .PlacedFootprint = *place};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
}

// Without 24 bits in the device Black refuses to copy these depths, so a test for each of
// them leaves its number in a color.
static void show_depth(void) {
    static const Part all = {.right = SIDE, .bottom = SIDE};
    const D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT rect = {0, 0, SIDE, SIDE};
    const float black[4] = {0};
    for (uint32_t i = 0; i < LEVELS; ++i)
        for (uint32_t j = 0; j < 3; ++j)
            triangle_corner(vertices[STEPS][3 * i + j], j, &all, i, 0x010101 * SHOWN * (i + 1));
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtvs[1], FALSE, &dsvs[1]);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtvs[1], black, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_SetPipelineState(list, show);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3 * LEVELS, 1, VERTICES * STEPS, 0);
}

// Runs the first steps, or only the clears and the last one. That one may have another pipeline.
static int run(uint32_t count, int only, ID3D12PipelineState *last) {
    const D3D12_VERTEX_BUFFER_VIEW view = {ID3D12Resource_GetGPUVirtualAddress(upload),
                                           sizeof(*vertices) * (STEPS + 1), 32};
    const D3D12_CPU_DESCRIPTOR_HANDLE dsv = dsvs[format];
    const float black[4] = {0};
    int bare = 0;
    if (FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, NULL)))
        return 0;
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &view);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtvs[0], FALSE, &dsv);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtvs[0], black, 0, NULL);
    memset(want_color, 0, sizeof(want_color));
    for (uint32_t i = 0; i < count; ++i) {
        const Step *s = &steps[i];
        const State *t = &pool[s->state];
        if (only && s->what != CLEAR && i + 1 < count)
            continue;
        expect(s);
        if (s->what == CLEAR) {
            D3D12_RECT rects[PARTS];
            for (uint32_t j = 0; j < s->parts; ++j)
                rects[j] = (D3D12_RECT){s->part[j].left, s->part[j].top, s->part[j].right, s->part[j].bottom};
            ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, s->planes, levels[s->level], s->ref,
                                                            s->parts, s->parts ? rects : NULL);
            continue;
        }
        ID3D12PipelineState *other = i + 1 == count ? last : NULL;
        if (bare != (t->kind == BARE && !other)) {
            bare = !bare;
            ID3D12GraphicsCommandList_OMSetRenderTargets(list, !bare, bare ? NULL : &rtvs[0], FALSE, &dsv);
        }
        draw(s, i, other ? other : t->made[format]);
    }
    ID3D12Resource *depth = depths[format], *images[] = {color, depth, format ? shown : NULL};
    D3D12_RESOURCE_STATES states[] = {D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_DEPTH_WRITE,
                                      D3D12_RESOURCE_STATE_RENDER_TARGET};
    if (format)
        show_depth();
    for (uint32_t i = 0; i < 3 && images[i]; ++i)
        turn(images[i], states[i], D3D12_RESOURCE_STATE_COPY_SOURCE);
    fetch(color, 0, &places[0]);
    fetch(format ? shown : depth, 0, &places[format ? 3 : 1]);
    fetch(depth, 1, &places[2]);
    for (uint32_t i = 0; i < 3 && images[i]; ++i)
        turn(images[i], D3D12_RESOURCE_STATE_COPY_SOURCE, states[i]);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, ++serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL));
}

static uint32_t apart(uint32_t a, uint32_t b) { return a > b ? a - b : b - a; }

static int holds(uint32_t raw, uint32_t level) {
    const union { float value; uint32_t bits; } f = {levels[level]};
    return format ? (raw & 0xffffff) == 0x010101 * SHOWN * (level + 1) : apart(raw, f.bits) <= 1;
}

static int same_color(uint32_t a, uint32_t b) {
    for (uint32_t i = 0; i < 32; i += 8)
        if (apart(a >> i & 255, b >> i & 255) > 1)
            return 0;
    return 1;
}

static Report compare(void) {
    Report r = {0};
    for (uint32_t y = 0; y < SIDE; ++y) {
        const uint8_t *rows[4];
        for (uint32_t i = 0; i < 4; ++i)
            rows[i] = results + places[i].Offset + y * places[i].Footprint.RowPitch;
        const uint32_t *c = (const uint32_t *)rows[0], *z = (const uint32_t *)rows[format ? 3 : 1];
        const uint8_t *s = rows[2];
        for (uint32_t x = 0; x < SIDE; ++x) {
            const int stencil = s[x] != want_stencil[y][x], depth = !holds(z[x], want_level[y][x]);
            const int other = !same_color(c[x], want_color[y][x]);
            if (!stencil && !depth && !other)
                continue;
            if (!(r.stencils + r.depths + r.colors)) {
                r.x = x, r.y = y;
                r.got[0] = s[x], r.got[1] = z[x], r.got[2] = c[x];
                r.want[0] = want_stencil[y][x], r.want[1] = want_level[y][x], r.want[2] = want_color[y][x];
            }
            r.stencils += stencil, r.depths += depth, r.colors += other;
            r.fates[fates[y][x]] += stencil || depth;
        }
    }
    return r;
}

static int wrong(const Report *r) { return r->stencils || r->depths || r->colors; }

static char text[512];
static void tell(uint32_t scene, const char *what, uint32_t count, const Report *r) {
    sprintf(text, "scene %u %s, %s %u of %u: wrong pixels stencil %u depth %u color %u, first %u,%u "
            "stencil %02x not %02x, depth %08x not level %u, color %08x not %08x",
            scene, format ? "D24S8" : "D32S8", what, count, step_count, r->stencils, r->depths, r->colors, r->x, r->y,
            r->got[0], r->want[0], r->got[1], r->want[1], r->got[2], r->want[2]);
    OutputDebugStringA(text);
}

#ifdef BLACK_SEARCH
static const char *const kinds[KINDS] = {"color", "masked", "no target"};
static const char *const shaders[SHADERS] = {"DXBC", "DXIL", "DXIL with discards", "no pixel shader"};
static uint32_t drawn[KINDS][SHADERS][2], guilty[KINDS][SHADERS][2], cured, soon, lost[FATES];

static void tell_state(const Step *s) {
    static const char *const funcs[] = {"-", "NEVER", "LESS", "EQUAL", "LESS_EQUAL", "GREATER", "NOT_EQUAL",
                                        "GREATER_EQUAL", "ALWAYS"};
    static const char *const ops[] = {"-", "KEEP", "ZERO", "REPLACE", "INCR_SAT", "DECR_SAT", "INVERT", "INCR", "DECR"};
    static const char *const shapes[] = {"clear", "quads", "scissor", "viewport"};
    if (s->what == CLEAR) {
        sprintf(text, "    clear planes %u depth level %u stencil %02x in %u rectangles", s->planes, s->level, s->ref,
                s->parts);
        OutputDebugStringA(text);
        return;
    }
    const State *t = &pool[s->state];
    const D3D12_DEPTH_STENCIL_DESC *d = &t->test;
    int n = sprintf(text, "    state %u %s, %s, write mask %x; depth %s write %u; "
                    "stencil %s read %02x write %02x ref %02x",
                    s->state, kinds[t->kind], shaders[t->shader], t->kind == COLOR ? t->mask : 0,
                    d->DepthEnable ? funcs[d->DepthFunc] : "off", d->DepthWriteMask, d->StencilEnable ? "on" : "off",
                    d->StencilReadMask, d->StencilWriteMask, s->ref);
    const D3D12_DEPTH_STENCILOP_DESC *faces[] = {&d->FrontFace, &d->BackFace};
    for (uint32_t i = 0; i < 2 && d->StencilEnable; ++i)
        n += sprintf(text + n, "; %s %s,%s,%s %s", i ? "back" : "front", ops[faces[i]->StencilFailOp],
                     ops[faces[i]->StencilDepthFailOp], ops[faces[i]->StencilPassOp], funcs[faces[i]->StencilFunc]);
    OutputDebugStringA(text);
    n = sprintf(text, "    %s", shapes[s->what]);
    for (uint32_t i = 0; i < s->parts; ++i)
        n += sprintf(text + n, " %s %u,%u-%u,%u level %u", s->part[i].back ? "back" : "front", s->part[i].left,
                     s->part[i].top, s->part[i].right, s->part[i].bottom, s->part[i].level);
    OutputDebugStringA(text);
}

// Repeats a scene with one step more each time. The guilty one then goes right after the
// clears, and with a color to write.
static int search(uint32_t n) {
    for (uint32_t count = 1; count <= step_count; ++count) {
        if (!run(count, 0, NULL))
            return 0;
        const Report r = compare();
        if (!wrong(&r))
            continue;
        const Step *s = &steps[count - 1];
        const State *t = &pool[s->state];
        tell(n, "goes wrong with step", count, &r);
        tell_state(s);
        sprintf(text, "    wrong where it failed the stencil %u, failed the depth %u, passed %u, discarded %u, "
                "was not %u", r.fates[STENCIL_FAIL], r.fates[DEPTH_FAIL], r.fates[PASS], r.fates[DISCARDED],
                r.fates[MISSED]);
        OutputDebugStringA(text);
        if (s->what == CLEAR)
            return 1;
        ++guilty[t->kind][t->shader][format];
        for (uint32_t i = 0; i < FATES; ++i)
            lost[i] += r.fates[i] != 0;
        if (!run(count, 1, NULL))
            return 0;
        const Report single = compare();
        soon += single.stencils || single.depths;
        sprintf(text, "    right after the clears: stencil %u depth %u", single.stencils, single.depths);
        OutputDebugStringA(text);
        if (t->kind == COLOR)
            return 1;
        State twin = *t;
        ID3D12PipelineState *made = NULL;
        twin.kind = COLOR, twin.mask = 15;
        if (twin.shader == NO_PIXEL)
            twin.shader = DXIL;
        if (FAILED(make_pipeline(&twin, format, &made)) || !run(count, 0, made))
            return 0;
        const Report with = compare();
        cured += !with.stencils && !with.depths;
        sprintf(text, "    with a color to write: stencil %u depth %u", with.stencils, with.depths);
        OutputDebugStringA(text);
        ID3D12PipelineState_Release(made);
        return 1;
    }
    sprintf(text, "scene %u is right when its steps are repeated one by one", n);
    OutputDebugStringA(text);
    return 1;
}

static void summary(void) {
    for (uint32_t i = 0; i < KINDS * SHADERS * 2; ++i) {
        const uint32_t k = i / (SHADERS * 2), s = i / 2 % SHADERS, f = i % 2;
        if (!drawn[k][s][f])
            continue;
        sprintf(text, "%-9s %-18s %s: %u draws, guilty in %u scenes", kinds[k], shaders[s], f ? "D24S8" : "D32S8",
                drawn[k][s][f], guilty[k][s][f]);
        OutputDebugStringA(text);
    }
    sprintf(text, "of the guilty draws %u are right with a color to write and %u are wrong right after the clears too; "
            "wrong where they failed the stencil %u, failed the depth %u, passed %u, discarded %u, were not %u",
            cured, soon, lost[STENCIL_FAIL], lost[DEPTH_FAIL], lost[PASS], lost[DISCARDED], lost[MISSED]);
    OutputDebugStringA(text);
}
#endif

static ID3D12Resource *image(DXGI_FORMAT f, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES first,
                             const D3D12_CLEAR_VALUE *clear, uint32_t subs,
                             D3D12_PLACED_SUBRESOURCE_FOOTPRINT *place, UINT64 *used) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = f, .SampleDesc = {1, 0}, .Flags = flags};
    ID3D12Resource *r = NULL;
    UINT64 size = 0;
    ID3D12Device_GetCopyableFootprints(dev, &desc, 0, subs, *used, place, NULL, NULL, &size);
    *used = (*used + size + 511) & ~511ull;
    ID3D12Device_CreateCommittedResource(dev, &local, 0, &desc, first, clear, &IID_ID3D12Resource, (void **)&r);
    return r;
}

static ID3D12Resource *buffer(D3D12_HEAP_TYPE type, UINT64 size, D3D12_RESOURCE_STATES first, void **data) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *r = NULL;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, first, NULL, &IID_ID3D12Resource,
                                                    (void **)&r)) ||
        FAILED(ID3D12Resource_Map(r, 0, NULL, data)))
        return NULL;
    return r;
}

static int start(void) {
    ID3D12DescriptorHeap *targets, *depth_views;
    ID3DBlob *blob;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC colors = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 2};
    const D3D12_ROOT_SIGNATURE_DESC empty = {.Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                   (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, allocator, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &colors, &IID_ID3D12DescriptorHeap, (void **)&targets)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&depth_views)) ||
        FAILED(D3D12SerializeRootSignature(&empty, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 0;
    ID3D10Blob_Release(blob);
    UINT64 used = 0;
    for (uint32_t i = 0; i < 2; ++i) {
        const D3D12_CLEAR_VALUE black = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM};
        const D3D12_CLEAR_VALUE empty_depth = {.Format = formats[i], .DepthStencil = {1, 0}};
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT unused[2];
        ID3D12Resource **target = i ? &shown : &color;
        *target = image(black.Format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET,
                        &black, 1, &places[i ? 3 : 0], &used);
        depths[i] = image(formats[i], D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE,
                          &empty_depth, 2, i ? unused : &places[1], &used);
        if (!*target || !depths[i])
            return 0;
        rtvs[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(targets);
        dsvs[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depth_views);
        rtvs[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, colors.Type);
        dsvs[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
        ID3D12Device_CreateRenderTargetView(dev, *target, NULL, rtvs[i]);
        ID3D12Device_CreateDepthStencilView(dev, depths[i], NULL, dsvs[i]);
    }
    const State equal = {.test = {.DepthEnable = TRUE, .DepthFunc = D3D12_COMPARISON_FUNC_EQUAL}, .shader = DXIL,
                         .mask = 15};
    if (FAILED(make_pipeline(&equal, 1, &show)))
        return 0;
    upload = buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(*vertices) * (STEPS + 1), D3D12_RESOURCE_STATE_GENERIC_READ,
                    (void **)&vertices);
    readback = buffer(D3D12_HEAP_TYPE_READBACK, used, D3D12_RESOURCE_STATE_COPY_DEST, (void **)&results);
    return upload && readback;
}

uint64_t entry(void) {
    if (!start())
        return 1;
    seed = 0x57e2c112;
    uint32_t refused = 0;
    uint8_t lacks[SHADERS][2] = {{0}}; // What Black refuses once is not worth a second line of its log.
    for (uint32_t i = 0; i < POOL; ++i) {
        State *t = &pool[i];
        random_state(t, i);
        if (t->kind == BARE) {
            uint8_t *lack = &lacks[t->shader][t->test.StencilEnable];
            *lack = *lack || FAILED(make_pipeline(t, 0, &t->made[0])) || FAILED(make_pipeline(t, 1, &t->made[1]));
            if (!*lack)
                continue;
            ++refused;
            t->kind = MASKED;
            t->shader = t->shader == NO_PIXEL ? DXIL : t->shader;
        }
        for (uint32_t f = 0; f < 2; ++f)
            if (FAILED(make_pipeline(t, f, &t->made[f])))
                return 2ull << 32 | i << 1 | f;
    }
    uint32_t bad = 0, first = 0;
    for (uint32_t n = 0; n < SCENES; ++n) {
        random_scene(n);
        if (!run(step_count, 0, NULL))
            return 3ull << 32 | n;
        const Report r = compare();
#ifdef BLACK_SEARCH
        for (uint32_t i = 0; i < step_count; ++i)
            if (steps[i].what != CLEAR)
                ++drawn[pool[steps[i].state].kind][pool[steps[i].state].shader][format];
#endif
        if (!wrong(&r))
            continue;
        if (!bad++)
            first = n;
        if (bad > LISTED)
            continue;
#ifdef BLACK_SEARCH
        if (!search(n))
            return 4ull << 32 | n;
#else
        tell(n, "is wrong", step_count, &r);
#endif
    }
    sprintf(text, "%u of %u scenes are wrong; %u pipelines without a target were refused", bad, SCENES, refused);
    OutputDebugStringA(text);
#ifdef BLACK_SEARCH
    summary();
#endif
    return bad ? 0xbadull << 52 | (uint64_t)bad << 32 | first : 0x57e2c112;
}
