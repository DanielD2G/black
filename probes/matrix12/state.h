// Pipeline states, one at a time, over one picture: a board of 3 x 3 squares of 5 pixels, where the pixels that are left over
// stay as they were. The depth of the squares goes by column: before, at and behind the one that is there. The stencil that is
// there goes by square, so that both ends of its range and every comparison occur. pixel_of() works out what Direct3D
// leaves. The numbers are short binary fractions: a target of floats holds every result as it is.

enum { SIDE = 16, SQUARE = 5, BOARD = 15, SPOTS = 6 * 9, PIXELS = SIDE * SIDE };
enum { PAINTED = 5, DEPTHS = 6, FLAT = 7 };         // Images behind those of the targets. FLAT has the depth without a bias.
static const Value source = {.f = {.375f, .25f, 1, .25f}}, ground_color = {.f = {.25f, .5f, .75f, .875f}};
static const Value source_bits = {.u = {0x5a, 0x3c, 0x99, 0x66}}, ground_bits = {.u = {0x35, 0x53, 0x0f, 0xf0}};
static const float blend_constant[4] = {.5f, .25f, .125f, .75f};
// Depths before, at and behind the one that is there. For 16 and 24 bits they are numbers that both formats have, so that
// a clear and a draw which round in different ways still agree.
static const float *depths_of(const Cell *c) {
    static const float binary[3] = {.125f, .25f, .375f}, fifteenths[3] = {2 / 15.f, 3 / 15.f, 4 / 15.f};
    static const float outside[2][3] = {{-.25f, .25f, 1.25f}, {-.25f, 3 / 15.f, 1.25f}};
    const int normalized = formats[c->ds].part[0].kind == UNORM;
    return c->outside ? outside[normalized] : normalized ? fifteenths : binary;
}
static const BYTE stencils[9] = {0, 0, 0x59, 0x5a, 0x59, 0x5a, 0xff, 0x5b, 0xff};
enum { REST = 0x5a };                               // The stencil beside the board

// The program turns the depths of `gbuffer` around, so it starts from another one to have all three cases.
static float ground_depth(const Cell *c) { return c->ps == W_gbuffer ? .75f : depths_of(c)[1]; }
static UINT ground_stencil(UINT x, UINT y) { return x < BOARD && y < BOARD ? stencils[x / SQUARE + y / SQUARE * 3] : REST; }

// ---- What Direct3D says

typedef struct { Value color[8]; float depth; UINT stencil, hits; } Pixel;

static int passes(UINT func, UINT a, UINT b) { return (func - 1) >> (a < b ? 0 : a == b ? 1 : 2) & 1; }
static UINT stencil_after(UINT op, UINT old, UINT ref) {
    switch (op) {
    case D3D12_STENCIL_OP_ZERO: return 0;
    case D3D12_STENCIL_OP_REPLACE: return ref;
    case D3D12_STENCIL_OP_INCR_SAT: return old == 255 ? 255 : old + 1;
    case D3D12_STENCIL_OP_DECR_SAT: return old ? old - 1 : 0;
    case D3D12_STENCIL_OP_INVERT: return old ^ 255;
    case D3D12_STENCIL_OP_INCR: return (old + 1) & 255;
    case D3D12_STENCIL_OP_DECR: return (old - 1) & 255;
    }
    return old;
}
static float factor_of(UINT factor, UINT n, const Value *s, const Value *second, const Value *d) {
    switch (factor) {
    case D3D12_BLEND_ONE: return 1;
    case D3D12_BLEND_SRC_COLOR: return s->f[n];
    case D3D12_BLEND_INV_SRC_COLOR: return 1 - s->f[n];
    case D3D12_BLEND_SRC_ALPHA: return s->f[3];
    case D3D12_BLEND_INV_SRC_ALPHA: return 1 - s->f[3];
    case D3D12_BLEND_DEST_ALPHA: return d->f[3];
    case D3D12_BLEND_INV_DEST_ALPHA: return 1 - d->f[3];
    case D3D12_BLEND_DEST_COLOR: return d->f[n];
    case D3D12_BLEND_INV_DEST_COLOR: return 1 - d->f[n];
    case D3D12_BLEND_SRC_ALPHA_SAT: return n == 3 ? 1 : s->f[3] < 1 - d->f[3] ? s->f[3] : 1 - d->f[3];
    case D3D12_BLEND_BLEND_FACTOR: return blend_constant[n];
    case D3D12_BLEND_INV_BLEND_FACTOR: return 1 - blend_constant[n];
    case D3D12_BLEND_SRC1_COLOR: return second->f[n];
    case D3D12_BLEND_INV_SRC1_COLOR: return 1 - second->f[n];
    case D3D12_BLEND_SRC1_ALPHA: return second->f[3];
    case D3D12_BLEND_INV_SRC1_ALPHA: return 1 - second->f[3];
    }
    return 0;
}
static float mixed(UINT op, float s, float d, float by_s, float by_d) {
    switch (op) {
    case D3D12_BLEND_OP_SUBTRACT: return s * by_s - d * by_d;
    case D3D12_BLEND_OP_REV_SUBTRACT: return d * by_d - s * by_s;
    case D3D12_BLEND_OP_MIN: return s < d ? s : d;  // These two know no factors.
    case D3D12_BLEND_OP_MAX: return s > d ? s : d;
    }
    return s * by_s + d * by_d;
}
static Value turned(const Value *v, UINT by) {
    return (Value){{v->u[by & 3], v->u[(1 + by) & 3], v->u[(2 + by) & 3], v->u[(3 + by) & 3]}};
}
static Value ground_of(const Cell *c, UINT target) {
    Value value = integer(formats + c->rt[target]) ? ground_bits : ground_color;
    if (c->dest)
        value.f[3] = (float)c->dest / 16;
    return value;
}
// What the program gives to a target, and what the blender makes of it.
static Value color_after(const Cell *c, UINT target) {
    const UINT b = c->ind ? target : 0;
    const Value old = ground_of(c, target), second = turned(&source, 1);
    Value s = c->ps == W_plain_u ? source_bits : c->ps == W_gbuffer ? turned(&source, target) : source, out = old;
    for (UINT n = 0; c->ps == W_eight && n < 4; ++n)
        s.f[n] += (float)target / 16;
    for (UINT n = 0; n < 4; ++n) {
        if (!(c->mask[b] >> n & 1))
            continue;
        out.u[n] = s.u[n];
        if (c->logic)                               // Exclusive or, the only one in the list.
            out.u[n] = s.u[n] ^ old.u[n];
        else if (c->blend[b])
            out.f[n] = mixed(n < 3 ? c->op[b] : c->opa[b], s.f[n], old.f[n],
                             factor_of(n < 3 ? c->src[b] : c->srca[b], n, &s, &second, &old),
                             factor_of(n < 3 ? c->dst[b] : c->dsta[b], n, &s, &second, &old));
    }
    return out;
}

