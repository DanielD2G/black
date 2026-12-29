// Draws random scenes twice in one run and compares every bit of color, depth
// and stencil. BLACK_DEPTH_PRIME11 must leave alone a draw that tests stencil
// bits that it also writes. In the reference every draw does so with a bit
// that is always zero, which changes nothing else. A draw without color must do
// the same as one whose color goes to a target that nobody looks at.
//
// The last scenes draw a depth first and then the scene again over another
// depth buffer, which BLACK_DEPTH_SEED11 may start from a copy of the first one.
// Many of them have something in the first pass that the second one does not
// repeat, or change between the two what decides the discards.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
#define COUNT(a) (sizeof(a) / sizeof(*(a)))
enum { SIDE = 96, SCENES = 304, SEEDED = 160, MANY = 16, MARKED = 64, BARE = 128, TARGETS = 4, SPARE = 128, DRAWS = 40, ITEMS = 96, GRID = 24, VERTICES = 24 + 3 * GRID, DYNAMIC = 12 };

typedef struct { float x, y, z, w, u, v; } Vertex;
typedef struct { float scale[4], offset[4]; } Place;
typedef struct { float color[4], params[4], tint[4]; } Look;

enum { FLAT, SHADED, CUT, WALK, LATE, DOT, TWICE, DEPTH, PAIR, CUT_PAIR, CHOICE, SHADERS };
enum { SOLID, OVER, ADD, RED_GREEN, NOTHING, BLENDS };

static uint32_t state;
static uint32_t next(uint32_t n) {
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return (state >> 8) % n;
}

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11PixelShader *pixel[SHADERS];
static ID3D11BlendState *blends[BLENDS];
static ID3D11RasterizerState *rasters[4];
static ID3D11VertexShader *vertex[2]; // The second one moves by a texel.
static ID3D11Buffer *statics, *dynamics, *shared, *indices, *moving_indices, *places[2], *looks[2];
static ID3D11Texture2D *colors[TARGETS + 1], *stage;
static ID3D11RenderTargetView *views[TARGETS + 1];
static ID3D11DepthStencilView *dsv, *first_dsv;
static ID3D11Texture2D *texture;
static uint32_t texels[32 * 32], others[32 * 32];
static ID3D11Query *disjoint, *stamp;
static uint32_t reference[TARGETS * SIDE * SIDE];

void *memset(void *to, int value, size_t size) {
    for (volatile uint8_t *p = to; size--;)
        *p++ = value;
    return to;
}

static void copy(void *to, const void *from, uint32_t size) {
    for (uint32_t i = 0; i < size / 4; ++i)
        ((uint32_t *)to)[i] = ((const uint32_t *)from)[i];
}

static Vertex corner(float x, float y, float z) {
    return (Vertex){x, y, z, 1, x * .5f + .5f, .5f - y * .5f};
}

static void quad(Vertex *v, float left, float right) {
    v[0] = corner(-1, 1, left), v[1] = corner(1, 1, right), v[2] = corner(-1, -1, left);
    v[3] = v[2], v[4] = v[1], v[5] = corner(1, -1, right);
}

// Two planes meet, two coincide, and loose triangles share a few depths.
static void fill(Vertex *v) {
    quad(v, 0, 0);
    quad(v + 6, -.25f, .25f);
    quad(v + 12, .25f, -.25f);
    quad(v + 18, .125f, .125f);
    for (uint32_t i = 0; i < GRID; ++i) {
        float x = (float)(i % 6) / 3 - 1, y = (float)(i / 6) / 2 - 1;
        float z = ((float)(i * 7 % 5) - 2) / 16;
        v[24 + 3 * i] = corner(x, y + .9f, z);
        v[25 + 3 * i] = corner(x + .7f, y + .8f, z);
        v[26 + 3 * i] = corner(x + .1f, y, i & 1 ? z : -z);
    }
}

// Either a new copy of the whole buffer or an ordered update of it.
static int update(ID3D11Buffer *const pair[2], const void *data, uint32_t size, uint32_t how) {
    if (how) {
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(pair[1]), 0, NULL, data, 0, 0);
        return 1;
    }
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(pair[0]), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
        return 0;
    copy(map.pData, data, size);
    ID3D11DeviceContext_Unmap(ctx, RES(pair[0]), 0);
    return 1;
}

typedef struct {
    uint32_t func, write; // Without a function the depth is off.
    uint32_t read_mask, write_mask, ref;
    D3D11_DEPTH_STENCILOP_DESC faces[2];
} Test;