// The part of the target that is left by viewports and scissors.
static D3D12_RECT open_area(const Cell *c) {
    switch (c->port) {
    case W_offset_viewport: return (D3D12_RECT){3, 2, 11, 10};
    case W_small_scissor: return (D3D12_RECT){4, 4, 9, 7};
    case W_empty_scissor: return (D3D12_RECT){4, 4, 4, 4};
    }
    return (D3D12_RECT){0, 0, SIDE, SIDE};
}
static float slope_at(float x) { return .25f + x / 128; }
// Whether a triangle has the middle of this pixel, with its depth and its side.
static int covers(const Cell *c, UINT x, UINT y, float *z, int *back) {
    *back = 0;
    *z = depths_of(c)[1];
    if (c->shape == W_full) {
        const D3D12_RECT r = open_area(c);
        if (c->port == W_reversed_range)
            *z = 1 - *z;
        return x >= (UINT)r.left && x < (UINT)r.right && y >= (UINT)r.top && y < (UINT)r.bottom;
    }
    if (c->shape == W_slope) {
        *z = slope_at((float)x + .5f);
        return 1;
    }
    if (x >= BOARD || y >= BOARD || (c->shape == W_clipped && (x >= 8 || y >= 12)))
        return 0;
    *z = depths_of(c)[x / SQUARE];
    *back = c->flip && y / SQUARE == 1;
    return 1;
}
static int is_cut_out(const Cell *c, UINT x, UINT y) {
    return c->ps == W_hole ? (x ^ y) & 1 : c->ps == W_gbuffer && x % 4 == 3;
}
static void pixel_of(const Cell *c, UINT x, UINT y, Pixel *p) {
    const Format *f = formats + c->ds;
    float z;
    int back;
    for (UINT i = 0; i < c->n; ++i)
        p->color[i] = ground_of(c, i);
    p->depth = ground_depth(c), p->stencil = ground_stencil(x, y), p->hits = 0;
    if (!covers(c, x, y, &z, &back))
        return;
    const int front = back == !!c->ccw;             // Clockwise is the front, unless the state says otherwise.
    if ((c->cull == D3D12_CULL_MODE_FRONT && front) || (c->cull == D3D12_CULL_MODE_BACK && !front) ||
        (c->clip && (z < 0 || z > 1)) || is_cut_out(c, x, y))
        return;
    z = z < 0 ? 0 : z > 1 ? 1 : z;
    if (c->ps == W_gbuffer)
        z = 1 - z;
    const UINT old = p->stencil, stencil = c->stencil && f->planes > 1;
    UINT op = c->sfail;
    if (!stencil || passes(!front && c->bfunc ? c->bfunc : c->sfunc, c->ref & c->sread, old & c->sread)) {
        op = c->szfail;
        if (!c->depth || passes(c->zfunc, part_bits(f, 0, z), part_bits(f, 0, p->depth))) {
            op = !front && c->bpass ? c->bpass : c->spass;
            ++p->hits;
            if (c->depth && c->zwrite)
                p->depth = z;
            for (UINT i = 0; i < c->n; ++i)
                p->color[i] = color_after(c, i);
        }
    }
    if (stencil)
        p->stencil = (old & ~c->swrite) | (stencil_after(op, old, c->ref) & c->swrite);
}