static int use_test(const Test *t, int apart) {
    D3D11_DEPTH_STENCIL_DESC desc = {.DepthEnable = t->func != 0, .DepthFunc = t->func ? t->func : D3D11_COMPARISON_ALWAYS, .DepthWriteMask = t->write,
        .StencilEnable = TRUE, .StencilReadMask = t->read_mask, .StencilWriteMask = t->write_mask,
        .FrontFace = t->faces[0], .BackFace = t->faces[1]};
    if (apart) {
        D3D11_DEPTH_STENCILOP_DESC *faces[] = {&desc.FrontFace, &desc.BackFace};
        int keeps = 1;
        for (int i = 0; i < 2; ++i)
            keeps &= faces[i]->StencilFailOp == D3D11_STENCIL_OP_KEEP &&
                     faces[i]->StencilDepthFailOp == D3D11_STENCIL_OP_KEEP &&
                     faces[i]->StencilPassOp == D3D11_STENCIL_OP_KEEP;
        for (int i = 0; i < 2; ++i) {
            if (keeps)
                faces[i]->StencilPassOp = D3D11_STENCIL_OP_REPLACE;
            // Every test compares the spare bit too, and it is zero on both sides.
            if (faces[i]->StencilFunc == D3D11_COMPARISON_ALWAYS) {
                faces[i]->StencilFunc = D3D11_COMPARISON_EQUAL;
                desc.StencilReadMask = 0;
            }
        }
        desc.StencilReadMask |= SPARE;
        desc.StencilWriteMask = (keeps ? 0 : desc.StencilWriteMask) | SPARE;
    }
    ID3D11DepthStencilState *made;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &desc, &made)))
        return 0;
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, made, t->ref);
    ID3D11DepthStencilState_Release(made);
    return 1;
}

// Either both faces always pass or both test, so one mask can stand for both.
static void random_test(Test *t) {
    static const uint8_t ops[] = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_ZERO,
                                  D3D11_STENCIL_OP_REPLACE, D3D11_STENCIL_OP_REPLACE,
                                  D3D11_STENCIL_OP_INCR_SAT, D3D11_STENCIL_OP_DECR_SAT};
    static const uint8_t masks[] = {0, 15, 48, 63};
    uint32_t always = next(2), same = next(2);
    for (int i = 0; i < 2; ++i)
        t->faces[i] = (D3D11_DEPTH_STENCILOP_DESC){ops[next(COUNT(ops))], ops[next(COUNT(ops))],
                                                   ops[next(COUNT(ops))], always ? 8 : 1 + next(7)};
    if (same)
        t->faces[1] = t->faces[0];
    t->read_mask = masks[next(4)];
    t->write_mask = masks[next(4)];
    t->ref = next(64);
}

// Shows the depth: every plane in front of it leaves one step of gray.
static int show(void) {
    const FLOAT black[4] = {0};
    const D3D11_DEPTH_STENCILOP_DESC keep = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
                                             D3D11_STENCIL_OP_KEEP, D3D11_COMPARISON_ALWAYS};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[2], black);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &views[2], dsv);
    Test show = {D3D11_COMPARISON_LESS, 0, 0, 0, 0, {keep, keep}};
    if (!use_test(&show, 0))
        return 1;
    ID3D11DeviceContext_OMSetBlendState(ctx, blends[ADD], black, ~0u);
    ID3D11DeviceContext_RSSetState(ctx, rasters[0]);
    D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
    UINT stride = sizeof(Vertex), zero = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &statics, &stride, &zero);
    ID3D11DeviceContext_PSSetShader(ctx, pixel[FLAT], NULL, 0);
    ID3D11DeviceContext_VSSetShader(ctx, vertex[0], NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &places[0]);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[0]);
    Look step = {.color = {1 / 51.f, 1 / 51.f, 1 / 51.f, 1 / 51.f}};
    if (!update(looks, &step, sizeof(step), 0))
        return 1;
    for (uint32_t i = 0; i < 48; ++i) {
        Place place = {{1, 1, 1, 1}, {0, 0, (i + .5f) / 48, 0}};
        if (!update(places, &place, sizeof(place), 0))
            return 1;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    // And one step for each bit of the stencil.
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[3], black);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &views[3], dsv);
    show.func = D3D11_COMPARISON_ALWAYS;
    show.faces[0].StencilFunc = show.faces[1].StencilFunc = D3D11_COMPARISON_EQUAL;
    show.ref = 255;
    for (uint32_t i = 0; i < 8; ++i) {
        float weight = (1 << i) / 255.f;
        Look bit = {.color = {weight, weight, weight, weight}};
        show.read_mask = 1 << i;
        if (!update(looks, &bit, sizeof(bit), 0) || !use_test(&show, 0))
            return 1;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    return 0;
}