// Some pixels of lines are open: what the rules say of the ends, and of the pixels beside a smooth one.
enum { CLEAR, DRAWN, OPEN };
static int joins(const Cell *c) { return (c->draw == 3 || c->draw == 11) && !c->strip; }
static UINT mark_of(const Cell *c, UINT word, UINT x, UINT y) {
    const UINT u = x % SQUARE, v = y % SQUARE;
    switch (word) {
    case W_edges:                                   // Each triangle has the diagonal from the right end of its top to the left.
        return x >= BOARD || y >= BOARD ? OPEN : u + v == 4 && u && v ? DRAWN : u == v && (u == 1 || u == 3) ? CLEAR : OPEN;
    case W_row:                                     // From 2 to 13 through the middle of rows 3, 7 and 11
        if (x > 14)
            return CLEAR;
        if (y % 4 == 3 && y < 12)
            return x >= 4 && x <= 10 ? DRAWN : OPEN;
        return c->aa && !c->ms && y % 4 != 1 && y < 13 ? OPEN : CLEAR;
    }
    if (c->topo == 1)
        return y == 7 && (x == 3 || x == 12) ? DRAWN : CLEAR;
    if (c->topo == 3)
        return y >= 5 && y < 10 && ((x >= 1 && x < 6) || (x >= 10 && x < 15)) ? DRAWN : CLEAR;
    if (y != 7)
        return CLEAR;
    if ((x > 1 && x < 5) || (x > 10 && x < 14) || (joins(c) && x > 1 && x < 14))
        return DRAWN;
    return x > 6 && x < 9 ? CLEAR : OPEN;
}

// ---- Shapes

static void spot(float at[4], float x, float y) {
    at[0] = 2 * x / SIDE - 1, at[1] = 1 - 2 * y / SIDE, at[2] = .25f, at[3] = 1;
}
static void draw_all(Cell *c, ID3D12PipelineState *pso, Now *now, const float (*places)[4], UINT count) {
    now->at = give(places, count * sizeof(*places));
    draw(c, pso, now, c->draw, count);
}
static void draw_board(Cell *c, ID3D12PipelineState *pso, Now *now) {
    static const UINT strip[4] = {0, 1, 2, 5};      // of the six places of square()
    const float *z = depths_of(c);
    float all[SPOTS][4], four[4][4];
    for (UINT i = 0; i < 9; ++i) {
        const float x = (float)(i % 3 * SQUARE), y = (float)(i / 3 * SQUARE), wide = c->flip && i / 3 == 1 ? 0 : SQUARE;
        square(all + 6 * i, x + SQUARE - wide, y, x + wide, y + SQUARE, z[i % 3], z[i % 3], SIDE, SIDE);
        for (UINT k = 0; k < 4; ++k)
            memcpy(four[k], all[6 * i + strip[k]], sizeof(four[k]));
        if (c->draw == D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP)
            draw_all(c, pso, now, (const float (*)[4])four, 4);
    }
    if (c->draw != D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP)
        draw_all(c, pso, now, (const float (*)[4])all, SPOTS);
}
static void draw_rows(Cell *c, ID3D12PipelineState *pso, Now *now) {
    float ends[6][4];
    for (UINT i = 0; i < 6; ++i)
        spot(ends[i], i & 1 ? 13 : 2, (float)(i / 2 * 4) + 3.5f);
    draw_all(c, pso, now, (const float (*)[4])ends, 6);
}