static int scene(uint32_t seed, int apart) {
    state = seed * 2654435761u + 1;
    // Both halves start from the same buffers.
    static const Look plain_look = {{1, 1, 1, 1}, {1, .5f, .5f, .5f}, {.25f, .25f, .25f, .25f}};
    Vertex moved[DYNAMIC];
    ID3D11Buffer *own[] = {dynamics, NULL};
    quad(moved, 0, 0);
    quad(moved + 6, 0, 0);
    if (!update(looks, &plain_look, sizeof(plain_look), 0) || !update(own, moved, sizeof(moved), 0))
        return 1;
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[0]);
    const FLOAT back[] = {.125f, .25f, .5f, .75f};
    int greater = next(3) == 0, pair = next(3) == 0, clean = next(3) == 0;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[0], back);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[1], back);
    // Without stencil, marking what is drawn, marking where a test passes, or anything.
    uint32_t style = next(4);
    // The later scenes always mark, with draws among the others that keep their
    // own order. Half of them have strict draws and mark hidden pixels too, and
    // the other half have draws with a depth of their own that may tie.
    int bare = seed >= BARE, marked = seed >= MARKED && !bare, hidden = marked && seed & 1;
    if (marked)
        style = 1 + next(2);
    uint32_t usual = next(4) ? SOLID : RED_GREEN;
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL,
                                              greater ? 0 : 1, style ? next(64) : 0);
    const D3D11_DEPTH_STENCILOP_DESC keep = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
                                             D3D11_STENCIL_OP_KEEP, D3D11_COMPARISON_ALWAYS};
    uint32_t guard = 1 + next(7);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, pair ? 2 : 1, views, dsv);
    ID3D11Buffer *vb = statics;
    UINT stride = sizeof(Vertex), zero = 0;
    for (uint32_t i = 0; i < DRAWS; ++i) {
        // Most draws are what a renderer sends for its opaque geometry.
        uint32_t plain = clean || next(10) < 6;
        uint32_t func = greater ? D3D11_COMPARISON_GREATER_EQUAL : D3D11_COMPARISON_LESS_EQUAL;
        uint32_t write = 1, blend = usual, shader = pair ? PAIR + next(2) : SHADED + next(6);
        int depthless = 0;
        if (!plain) {
            uint32_t kind = next(8);
            shader = next(SHADERS);
            if (kind < 3) {
                write = 0;
                blend = next(BLENDS);
                func = 1 + next(8);
                depthless = next(6) == 0;
            } else if (kind < 5) {
                func = greater ? D3D11_COMPARISON_GREATER : D3D11_COMPARISON_LESS;
            } else if (kind < 7) {
                blend = next(BLENDS);
            } else {
                func = 1 + next(8);
            }
        }
        // The last scenes lay down some depth, often with nowhere to put a color,
        // and go on with draws that see it.
        if (bare && next(8) < (i < DRAWS / 2 ? 7 : 1))
            blend = NOTHING;
        if (marked && plain && next(4) == 0) {
            if (hidden)
                func = greater ? D3D11_COMPARISON_GREATER : D3D11_COMPARISON_LESS;
            else if (!pair)
                shader = DEPTH;
        }
        Test test = {depthless ? 0 : func, write, 63, 63, 0, {keep, keep}};
        if (style == 3 ? next(3) == 0 : style && !plain && next(4) == 0) {
            random_test(&test);
        } else if (style) {
            test.faces[0].StencilPassOp = D3D11_STENCIL_OP_REPLACE;
            test.ref = next(4) * 5;
            if (style == 2) {
                // The bits of the test are not the ones that change.
                test.faces[0].StencilFunc = guard;
                test.faces[0].StencilDepthFailOp = next(3) || marked ? D3D11_STENCIL_OP_KEEP : D3D11_STENCIL_OP_INCR_SAT;
                test.read_mask = 48;
                test.write_mask = 15;
                test.ref += 16 * next(4);
            }
            if (hidden && next(4) == 0)
                test.faces[0].StencilDepthFailOp = D3D11_STENCIL_OP_ZERO;
            test.faces[1] = test.faces[0];
        }
        if (!clean && next(24) == 0)
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)stamp);
        if (!clean && next(32) == 0)
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, .5f, 0);
        if (!clean && next(32) == 0)
            ID3D11DeviceContext_ClearRenderTargetView(ctx, views[next(1 + pair)], back);
        // Few distinct depths, so many fragments tie.
        uint32_t how = next(2);
        Place place = {{.25f + .25f * next(4), .25f + .25f * next(4), 1, 1},
                       {.25f * next(4) - .5f, .25f * next(4) - .5f, .25f + .0625f * next(9), 0}};
        if (!update(places, &place, sizeof(place), how))
            return 1;
        ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &places[how]);
        // Constants sometimes stay as the previous draw left them.
        how = next(3);
        if (how < 2) {
            Look look = {{.125f * next(8), .125f * next(8), .125f * next(8), .125f * next(8)},
                         {1, .5f, .25f + .0625f * next(9), .125f * next(8)},
                         {.0625f * next(8), .0625f * next(8), .0625f * next(8), .0625f}};
            if (!update(looks, &look, sizeof(look), how))
                return 1;
            ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[how]);
        }
        if (next(6) == 0) {
            float z = .0625f * next(4);
            quad(moved, z, 0);
            quad(moved + 6, 0, z);
            if (!update(own, moved, sizeof(moved), 0))
                return 1;
        }
        vb = next(4) ? statics : dynamics;
        ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &zero);
        ID3D11DeviceContext_PSSetShader(ctx, pixel[shader], NULL, 0);
        if (!use_test(&test, apart))
            return 1;
        const FLOAT factors[] = {.5f, .25f, .75f, .125f * next(8)};
        ID3D11RenderTargetView *const *targets = views;
        uint32_t bound = pair ? 2 : 1;
        if (blend == NOTHING) {
            bound = next(2) ? 0 : bound;
            if (apart)
                bound = 1, blend = SOLID, targets = &views[TARGETS];
        }
        ID3D11DeviceContext_OMSetRenderTargets(ctx, bound, targets, dsv);
        ID3D11DeviceContext_OMSetBlendState(ctx, blends[blend], factors, ~0u);
        ID3D11DeviceContext_RSSetState(ctx, rasters[next(4)]);
        D3D11_RECT rect = {next(32), next(32), SIDE - next(32), SIDE - next(32)};
        ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &rect);
        D3D11_VIEWPORT port = {next(3) * 8, next(3) * 8, SIDE - 16, SIDE - 16, 0, 1};
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
        if (vb == dynamics) {
            ID3D11DeviceContext_Draw(ctx, 6 + 6 * next(2), 0);
        } else {
            uint32_t mesh = next(5), first = mesh < 4 ? 6 * mesh : 24;
            uint32_t count = mesh < 4 ? 6 * (1 + next(4 - mesh)) : 3 * (1 + next(GRID));
            switch (next(3)) {
            case 0: ID3D11DeviceContext_Draw(ctx, count, first); break;
            case 1: ID3D11DeviceContext_DrawIndexed(ctx, count, 0, first); break;
            default: ID3D11DeviceContext_DrawInstanced(ctx, count, 2, first, 0);
            }
        }
    }
    return show();
}

typedef struct {
    Place place;
    Look look;
    D3D11_VIEWPORT port;
    D3D11_RECT rect;
    uint32_t raster, how, mesh, first, count, instances, moving, sways, shader, twin, func, blend, ref, repeats, counts;
} Item;

static Item items[ITEMS];
static int mixed; // Some draws of this scene are not the same in both passes.
static int moves, sway; // Many of its meshes do.

static void random_item(Item *t, int greater, uint32_t usual, int any) {
    // The translator does not follow the discards of the last two.
    static const uint8_t shaders[] = {SHADED, CUT, CUT, CUT, DOT, FLAT, WALK, TWICE, LATE};
    enum { FOLLOWED = 7 };
    *t = (Item){.place = {{.25f + .25f * next(4), .25f + .25f * next(4), 1, 1},
                          {.25f * next(4) - .5f, .25f * next(4) - .5f, .25f + .0625f * next(9), 0}},
                .look = {{.125f * next(8), .125f * next(8), .125f * next(8), .125f * next(8)},
                         {1, .5f, .25f + .0625f * next(9), .125f * next(8)},
                         {.0625f * next(8), .0625f * next(8), .0625f * next(8), .0625f}},
                .port = {next(3) * 8, next(3) * 8, SIDE - 16, SIDE - 16, 0, 1},
                .rect = {next(32), next(32), SIDE - next(32), SIDE - next(32)}};
    t->raster = next(4);
    t->how = next(2);
    t->moving = next(moves ? 2 : 5) == 0 ? 1 + next(2) : 0;
    t->mesh = next(3);
    uint32_t mesh = next(5);
    t->first = t->moving ? 0 : mesh < 4 ? 6 * mesh : 24;
    t->count = t->moving ? 6 + 6 * next(2) : mesh < 4 ? 6 * (1 + next(4 - mesh)) : 3 * (1 + next(GRID));
    t->instances = 1 + next(2);
    // Few states with this one, since a device holds a limited number of pipelines.
    uint32_t sways = next(sway ? 2 : 5) == 0;
    // The first pass sometimes decides the same discards with another shader.
    t->shader = shaders[next(any ? COUNT(shaders) : FOLLOWED)];
    static const uint8_t twins[] = {CUT, CUT_PAIR, CHOICE, CHOICE};
    t->twin = t->shader == CUT ? twins[next(4)] : t->shader;
    if (sways)
        t->sways = 1, t->raster = 0, t->shader = t->twin = CUT;
    if (t->twin == CHOICE) {
        // This constant decides whether the two do the same.
        if (!mixed || next(4))
            t->look.color[3] = 0;
        if (next(2))
            t->shader = CHOICE, t->twin = CUT;
    }
    t->func = greater ? D3D11_COMPARISON_GREATER_EQUAL : D3D11_COMPARISON_LESS_EQUAL;
    t->blend = usual;
    t->ref = next(4) * 5;
    t->repeats = 1;
}