// Two marks with a gap between them, and a vertex below the gap: whoever takes that neighbor for a part of the shape, or joins
// what a cut keeps apart, draws into the gap. A strip of triangles without a cut gets there over triangles without an area.
enum { NEIGHBOR = 8, CUT = 9, LAST_INDEX = 0xffff };
static UINT chain_of(const Cell *c, BYTE list[32]) {
    static const struct { UINT draw, cut, count; BYTE list[24]; } chains[] = {
        {1, 0, 2, {0, 4}}, {2, 0, 4, {0, 1, 4, 5}}, {3, 0, 4, {0, 1, 4, 5}}, {3, 1, 5, {0, 1, CUT, 4, 5}},
        {4, 0, 12, {0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7}}, {4, 1, 12, {0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7}},
        {5, 0, 10, {0, 1, 2, 3, 3, 4, 4, 5, 6, 7}}, {5, 1, 9, {0, 1, 2, 3, CUT, 4, 5, 6, 7}},
        {10, 0, 8, {8, 0, 1, 8, 8, 4, 5, 8}}, {11, 0, 6, {8, 0, 1, 4, 5, 8}},
        {12, 0, 24, {0, 8, 1, 8, 2, 8, 2, 8, 1, 8, 3, 8, 4, 8, 5, 8, 6, 8, 6, 8, 5, 8, 7, 8}},
        {13, 0, 20, {0, 8, 1, 8, 2, 8, 3, 8, 3, 8, 4, 8, 4, 8, 5, 8, 6, 8, 7, 8}}};
    UINT i = 0;
    while (chains[i].draw != c->draw || chains[i].cut != !!c->strip)
        if (++i == COUNT(chains))
            give_up("no vertices for", c->key, c->draw);
    memcpy(list, chains[i].list, chains[i].count);
    return chains[i].count;
}
static void draw_marks(Cell *c, ID3D12PipelineState *pso, Now *now) {
    float places[NEIGHBOR + 1][4], chain[32][4];
    BYTE list[32];
    const UINT count = chain_of(c, list);
    for (UINT i = 0; i < NEIGHBOR; ++i) {
        const float x = i & 4 ? 10 : 1, right = (float)(i & 1 ? SQUARE : 0);
        spot(places[i], c->topo == 1 ? x + 2.5f : x + right, c->topo == 3 ? i & 2 ? 10 : 5 : 7.5f);
    }
    spot(places[NEIGHBOR], 8, 14);
    if (!c->index) {
        for (UINT i = 0; i < count; ++i)
            memcpy(chain[i], places[list[i]], sizeof(chain[i]));
        draw_all(c, pso, now, (const float (*)[4])chain, count);
        return;
    }
    // Without a cut the highest index is a vertex like the others, the last one of the first mark.
    const UINT bytes = formats[c->index].bytes, all = c->strip ? NEIGHBOR + 1 : LAST_INDEX + 1;
    BYTE indices[4 * 32];
    now->at = (UINT)take(&used.upload, all * sizeof(*places));
    memcpy(up + now->at, places, sizeof(places));
    if (!c->strip)
        memcpy(up + now->at + LAST_INDEX * sizeof(*places), places[3], sizeof(*places));
    for (UINT i = 0; i < count; ++i) {
        const UINT index = list[i] == CUT ? ~0u : !c->strip && list[i] == 3 ? LAST_INDEX : list[i];
        memcpy(indices + i * bytes, &index, bytes);
    }
    const D3D12_INDEX_BUFFER_VIEW v = {ID3D12Resource_GetGPUVirtualAddress(upload) + give(indices, count * bytes), count * bytes, c->index};
    ID3D12GraphicsCommandList_IASetIndexBuffer(c->list, &v);
    ID3D12GraphicsCommandList_SetPipelineState(c->list, pso);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(c->list, 0, sizeof(*now) / 4, now, 0);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(c->list, c->draw);
    ID3D12GraphicsCommandList_DrawIndexedInstanced(c->list, count, 1, 0, 0, 0);
}
static void draw_shape(Cell *c, ID3D12PipelineState *pso, Now *now) {
    float all[6][4];
    if (asked(c, W_row))
        draw_rows(c, pso, now);
    else if (asked(c, W_marks))
        draw_marks(c, pso, now);
    else if (c->shape == W_board || c->shape == W_clipped)
        draw_board(c, pso, now);
    else {
        const int slope = c->shape == W_slope;
        square(all, 0, 0, SIDE, SIDE, slope_at(0), slope_at(slope ? SIDE : 0), SIDE, SIDE);
        draw_all(c, pso, now, (const float (*)[4])all, 6);
    }
}

// ---- Other ways to a pipeline