static int draw_item(const Item *t, int first, int marks, int apart) {
    const D3D11_DEPTH_STENCILOP_DESC keep = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
                                             D3D11_STENCIL_OP_KEEP, D3D11_COMPARISON_ALWAYS};
    Test test = {t->func, t->blend != OVER, 63, 63, t->ref, {keep, keep}};
    if (marks && !first)
        test.faces[0].StencilPassOp = test.faces[1].StencilPassOp =
            t->counts ? D3D11_STENCIL_OP_INCR_SAT : D3D11_STENCIL_OP_REPLACE;
    if (!use_test(&test, apart) || !update(places, &t->place, sizeof(t->place), t->how) ||
        !update(looks, &t->look, sizeof(t->look), t->how))
        return 0;
    const FLOAT none[4] = {0};
    UINT stride = sizeof(Vertex), zero = 0;
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &places[t->how]);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[t->how]);
    ID3D11Buffer *meshes[] = {statics, dynamics, shared};
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &meshes[t->moving], &stride, &zero);
    ID3D11DeviceContext_VSSetShader(ctx, vertex[t->sways], NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel[first ? t->twin : t->shader], NULL, 0);
    ID3D11DeviceContext_OMSetBlendState(ctx, blends[first ? NOTHING : t->blend], none, ~0u);
    ID3D11DeviceContext_RSSetState(ctx, rasters[t->raster]);
    ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &t->rect);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &t->port);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, t->moving ? moving_indices : indices, DXGI_FORMAT_R16_UINT, 0);
    if (t->mesh == 0)
        ID3D11DeviceContext_DrawIndexed(ctx, t->count, 0, t->first);
    else if (t->mesh == 1)
        ID3D11DeviceContext_DrawInstanced(ctx, t->count, t->instances, t->first, 0);
    else
        ID3D11DeviceContext_Draw(ctx, t->count, t->first);
    return 1;
}

enum { TRAP_NONE = 6, TRAP_EXTRA = TRAP_NONE, TRAP_VALUE, TRAP_TEXTURE, TRAP_DEPTH, TRAP_VERTICES, TRAP_MISSING,
       TRAP_CLEAR, TRAP_VALUE_BACK, TRAP_RECT, TRAP_INDICES, TRAP_CHOICE, TRAPS };