// What a stream says of a state: a number and the state, each at a multiple of eight bytes.
#define PART(type) struct { _Alignas(8) UINT what; type is; }
#define STREAM(name) D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_##name
static ID3D12PipelineState *from_stream(Cell *c, void *stream, SIZE_T bytes) {
    const D3D12_PIPELINE_STATE_STREAM_DESC d = {bytes, stream};
    ID3D12Device2 *newer = NULL;
    ID3D12PipelineState *pso = NULL;
    HRESULT hr = ID3D12Device_QueryInterface(device, &IID_ID3D12Device2, (void **)&newer);
    if (!got(c, 0, hr, newer, "ID3D12Device2"))
        return NULL;
    hr = ID3D12Device2_CreatePipelineState(newer, &d, &IID_ID3D12PipelineState, (void **)&pso);
    ID3D12Device2_Release(newer);
    return got(c, 0, hr, pso, "CreatePipelineState") ? keep(c, pso) : NULL;
}
static ID3D12PipelineState *stream_graphics(Cell *c, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    struct {
        PART(ID3D12RootSignature *) root;
        PART(D3D12_SHADER_BYTECODE) vs, ps;
        PART(D3D12_BLEND_DESC) blend;
        PART(UINT) mask;
        PART(D3D12_RASTERIZER_DESC) raster;
        PART(D3D12_DEPTH_STENCIL_DESC) depth;
        PART(D3D12_INPUT_LAYOUT_DESC) layout;
        PART(UINT) cut, topology;
        PART(struct D3D12_RT_FORMAT_ARRAY) targets;
        PART(UINT) ds;
        PART(DXGI_SAMPLE_DESC) samples;
    } s = {{STREAM(ROOT_SIGNATURE), d->pRootSignature}, {STREAM(VS), d->VS}, {STREAM(PS), d->PS}, {STREAM(BLEND), d->BlendState},
           {STREAM(SAMPLE_MASK), d->SampleMask}, {STREAM(RASTERIZER), d->RasterizerState}, {STREAM(DEPTH_STENCIL), d->DepthStencilState},
           {STREAM(INPUT_LAYOUT), d->InputLayout}, {STREAM(IB_STRIP_CUT_VALUE), d->IBStripCutValue},
           {STREAM(PRIMITIVE_TOPOLOGY), d->PrimitiveTopologyType}, {STREAM(RENDER_TARGET_FORMATS), {{d->RTVFormats[0]}, 1}},
           {STREAM(DEPTH_STENCIL_FORMAT), d->DSVFormat}, {STREAM(SAMPLE_DESC), d->SampleDesc}};
    return from_stream(c, &s, sizeof(s));
}
// What is not named has its default: no targets, one sample, all of the mask.
static ID3D12PipelineState *stream_depth_only(Cell *c, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    struct {
        PART(UINT) topology, ds;
        PART(D3D12_SHADER_BYTECODE) vs;
        PART(ID3D12RootSignature *) root;
        PART(D3D12_DEPTH_STENCIL_DESC) depth;
        PART(D3D12_RASTERIZER_DESC) raster;
    } s = {{STREAM(PRIMITIVE_TOPOLOGY), d->PrimitiveTopologyType}, {STREAM(DEPTH_STENCIL_FORMAT), d->DSVFormat}, {STREAM(VS), d->VS},
           {STREAM(ROOT_SIGNATURE), d->pRootSignature}, {STREAM(DEPTH_STENCIL), d->DepthStencilState},
           {STREAM(RASTERIZER), d->RasterizerState}};
    return from_stream(c, &s, sizeof(s));
}
static ID3D12PipelineState *stream_compute(Cell *c) {
    struct {
        PART(ID3D12RootSignature *) root;
        PART(D3D12_SHADER_BYTECODE) cs;
    } s = {{STREAM(ROOT_SIGNATURE), roots}, {STREAM(CS), program(CODE(store_f_cs))}};
    return from_stream(c, &s, sizeof(s));
}
static ID3D12PipelineState *again(Cell *c, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d, const char *call) {
    ID3D12PipelineState *pso = NULL;
    const HRESULT hr = ID3D12Device_CreateGraphicsPipelineState(device, d, &IID_ID3D12PipelineState, (void **)&pso);
    // A blob may be of another adapter or of another driver, and then the program does without it.
    if (d->CachedPSO.pCachedBlob && (hr == D3D12_ERROR_ADAPTER_NOT_FOUND || hr == D3D12_ERROR_DRIVER_VERSION_MISMATCH))
        return (ID3D12PipelineState *)c->kept[0];
    return got(c, 0, hr, pso, call) ? keep(c, pso) : NULL;
}
static ID3D12PipelineState *from_blob(Cell *c, D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    ID3D12PipelineState *first = again(c, d, "CreateGraphicsPipelineState");
    ID3DBlob *blob = NULL;
    if (!first || !got(c, 0, ID3D12PipelineState_GetCachedBlob(first, &blob), blob, "GetCachedBlob"))
        return NULL;
    d->CachedPSO = (D3D12_CACHED_PIPELINE_STATE){ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob)};
    ID3D12PipelineState *second = again(c, d, "CreateGraphicsPipelineState with a blob");
    ID3D10Blob_Release(blob);
    return second;
}
static ID3D12PipelineLibrary *library(Cell *c, const void *data, SIZE_T bytes) {
    ID3D12Device1 *newer = NULL;
    ID3D12PipelineLibrary *made = NULL;
    HRESULT hr = ID3D12Device_QueryInterface(device, &IID_ID3D12Device1, (void **)&newer);
    if (!got(c, 0, hr, newer, "ID3D12Device1"))
        return NULL;
    hr = ID3D12Device1_CreatePipelineLibrary(newer, data, bytes, &IID_ID3D12PipelineLibrary, (void **)&made);
    ID3D12Device1_Release(newer);
    return got(c, 0, hr, made, data ? "CreatePipelineLibrary with data" : "CreatePipelineLibrary") ? keep(c, made) : NULL;
}
static ID3D12PipelineState *load(Cell *c, ID3D12PipelineLibrary *from, const WCHAR *name, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d, HRESULT *hr) {
    ID3D12PipelineState *pso = NULL;
    *hr = ID3D12PipelineLibrary_LoadGraphicsPipeline(from, name, d, &IID_ID3D12PipelineState, (void **)&pso);
    return SUCCEEDED(*hr) && pso ? keep(c, pso) : NULL;
}
static ID3D12PipelineState *from_library(Cell *c, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    static BYTE data[1 << 20];                      // The second library reads from it as long as it lives.
    ID3D12PipelineState *first = again(c, d, "CreateGraphicsPipelineState");
    ID3D12PipelineLibrary *one = first ? library(c, NULL, 0) : NULL;
    HRESULT hr;
    if (!one || !got(c, 0, ID3D12PipelineLibrary_StorePipeline(one, L"one", first), one, "StorePipeline"))
        return NULL;
    if (!got(c, 0, hr, load(c, one, L"one", d, &hr), "LoadGraphicsPipeline"))
        return NULL;
    const SIZE_T bytes = ID3D12PipelineLibrary_GetSerializedSize(one);
    if (!bytes || bytes > sizeof(data)) {
        refuse(c, 0, E_FAIL, "GetSerializedSize");
        return NULL;
    }
    if (!got(c, 0, ID3D12PipelineLibrary_Serialize(one, data, bytes), data, "Serialize"))
        return NULL;
    ID3D12PipelineLibrary *two = library(c, data, bytes);
    if (!two)
        return NULL;
    ID3D12PipelineState *pso = load(c, two, L"one", d, &hr);
    if (!got(c, 0, hr, pso, "LoadGraphicsPipeline behind Serialize"))
        return NULL;
    if (load(c, two, L"nobody", d, &hr) || hr != E_INVALIDARG)
        refuse(c, 0, hr, "LoadGraphicsPipeline of a name that nobody stored");
    return pso;
}
static ID3D12PipelineState *made_by(Cell *c, D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    switch (c->by) {
    case W_stream_graphics: return stream_graphics(c, d);
    case W_stream_depth_only: return stream_depth_only(c, d);
    case W_stream_compute: return stream_compute(c);
    case W_cached_blob: return from_blob(c, d);
    case W_library: return from_library(c, d);
    }
    return graphics(c, 0, d);
}