// The meshes that move, in a new place each time. `other` leaves nothing of them,
// from the same vertices.
static int write_moving(const Vertex *moved, int other, int all) {
    ID3D11Buffer *own[] = {dynamics, NULL}, *order[] = {moving_indices, NULL};
    uint16_t values[DYNAMIC];
    for (uint32_t i = 0; i < DYNAMIC; ++i)
        values[i] = (uint16_t)(other ? i / 6 * 6 + (i % 3 == 2 ? 5 : 0) : i);
    if (all)
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(shared), 0, NULL, moved, 0, 0);
    return update(own, moved, DYNAMIC * sizeof(*moved), 0) && update(order, values, sizeof(values), 0);
}

static int seeded_scene(uint32_t seed, int apart) {
    state = seed * 2654435761u + 1;
    int greater = next(3) == 0, marks = next(2), backwards = next(2), color = next(2), clean = seed <= MANY, any = next(8) == 0, counts = !clean && next(4) == 0;
    uint32_t usual = next(4) ? SOLID : RED_GREEN, trap = clean ? 0 : next(TRAPS);
    uint32_t n = clean ? ITEMS - next(16) : 8 + next(DRAWS - 8);
    mixed = next(4) == 0;
    moves = trap == TRAP_VERTICES || trap == TRAP_INDICES;
    sway = trap == TRAP_TEXTURE;
    Vertex moved[DYNAMIC];
    quad(moved, 0, .125f);
    quad(moved + 6, .125f, 0);
    if (!write_moving(moved, 0, 1))
        return 1;
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(texture), 0, NULL, texels, 32 * 4, 0);
    for (uint32_t i = 0; i < n; ++i) {
        Item *t = &items[i];
        random_item(t, greater, usual, any);
        if (next(5) == 0)
            t->repeats = 0;
        if (!clean && next(8) == 0)
            t->func = greater ? D3D11_COMPARISON_GREATER : D3D11_COMPARISON_LESS, t->repeats &= next(4) == 0;
        if (trap == TRAP_RECT)
            t->raster = 2;
        if (trap == TRAP_CHOICE && (t->shader == CHOICE || t->twin == CHOICE))
            t->shader = t->twin = CHOICE, t->look.color[3] = 0;
        t->counts = counts && next(6) == 0;
        if (!clean && next(10) == 0)
            t->blend = OVER, t->repeats = 0;
    }
    const FLOAT back[] = {.125f, .25f, .5f, .75f};
    float empty = greater ? 0 : 1;
    ID3D11DeviceContext_ClearDepthStencilView(ctx, first_dsv, D3D11_CLEAR_DEPTH, trap == TRAP_CLEAR ? .5f : empty, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, color, &views[TARGETS], first_dsv);
    for (uint32_t i = 0; i < n; ++i) {
        const Item *t = &items[backwards ? n - 1 - i : i];
        if (t->repeats && !draw_item(t, 1, 0, 0))
            return 1;
    }
    uint32_t which = next(n);
    Item other;
    random_item(&other, greater, usual, 0);
    if (trap == TRAP_EXTRA && !draw_item(&other, 1, 0, 0))
        return 1;
    if (trap == TRAP_TEXTURE)
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(texture), 0, NULL, others, 32 * 4, 0);
    if (trap == TRAP_DEPTH) {
        // Another pass goes over the first depth.
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, first_dsv);
        if (!draw_item(&other, 1, 0, 0))
            return 1;
    }
    // A program that batches its meshes writes the same again for each pass.
    int again = next(2);
    if (trap == TRAP_VERTICES)
        for (uint32_t i = 0; i < DYNAMIC; ++i)
            moved[i].x *= .5f, moved[i].y *= .5f;
    if ((again || trap == TRAP_VERTICES || trap == TRAP_INDICES) && !write_moving(moved, trap == TRAP_INDICES, trap == TRAP_VERTICES && next(2)))
        return 1;
    if (trap == TRAP_RECT)
        for (uint32_t i = 0; i < n; ++i)
            items[i].rect.left += 8;
    if (trap == TRAP_CHOICE)
        for (uint32_t i = 0; i < n; ++i)
            items[i].look.color[3] = .5f;
    if (trap == TRAP_VALUE)
        items[which].place.offset[2] += .0625f;
    if (trap == TRAP_VALUE_BACK)
        items[which].look.params[2] += .25f;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[0], back);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[1], back);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, empty, next(64));
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, views, dsv);
    for (uint32_t i = 0; i < n; ++i) {
        if (trap == TRAP_MISSING && i == which)
            continue;
        if (!draw_item(&items[i], 0, marks, apart))
            return 1;
    }
    return show();
}