// ---- The cell

static int has_bias(const Cell *c) { return c->shape == W_slope; }
static int state_image(Cell *c, UINT i, UINT form, UINT flags) {
    return make_image(c, c->image + i, form, shape_of(form, W_2D, 1, c->count, flags, 0), NULL, 0);
}
static void state_make(Cell *c) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    pipeline_of(c, &d);
    if (!(c->pso[0] = made_by(c, &d)))
        return;
    if (has_bias(c)) {
        d.RasterizerState.DepthBias = 0, d.RasterizerState.DepthBiasClamp = d.RasterizerState.SlopeScaledDepthBias = 0;
        c->pso[1] = graphics(c, 0, &d);
    }
    if (c->count > 1) {
        c->pso[2] = compute(c, 0, CODE(ms_f_cs));
        c->note[0] = results(c, 16 * PIXELS * c->count);
    }
    for (UINT i = 0; i < c->n; ++i)
        state_image(c, i, c->rt[i], c->by == W_stream_compute ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    for (UINT i = 0; c->ds && i < 1u + has_bias(c); ++i)
        state_image(c, DEPTHS + i, c->ds, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    if (asked(c, W_painted))
        state_image(c, PAINTED, DXGI_FORMAT_R32_UINT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
}

static void clear_ground(Cell *c, D3D12_CPU_DESCRIPTOR_HANDLE *colors, D3D12_CPU_DESCRIPTOR_HANDLE *depth) {
    const UINT planes = formats[c->ds].planes > 1 ? D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL : D3D12_CLEAR_FLAG_DEPTH;
    for (UINT i = 0; i < c->n; ++i) {
        const View all = {.form = c->rt[i], .dim = W_2D};
        const Value v = ground_of(c, i);
        float numbers[4];
        for (UINT n = 0; n < 4; ++n)
            numbers[n] = integer(formats + c->rt[i]) ? (float)v.u[n] : v.f[n];
        colors[i] = rtv(c, c->image + i, &all);
        to(c, c->image + i, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, colors[i], numbers, 0, NULL);
    }
    for (UINT i = 0; c->ds && i < 1u + has_bias(c); ++i) {
        const View all = {.form = c->ds, .dim = W_2D};
        depth[i] = dsv(c, c->image + DEPTHS + i, &all, 0);
        to(c, c->image + DEPTHS + i, D3D12_RESOURCE_STATE_DEPTH_WRITE);
        ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, depth[i], planes, ground_depth(c), REST, 0, NULL);
        for (UINT k = 0; planes != D3D12_CLEAR_FLAG_DEPTH && k < 9; ++k) {
            const LONG x = (LONG)(k % 3 * SQUARE), y = (LONG)(k / 3 * SQUARE);
            const D3D12_RECT r = {x, y, x + SQUARE, y + SQUARE};
            ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, depth[i], D3D12_CLEAR_FLAG_STENCIL, 0, stencils[k], 1, &r);
        }
    }
}
static void set_ports(Cell *c) {
    const D3D12_RECT whole = {0, 0, SIDE, SIDE}, area = open_area(c), rects[2] = {area, whole};
    D3D12_VIEWPORT ports[2] = {{0, 0, SIDE, SIDE, 0, 1}, {3, 2, 8, 8, 0, 1}};
    if (c->port == W_offset_viewport)
        ports[0] = ports[1];
    if (c->port == W_fraction_viewport)             // It ends with the target, and has the middle of the first pixels.
        ports[0] = (D3D12_VIEWPORT){.25f, .25f, SIDE - .25f, SIDE - .25f, 0, 1};
    if (c->port == W_reversed_range)
        ports[0].MinDepth = 1, ports[0].MaxDepth = 0;
    ID3D12GraphicsCommandList_RSSetViewports(c->list, c->port == W_two_viewports ? 2 : 1, ports);
    if (c->port == W_two_viewports)
        ID3D12GraphicsCommandList_RSSetScissorRects(c->list, 2, rects);
    else
        ID3D12GraphicsCommandList_RSSetScissorRects(c->list, 1, c->port == W_offset_viewport ? &whole : &area);
}
static Now state_now(const Cell *c) {
    Now now = {.size = {SIDE, SIDE, c->count}};
    for (UINT n = 0; n < 4; ++n)
        now.value[n] = c->ps == W_plain_u ? (float)source_bits.u[n] : source.f[n];
    return now;
}
static void state_dispatch(Cell *c) {               // The picture that a draw would give, as the values of a store.
    static Value values[PIXELS];
    Image *m = c->image;
    const View all = {.form = c->rt[0], .dim = W_2D};
    const UINT first = table(c, AS_FLOAT);
    for (UINT i = 0; i < PIXELS; ++i) {
        Pixel p;
        pixel_of(c, i % SIDE, i / SIDE, &p);
        values[i] = p.color[0];
    }
    const Now now = {.size = {SIDE, SIDE, 1}, .dim = ON_2D, .at = give(values, sizeof(values))};
    uav(first + ON_WRITE + ON_2D, m, &all);
    use_table(c, first);
    to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    dispatch_texels(c, c->pso[0], &now);
    bring(c, m);
}
static void state_record(Cell *c) {
    D3D12_CPU_DESCRIPTOR_HANDLE colors[8], depth[2];
    Now now = state_now(c);
    if (c->by == W_stream_compute) {
        state_dispatch(c);
        return;
    }
    clear_ground(c, colors, depth);
    if (asked(c, W_painted)) {
        const View all = {.form = DXGI_FORMAT_R32_UINT, .dim = W_2D};
        const UINT first = table(c, AS_UINT);
        uav(first + ON_WRITE + ON_2D, c->image + PAINTED, &all);
        fill(c, c->image + PAINTED);
        to(c, c->image + PAINTED, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        use_table(c, first);
    }
    ID3D12GraphicsCommandList_OMSetStencilRef(c->list, c->ref);
    ID3D12GraphicsCommandList_OMSetBlendFactor(c->list, blend_constant);
    for (UINT i = has_bias(c) + 1u; i--;) {         // The one without a bias first, so that the color is of the other.
        ID3D12GraphicsCommandList_OMSetRenderTargets(c->list, c->n, c->n ? colors : NULL, FALSE, c->ds ? depth + i : NULL);
        set_ports(c);
        draw_shape(c, c->pso[i], &now);
    }
    if (c->count > 1) {
        const View all = {.form = c->rt[0], .dim = W_2D, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        const UINT first = table(c, AS_FLOAT);
        now.dim = ON_2D, now.to = c->note[0];
        srv(first + ON_MS, c->image, &all);
        to(c, c->image, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        use_table(c, first);
        dispatch_texels(c, c->pso[2], &now);
        return;
    }
    for (UINT i = 0; i < COUNT(c->image); ++i)
        if (c->image[i].res)
            bring(c, c->image + i);
}

static float steps_of(const Format *f) { return kind_of(f) == FLOATS ? 0 : .6f; }
static void color_check(Cell *c, Check *k) {
    for (UINT i = 0; i < c->n * PIXELS; ++i) {
        const UINT target = i / PIXELS, at[5] = {i % SIDE, i / SIDE % SIDE, 0, 0, target};
        const Format *f = formats + c->rt[target];
        UINT got[4];
        Pixel p;
        pixel_of(c, at[0], at[1], &p);
        texel_of(c->image + target, at[0], at[1], 0, 0, got);
        lands(k, at, f, got, p.color + target, steps_of(f));
    }
}
static void plane_check(Cell *c, Check *k, UINT plane) {
    Format f = formats[c->ds];                      // Only one of its two components
    f.part[!plane].kind = NOTHING;
    for (UINT i = 0; i < PIXELS; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE};
        UINT got[4];
        Pixel p;
        pixel_of(c, at[0], at[1], &p);
        const Value want = {.u = {(Value){.f = {p.depth}}.u[0], p.stencil}};
        texel_of(c->image + DEPTHS, at[0], at[1], 0, 0, got);
        lands(k, at, &f, got, &want, steps_of(&f));
    }
}
static void marks_check(Cell *c, Check *k, UINT word) {
    const Format *f = formats + c->rt[0];
    for (UINT i = 0; i < PIXELS; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE}, mark = mark_of(c, word, at[0], at[1]);
        UINT got[4];
        Value is, want = mark == DRAWN ? source : ground_color;
        if (mark == OPEN)
            continue;
        texel_of(c->image, at[0], at[1], 0, 0, got);
        decode(f, got, at[0], &is);
        if (mark == DRAWN && c->aa && !c->ms && is.f[3] > 0 && is.f[3] < want.f[3])
            want.f[3] = is.f[3];                    // A smooth line multiplies alpha by what it covers of the pixel.
        lands(k, at, f, got, &want, steps_of(f));
    }
}
static UINT marked(const Cell *c, UINT word) {
    UINT count = 0;
    for (UINT i = 0; i < PIXELS; ++i)
        count += mark_of(c, word, i % SIDE, i / SIDE) != OPEN;
    return count;
}
static void painted_check(Cell *c, Check *k) {
    for (UINT i = 0; i < PIXELS; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE}, u = at[0] % SQUARE, v = at[1] % SQUARE;
        UINT got[4], old[4];
        Pixel p;
        pixel_of(c, at[0], at[1], &p);
        texel_of(c->image + PAINTED, at[0], at[1], 0, 0, got);
        pattern_of(c->image + PAINTED, at, old);
        got[0] -= old[0];                           // More samples than one touch both triangles on the diagonal.
        if (c->forced > 1 && p.hits && u + v == SQUARE - 1 && got[0] == 2)
            p.hits = 2;
        same(k, at, got, &p.hits, NULL, 1);
    }
}
static void samples_check(Cell *c, Check *k) {
    static const float none[4] = {0};
    const Value *got = (const Value *)answer(c->note[0]);
    for (UINT i = 0; i < PIXELS * c->count; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE % SIDE, 0, 0, i / PIXELS};
        Pixel p;
        pixel_of(c, at[0], at[1], &p);
        near_to(k, at, got[i].f, c->smask >> at[4] & 1 ? p.color[0].f : ground_color.f, none, 4);
    }
}
// How alpha becomes samples is open, but for none at 0, all at 1 and more in between. The device may spread them over some
// pixels, so four columns are taken together.
static void coverage_check(Cell *c, Check *k) {
    const Value *samples = (const Value *)answer(c->note[0]);
    UINT covered[4] = {0};
    for (UINT i = 0; i < PIXELS * c->count; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE % SIDE, 0, 0, i / PIXELS};
        const Value drawn = {.f = {source.f[0], source.f[1], source.f[2], (float)at[0] / (SIDE - 1)}};
        const float slack[4] = {0, 0, 0, 1 / 1024.f};
        UINT raw[4];
        Value is;
        if (c->count > 1)
            is = samples[i];
        else
            texel_of(c->image, at[0], at[1], 0, 0, raw), decode(formats + c->rt[0], raw, 0, &is);
        const int hit = at[0] == SIDE - 1 || (at[0] && magnitude(is.f[0] - drawn.f[0]) < magnitude(is.f[0] - ground_color.f[0]));
        covered[at[0] / 4] += (UINT)hit;
        near_to(k, at, is.f, hit ? drawn.f : ground_color.f, slack, 4);
    }
    for (UINT i = 1; i < 4; ++i) {
        const UINT more = covered[i] >= covered[i - 1], yes = 1;
        same(k, (UINT[5]){4 * i, 0, 0, 0, c->count}, &more, &yes, NULL, 1);
    }
}

// ---- Bias. 15.10: constant x r + slope x the steepest slope, and then the clamp.

static double depth_at(const Cell *c, UINT i, UINT x, UINT y) {
    const Format *f = formats + c->ds;
    UINT got[4];
    texel_of(c->image + i, x, y, 0, 0, got);
    const UINT raw = get(got, f->part[0].at, f->part[0].bits);
    return f->part[0].kind == FLOATS ? (double)(Value){.u = {raw}}.f[0] : (double)raw / ones(f->part[0].bits);
}
static double unit_of_bias(const Cell *c) {         // The largest depth of the triangles is below a half, and not below a quarter.
    const Format *f = formats + c->ds;
    return f->part[0].kind == FLOATS ? 1 / (double)(1u << 25) : 1. / ones(f->part[0].bits);
}
static double bias_of(const Cell *c) {
    const double clamp = (Value){.u = {c->clamp}}.f[0];
    const double bias = (double)(int)c->bias * unit_of_bias(c) + (double)(Value){.u = {c->slope}}.f[0] / 128;
    return clamp > 0 && bias > clamp ? clamp : clamp < 0 && bias < clamp ? clamp : bias;
}
static void bias_check(Cell *c, Check *k) {
    // Two numbers were rounded for each difference.
    const float slack = formats[c->ds].part[0].kind == FLOATS ? 1 / (float)(1 << 20) : 2 * (float)unit_of_bias(c);
    for (UINT i = 0; i < 2 * PIXELS; ++i) {
        const UINT at[5] = {i % SIDE, i / SIDE % SIDE, 0, 0, i / PIXELS};
        const double flat = depth_at(c, FLAT, at[0], at[1]);
        const float got = (float)(at[4] ? depth_at(c, DEPTHS, at[0], at[1]) - flat : flat);
        const float want = at[4] ? (float)bias_of(c) : slope_at((float)at[0] + .5f);
        near_to(k, at, &got, &want, &slack, 1);
    }
}
// How much one step of the constant counts: a driver of Vulkan may take two for one, and only a draw can tell.
static void weigh_bias(Cell *c) {
    double all[PIXELS];
    char text[16];
    for (UINT i = 0; i < PIXELS; ++i) {
        UINT k = i;
        const double one = (depth_at(c, DEPTHS, i % SIDE, i / SIDE) - depth_at(c, FLAT, i % SIDE, i / SIDE)) / bias_of(c);
        for (; k && all[k - 1] > one; --k)
            all[k] = all[k - 1];
        all[k] = one;
    }
    const Value middle = {.f = {(float)all[PIXELS / 2]}};
    _snprintf(text, sizeof(text), "%08x", middle.u[0]);
    raw_answer(c, W_depth, text);
}