static uint64_t compare(int first, uint32_t round) {
    for (uint32_t t = 0; t < TARGETS; ++t) {
        D3D11_MAPPED_SUBRESOURCE map;
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(colors[t]));
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 20;
        uint64_t error = 0;
        for (uint32_t y = 0; y < SIDE; ++y)
            for (uint32_t x = 0; x < SIDE; ++x) {
                uint32_t value = ((uint32_t *)((uint8_t *)map.pData + y * map.RowPitch))[x];
                uint32_t *known = &reference[(t * SIDE + y) * SIDE + x];
                if (first)
                    *known = value;
                else if (!error && *known != value)
                    error = 0xeeull << 56 | (uint64_t)t << 48 | (uint64_t)round << 32 | y << 16 | x;
            }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
        if (error)
            return error;
    }
    return 0;
}

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, int moving, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind,
        .Usage = moving ? D3D11_USAGE_DYNAMIC : D3D11_USAGE_DEFAULT,
        .CPUAccessFlags = moving ? D3D11_CPU_ACCESS_WRITE : 0,
        .MiscFlags = bind & D3D11_BIND_SHADER_RESOURCE ? D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS : 0};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, &init, out));
}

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
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    for (uint32_t i = 0; i <= TARGETS; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &colors[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(colors[i]), NULL, &views[i])))
            return 2;
    ID3D11Texture2D *depth, *first_depth;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 3;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    desc.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    D3D11_DEPTH_STENCIL_VIEW_DESC view = {
        .Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT, .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &dsv)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &first_depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(first_depth), &view, &first_dsv)))
        return 4;
    state = 77;
    for (uint32_t i = 0; i < COUNT(texels); ++i)
        texels[i] = next(1 << 24) | next(256) << 24;
    for (uint32_t i = 0; i < COUNT(texels); ++i)
        others[i] = next(1 << 24) | next(256) << 24;
    desc.Width = desc.Height = 32;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = texels, .SysMemPitch = 32 * 4};
    ID3D11ShaderResourceView *srv;
    D3D11_SAMPLER_DESC smooth = {.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        .AddressU = D3D11_TEXTURE_ADDRESS_WRAP, .AddressV = D3D11_TEXTURE_ADDRESS_WRAP,
        .AddressW = D3D11_TEXTURE_ADDRESS_WRAP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    ID3D11SamplerState *sampler;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &data, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(texture), NULL, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &smooth, &sampler)))
        return 5;

    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    const struct { const void *code; SIZE_T size; } codes[SHADERS] = {
        [FLAT] = {prime_flat_ps, sizeof(prime_flat_ps)}, [SHADED] = {prime_long_ps, sizeof(prime_long_ps)},
        [CUT] = {prime_cut_ps, sizeof(prime_cut_ps)}, [WALK] = {prime_walk_ps, sizeof(prime_walk_ps)},
        [LATE] = {prime_late_ps, sizeof(prime_late_ps)}, [DOT] = {prime_dot_ps, sizeof(prime_dot_ps)},
        [TWICE] = {prime_twice_ps, sizeof(prime_twice_ps)}, [DEPTH] = {prime_depth_ps, sizeof(prime_depth_ps)},
        [PAIR] = {prime_pair_ps, sizeof(prime_pair_ps)},
        [CUT_PAIR] = {prime_cut_pair_ps, sizeof(prime_cut_pair_ps)},
        [CHOICE] = {prime_choice_ps, sizeof(prime_choice_ps)}};
    ID3D11InputLayout *layout;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, prime_vs, sizeof(prime_vs), NULL, &vertex[0])) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, prime_sway_vs, sizeof(prime_sway_vs), NULL, &vertex[1])) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, prime_vs, sizeof(prime_vs), &layout)))
        return 6;
    for (uint32_t i = 0; i < SHADERS; ++i)
        if (FAILED(ID3D11Device_CreatePixelShader(dev, codes[i].code, codes[i].size, NULL, &pixel[i])))
            return 0x700 + i;
    for (uint32_t i = 0; i < BLENDS; ++i) {
        D3D11_RENDER_TARGET_BLEND_DESC target = {
            .BlendEnable = i == OVER || i == ADD, .SrcBlend = i == ADD ? D3D11_BLEND_ONE : D3D11_BLEND_SRC_ALPHA,
            .DestBlend = i == ADD ? D3D11_BLEND_ONE : D3D11_BLEND_INV_SRC_ALPHA, .BlendOp = D3D11_BLEND_OP_ADD,
            .SrcBlendAlpha = D3D11_BLEND_ONE, .DestBlendAlpha = i == ADD ? D3D11_BLEND_ONE : D3D11_BLEND_ZERO,
            .BlendOpAlpha = D3D11_BLEND_OP_ADD,
            .RenderTargetWriteMask = i == RED_GREEN ? 3 : i == NOTHING ? 0 : 15};
        D3D11_BLEND_DESC blend = {.RenderTarget = {target}};
        if (FAILED(ID3D11Device_CreateBlendState(dev, &blend, &blends[i])))
            return 9;
    }
    for (uint32_t i = 0; i < 4; ++i) {
        D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID,
            .CullMode = i == 1 ? D3D11_CULL_BACK : D3D11_CULL_NONE, .DepthClipEnable = TRUE,
            .ScissorEnable = i == 2, .DepthBias = i == 3 ? 64 : 0, .SlopeScaledDepthBias = i == 3};
        if (FAILED(ID3D11Device_CreateRasterizerState(dev, &raster, &rasters[i])))
            return 10;
    }
    static Vertex vertices[VERTICES];
    static uint16_t order[VERTICES];
    fill(vertices);
    for (uint32_t i = 0; i < VERTICES; ++i)
        order[i] = i / 3 * 3 + (i + 1) % 3;
    static const Look look = {{1, 1, 1, 1}, {1, .5f, .5f, .5f}, {.25f, .25f, .25f, .25f}};
    if (!buffer(&statics, sizeof(vertices), D3D11_BIND_VERTEX_BUFFER, 0, vertices) ||
        !buffer(&dynamics, DYNAMIC * sizeof(Vertex), D3D11_BIND_VERTEX_BUFFER, 1, vertices) ||
        !buffer(&shared, DYNAMIC * sizeof(Vertex), D3D11_BIND_VERTEX_BUFFER | D3D11_BIND_SHADER_RESOURCE, 0, vertices) ||
        !buffer(&indices, sizeof(order), D3D11_BIND_INDEX_BUFFER, 0, order) ||
        !buffer(&moving_indices, DYNAMIC * sizeof(*order), D3D11_BIND_INDEX_BUFFER, 1, order))
        return 11;
    for (int i = 0; i < 2; ++i)
        if (!buffer(&places[i], sizeof(Place), D3D11_BIND_CONSTANT_BUFFER, !i, &look) ||
            !buffer(&looks[i], sizeof(Look), D3D11_BIND_CONSTANT_BUFFER, !i, &look))
            return 12;
    D3D11_QUERY_DESC query = {D3D11_QUERY_TIMESTAMP_DISJOINT, 0};
    if (FAILED(ID3D11Device_CreateQuery(dev, &query, &disjoint)))
        return 13;
    query.Query = D3D11_QUERY_TIMESTAMP;
    if (FAILED(ID3D11Device_CreateQuery(dev, &query, &stamp)))
        return 13;

    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, indices, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_VSSetShader(ctx, vertex[0], NULL, 0);
    ID3D11DeviceContext_VSSetShaderResources(ctx, 3, 1, &srv);
    ID3D11DeviceContext_VSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks[0]);
#ifdef HASH
    uint64_t hash = 14695981039346656037u;
#endif
    for (uint32_t i = 0; i < SCENES; ++i) {
        for (int apart = 1; apart >= 0; --apart) {
            // A long pass that repeats another one is expected to do so again. What
            // it needs for the draws that do not repeat is only there the second time.
            for (int round = 0; round < (apart ? 1 : i < MANY ? 3 : i < SEEDED ? 1 : 2); ++round)
                if (i >= MANY && i < SEEDED ? scene(i + 1, apart) : seeded_scene(i + 1, apart))
                    return 14;
            uint64_t error = compare(apart, i);
            if (error)
                return error;
        }
#ifdef HASH
        for (uint32_t j = 0; j < TARGETS * SIDE * SIDE; ++j)
            hash = (hash ^ reference[j]) * 1099511628211u;
#endif
        ID3D11Texture2D *back;
        ID3D11RenderTargetView *shown;
        const FLOAT blue[] = {0, 0, 1, 1};
        if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &shown)))
            return 16;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, shown, blue);
        ID3D11RenderTargetView_Release(shown);
        ID3D11Texture2D_Release(back);
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 15;
    }
#ifdef HASH
    return hash >> 1;
#endif
    return 0x5052494d;
}