static void state_check(Cell *c) {
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        const int weighs = word == W_depth && has_bias(c) && !c->n && !c->slope;
        const UINT total = c->conservative ? 0 :     // Another picture. The level lets a device refuse it.
            word == W_color ? c->n * PIXELS : word == W_samples ? c->count * PIXELS : word == W_coverage ? c->count * PIXELS + 3 :
            word == W_edges || word == W_row || word == W_marks ? marked(c, word) : word == W_depth && has_bias(c) ? 2 * PIXELS : PIXELS;
        Check k;
        if (!open_check(&k, c, word, total))
            continue;
        if (weighs) {
            weigh_bias(c);
            continue;
        }
        if (total)
            switch (word) {
            case W_color:
            case W_half: color_check(c, &k); break;
            case W_depth: has_bias(c) ? bias_check(c, &k) : plane_check(c, &k, 0); break;
            case W_stencil: plane_check(c, &k, 1); break;
            case W_painted: painted_check(c, &k); break;
            case W_samples: samples_check(c, &k); break;
            case W_coverage: coverage_check(c, &k); break;
            default: marks_check(c, &k, word);
            }
        close_check(&k, c);
    }
}

static const Work state_works[] = {{NULL, state_make, state_record, state_check}};
GROUP(state);
#undef LAST_GROUP
#define LAST_GROUP &group_state
