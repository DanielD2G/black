// What a scene does with its depth: a pass writes it, and then programs, copies and other passes read it, while it is still
// bound too. The texture is typeless, as engines create it. A pass draws a slope from left to right, so that each column has
// its own depth, and the stencil is one number in the left half and another one in the right half.

enum { EDGE = 16, SLICES = 5, MARK = 0x5a, OTHER_MARK = 0x33, SEEN_BY = 4 };    // SEEN_BY is the image of the color.
enum { FROM, BEHIND, WITH_DEPTH, WITH_STENCIL, LOOKS };     // Cell.note: the columns of a pass, what it reads, how many looks
static const float flat_depth = .375f, behind_depth = .5f, near_flat = .375f + 1 / 2048.f;
static const Value untouched = {.f = {.25f, .5f, .75f, .5f}};

// ---- Textures

static int has_stencil(const Cell *c) { return formats[c->view].planes > 1; }
static View depth_view(const Cell *c, UINT dim, UINT mip, UINT slice, UINT count) {     // As a target of depths.
    return (View){.form = c->view, .dim = dim, .mip = mip, .mips = 1, .slice = slice, .count = count,
                  .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
}
static View plane_view(View v, UINT plane) {        // The next format is that of the depth, the one behind it of the stencil.
    v.form += 1 + plane;
    return v;
}
// Zero levels are all of them.
static Image *depth_image(Cell *c, UINT i, UINT dim, UINT layers, UINT levels) {
    D3D12_RESOURCE_DESC desc = shape_of(formats[c->view].parent, dim, levels, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, 0);
    desc.DepthOrArraySize = (UINT16)layers;
    return make_image(c, c->image + i, c->view, desc, NULL, 0) ? c->image + i : NULL;
}
static int seen_image(Cell *c) {
    const UINT form = DXGI_FORMAT_R16G16B16A16_FLOAT;
    return make_image(c, c->image + SEEN_BY, form, shape_of(form, W_2D, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 0), NULL, 0);
}
static float line_at(float left, float right, UINT x, UINT wide) { return left + (right - left) * ((float)x + .5f) / (float)wide; }
// A step of the format. The slope is a sum of products, so 32 bits are not exact either.
static float slack_of_depth(const Format *f, float z) {
    return f->part[0].kind == FLOATS ? 1 / (float)(1 << 20) : unit(f, 0, z) + 1 / (float)(1 << 23);
}
static float depth_slack(const Cell *c, float z) { return slack_of_depth(formats + c->view, z); }

// ---- Passes

typedef struct { UINT func, write, stencil_func, replace; } Tests;      // A function of zero is no test.
static ID3D12PipelineState *tested(Cell *c, Code ps, const Tests *t) {  // Without a program there is no color.
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    pipeline_of(c, &d);
    d.PS = program(ps);
    if (!ps.bytes)
        d.NumRenderTargets = 0, d.RTVFormats[0] = DXGI_FORMAT_UNKNOWN;
    if (t) {
        d.DSVFormat = c->view;
        d.DepthStencilState.DepthEnable = t->func != 0;
        d.DepthStencilState.DepthFunc = t->func ? t->func : D3D12_COMPARISON_FUNC_ALWAYS;
        d.DepthStencilState.DepthWriteMask = t->write;
        d.DepthStencilState.StencilEnable = t->stencil_func != 0;
        if (t->stencil_func)
            d.DepthStencilState.FrontFace.StencilFunc = d.DepthStencilState.BackFace.StencilFunc = t->stencil_func;
        if (t->replace)
            d.DepthStencilState.FrontFace.StencilPassOp = d.DepthStencilState.BackFace.StencilPassOp = D3D12_STENCIL_OP_REPLACE;
    }
    return graphics(c, 0, &d);
}
static ID3D12PipelineState *writes_depth(Cell *c) {
    return tested(c, (Code){0}, &(Tests){.func = D3D12_COMPARISON_FUNC_ALWAYS, .write = 1});
}
static void draw_line(Cell *c, ID3D12PipelineState *pso, float left, float right, Now now) {
    float corners[6][4];
    square(corners, 0, 0, 1, 1, left, right, 1, 1);
    now.at = give(corners, sizeof(corners));
    draw(c, pso, &now, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, 6);
}
// All of a view: a depth, and the two numbers of the stencil.
static void clear_view(Cell *c, Image *m, const View *v, float depth, UINT left, UINT right) {
    const D3D12_CPU_DESCRIPTOR_HANDLE at = dsv(c, m, v, 0);
    UINT size[3];
    size_of(m, v->mip, size);
    const D3D12_RECT half = {(LONG)size[0] / 2, 0, (LONG)size[0], (LONG)size[1]};
    to(c, m, D3D12_RESOURCE_STATE_DEPTH_WRITE);
    ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, at, has_stencil(c) ? D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL :
                                                    D3D12_CLEAR_FLAG_DEPTH, depth, left, 0, NULL);
    if (has_stencil(c))
        ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, at, D3D12_CLEAR_FLAG_STENCIL, 0, right, 1, &half);
}
// The slope over all of a view, behind a clear.
static void slope_view(Cell *c, Image *m, const View *v, float left, float right) {
    UINT size[3];
    size_of(m, v->mip, size);
    clear_view(c, m, v, flat_depth, 0, MARK);
    const D3D12_CPU_DESCRIPTOR_HANDLE at = dsv(c, m, v, 0);
    open_pass(c, 0, NULL, &at, size[0], size[1]);
    draw_line(c, c->pso[0], left, right, (Now){.op = 0});
}
// Opens a pass to the color with, or without, the depth.
static void open_seen(Cell *c, const D3D12_CPU_DESCRIPTOR_HANDLE *depth) {
    Image *m = c->image + SEEN_BY;
    const View all = {.form = m->desc.Format, .dim = W_2D};
    const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(c, m, &all);
    to(c, m, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, color, untouched.f, 0, NULL);
    open_pass(c, 1, &color, depth, EDGE, EDGE);
}

// ---- What a compute program sees through a view. make() says it with expect(), check() goes over all of them.

typedef struct { UINT image, room, word, marks[2]; View v; float left, right, lift; } Look;     // `lift` for each slice
static Look looks[CELLS][4];

static Code code_of_look(const Look *l) {
    return l->word == W_stencil ? CODE(load_u_cs) : l->word == W_load ? CODE(load_f_cs) : l->word == W_compare ? CODE(compares_cs) : CODE(taps_cs);
}
static void look_size(const Cell *c, const Look *l, UINT size[3]) {
    size_of(c->image + l->image, l->v.mip, size);
    size[2] = l->v.dim == W_2D ? 1 : l->v.dim == W_CUBE ? 6 : l->v.count;
}
static int expect(Cell *c, Look l) {
    UINT size[3];
    look_size(c, &l, size);
    if (!compute(c, 0, code_of_look(&l)))
        return 0;
    l.room = results(c, 16 * size[0] * size[1] * size[2]);
    looks[c->seat][c->note[LOOKS]++] = l;
    return 1;
}
static void look_at_all(Cell *c) {
    for (UINT i = 0; i < c->note[LOOKS]; ++i) {
        const Look *l = looks[c->seat] + i;
        Image *m = c->image + l->image;
        const UINT first = table(c, as_of(l->v.form)), at = register_of(l->v.dim);
        Now now = {.op = l->word == W_compare ? 4 : 1, .dim = at, .to = l->room, .value = {near_flat}};
        look_size(c, l, now.size);
        srv(first + at, m, &l->v);
        to(c, m, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        use_table(c, first);
        dispatch_texels(c, compute(c, 0, code_of_look(l)), &now);
    }
}
static UINT look_total(const Cell *c) {
    UINT total = 0, size[3];
    for (UINT i = 0; i < c->note[LOOKS]; ++i)
        look_size(c, looks[c->seat] + i, size), total += size[0] * size[1] * size[2];
    return total;
}
static void check_looks(Cell *c, Check *k) {
    for (UINT i = 0; i < c->note[LOOKS]; ++i) {
        const Look *l = looks[c->seat] + i;
        const Value *got = (const Value *)answer(l->room);
        UINT size[3];
        look_size(c, l, size);
        for (UINT n = 0; n < size[0] * size[1] * size[2]; ++n, ++got) {
            const UINT at[5] = {n % size[0], n / size[0] % size[1], n / size[0] / size[1], l->v.mip, i};
            const float z = line_at(l->left, l->right, at[0], size[0]) + l->lift * (float)at[2];
            const UINT mark[3] = {0, l->marks[at[0] >= size[0] / 2], 0};
            const float seen = near_flat >= z, none = 0, slack[4] = {depth_slack(c, z)};
            if (l->word == W_stencil)               // Its alpha has cells of its own, read/*.
                same(k, at, got->u, mark, NULL, 3);
            else if (l->word == W_compare)
                near_to(k, at, got->f, &seen, &none, 1);
            else
                near_to(k, at, got->f, (const float[4]){z, 0, 0, 1}, slack, 4);
        }
    }
}
static void looks_check(Cell *c) {
    Check k;
    if (!open_check(&k, c, W_value, look_total(c)))
        return;
    check_looks(c, &k);
    close_check(&k, c);
}
static Look look_flat(UINT image, View v, float depth) { return (Look){.image = image, .word = W_load, .v = v, .left = depth, .right = depth}; }
static Look look_slope(UINT image, View v, UINT word) { return (Look){.image = image, .word = word, .v = v, .right = 1}; }
static Look look_marks(UINT image, View v, UINT left, UINT right) {
    return (Look){.image = image, .word = W_stencil, .v = plane_view(v, 1), .marks = {left, right}};
}

// ---- One pass, and a program that reads

static View top(const Cell *c) { return depth_view(c, W_2D, 0, 0, 1); }
static void clear_load_make(Cell *c) {
    if (depth_image(c, 0, W_2D, 1, 0))
        expect(c, look_flat(0, plane_view(top(c), 0), flat_depth));
}
static void clear_load_record(Cell *c) {
    const View v = top(c);
    clear_view(c, c->image, &v, flat_depth, 0, MARK);
    look_at_all(c);
}
static void discard_clear_record(Cell *c) {
    fill(c, c->image);
    to(c, c->image, D3D12_RESOURCE_STATE_DEPTH_WRITE);
    ID3D12GraphicsCommandList_DiscardResource(c->list, c->image->res, NULL);
    clear_load_record(c);
}
static void draw_and(Cell *c, UINT word) {
    if ((c->pso[0] = writes_depth(c)) && depth_image(c, 0, W_2D, 1, 0))
        expect(c, look_slope(0, plane_view(top(c), 0), word));
}
static void draw_load_make(Cell *c) { draw_and(c, W_load); }
static void draw_point_make(Cell *c) { draw_and(c, W_point); }
static void draw_compare_make(Cell *c) { draw_and(c, W_compare); }
static void draw_look_record(Cell *c) {
    const View v = top(c);
    slope_view(c, c->image, &v, 0, 1);
    look_at_all(c);
}

static void second_level_make(Cell *c) {
    if ((c->pso[0] = writes_depth(c)) && depth_image(c, 0, W_2D, 1, 0) &&
        expect(c, look_slope(0, plane_view(depth_view(c, W_2D, 1, 0, 1), 0), W_load)))
        expect(c, look_flat(0, plane_view(top(c), 0), flat_depth));
}
static void second_level_record(Cell *c) {
    const View first = top(c), second = depth_view(c, W_2D, 1, 0, 1);
    clear_view(c, c->image, &first, flat_depth, 0, MARK);
    slope_view(c, c->image, &second, 0, 1);
    look_at_all(c);
}

// Each slice has a part of the slope that begins later, so that each has another answer.
static const float part_of_slope = .5f, lift = 1 / 16.f;
static void slices_of(Cell *c, UINT dim, UINT layers, UINT levels) {
    if ((c->pso[0] = writes_depth(c)) && depth_image(c, 0, W_2DA, layers, levels))
        expect(c, (Look){.word = W_compare, .v = plane_view(depth_view(c, dim, 0, 0, layers), 0), .right = part_of_slope, .lift = lift});
}
static void array_make(Cell *c) { slices_of(c, W_2DA, SLICES, 1); }
static void cube_make(Cell *c) { slices_of(c, W_CUBE, 6, 0); }
static void slices_record(Cell *c) {
    for (UINT i = 0; i < c->image->layers; ++i) {
        const View v = depth_view(c, W_2DA, 0, i, 1);
        slope_view(c, c->image, &v, (float)i * lift, part_of_slope + (float)i * lift);
    }
    look_at_all(c);
}

static void stencil_load_make(Cell *c) {
    if (depth_image(c, 0, W_2D, 1, 0))
        expect(c, look_marks(0, top(c), 0, MARK));
}

// ---- Copies

static void copied_make(Cell *c) {
    if (!(c->pso[0] = writes_depth(c)) || !depth_image(c, 0, W_2D, 1, 0) || !depth_image(c, 1, W_2D, 1, 0))
        return;
    if (expect(c, look_slope(1, plane_view(top(c), 0), W_load)) && has_stencil(c))
        expect(c, look_marks(1, top(c), 0, MARK));
}
static void copied_record(Cell *c) {
    Image *from = c->image, *at = from + 1;
    const View v = top(c);
    clear_view(c, at, &v, .75f, OTHER_MARK, OTHER_MARK);
    slope_view(c, from, &v, 0, 1);
    to(c, from, D3D12_RESOURCE_STATE_COPY_SOURCE);
    to(c, at, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyResource(c->list, at->res, from->res);
    look_at_all(c);
}
static void one_plane_make(Cell *c) {
    if ((c->pso[0] = writes_depth(c)) && depth_image(c, 0, W_2D, 1, 0) && depth_image(c, 1, W_2D, 1, 0) &&
        expect(c, look_slope(1, plane_view(top(c), 0), W_load)))
        expect(c, look_marks(1, top(c), OTHER_MARK, OTHER_MARK));
}
static void one_plane_record(Cell *c) {
    Image *from = c->image, *at = from + 1;
    const View v = top(c);
    clear_view(c, at, &v, .75f, OTHER_MARK, OTHER_MARK);
    slope_view(c, from, &v, 0, 1);
    to(c, from, D3D12_RESOURCE_STATE_COPY_SOURCE);
    to(c, at, D3D12_RESOURCE_STATE_COPY_DEST);
    const D3D12_TEXTURE_COPY_LOCATION taken = in_image(from, 0), dest = in_image(at, 0);
    ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &dest, 0, 0, 0, &taken, NULL);
    look_at_all(c);
}

// The bits of one plane, as numbers of the plane alone.
static UINT plane_bits(const Format *f, UINT plane, const UINT raw[4]) {
    return plane ? get(raw, second_plane(f), 8) : get(raw, 0, f->part[0].bits);
}
static void to_buffer_make(Cell *c) {
    if ((c->pso[0] = writes_depth(c)))
        depth_image(c, 0, W_2D, 1, 0);
}
static void out_of(Cell *c, UINT plane) {
    Image *m = c->image;
    for (UINT level = 0; level < m->levels; ++level) {
        const View v = depth_view(c, W_2D, level, 0, 1);
        slope_view(c, m, &v, 0, 1);
    }
    bring_plane(c, m, plane);
}
static void depth_out_record(Cell *c) { out_of(c, 0); }
static void stencil_out_record(Cell *c) { out_of(c, 1); }
static void out_check(Cell *c, UINT plane) {
    const Image *m = c->image;
    UINT at[5] = {0};
    Check k;
    if (!open_check(&k, c, W_value, blocks_in(m)))
        return;
    do {
        UINT got[4], size[3];
        size_of(m, at[3], size);
        texel_of(m, at[0], at[1], 0, at[3], got);
        const UINT is = plane_bits(m->f, plane, got), mark = at[0] >= size[0] / 2 ? MARK : 0;
        const float z = part_value(m->f, 0, is), want = line_at(0, 1, at[0], size[0]), slack = depth_slack(c, want);
        if (plane)
            same(&k, at, &is, &mark, NULL, 1);
        else
            near_to(&k, at, &z, &want, &slack, 1);
    } while (advance(m, at));
    close_check(&k, c);
}
static void depth_out_check(Cell *c) { out_check(c, 0); }
static void stencil_out_check(Cell *c) { out_check(c, 1); }

// A picture from a buffer to one plane. The test of a pass sees it, and it comes back.
static void into_make(Cell *c, UINT plane) {
    const Tests farther = {.func = D3D12_COMPARISON_FUNC_LESS}, higher = {.stencil_func = D3D12_COMPARISON_FUNC_LESS};
    if ((c->pso[0] = tested(c, CODE(plain_f_ps), plane ? &higher : &farther)) && depth_image(c, 0, W_2D, 1, 0))
        seen_image(c);
}
static void into_record(Cell *c, UINT plane) {
    Image *m = c->image;
    const View v = top(c);
    fill_plane(c, m, plane);
    to(c, m, D3D12_RESOURCE_STATE_DEPTH_WRITE);
    const D3D12_CPU_DESCRIPTOR_HANDLE depth = dsv(c, m, &v, 0);
    open_seen(c, &depth);
    ID3D12GraphicsCommandList_OMSetStencilRef(c->list, 128);
    draw_line(c, c->pso[0], behind_depth, behind_depth, (Now){.value = {1, 2, 3, 4}});
    bring(c, c->image + SEEN_BY);
    bring_plane(c, m, plane);
}
static void into_check(Cell *c, UINT plane) {
    const Image *m = c->image, *color = m + SEEN_BY;
    const Value drawn = {.f = {1, 2, 3, 4}};
    UINT at[5] = {0};
    Check k;
    if (!open_check(&k, c, W_value, EDGE * EDGE + blocks_in(m)))
        return;
    do {
        UINT got[4], sent[4];
        pattern_of(m, at, sent);
        if (!at[3]) {
            const UINT bits = plane_bits(m->f, plane, sent);
            const int hit = plane ? 128 < bits : behind_depth < part_value(m->f, 0, bits);
            texel_of(color, at[0], at[1], 0, 0, got);
            lands(&k, (UINT[5]){at[0], at[1], 0, 0, 1}, color->f, got, hit ? &drawn : &untouched, 0);
        }
        texel_of(m, at[0], at[1], 0, at[3], got);
        const UINT is = plane_bits(m->f, plane, got), want = plane_bits(m->f, plane, sent);
        same(&k, at, &is, &want, NULL, 1);
    } while (advance(m, at));
    close_check(&k, c);
}
static void depth_in_make(Cell *c) { into_make(c, 0); }
static void depth_in_record(Cell *c) { into_record(c, 0); }
static void depth_in_check(Cell *c) { into_check(c, 0); }
static void stencil_in_make(Cell *c) { into_make(c, 1); }
static void stencil_in_record(Cell *c) { into_record(c, 1); }
static void stencil_in_check(Cell *c) { into_check(c, 1); }

// ---- Passes whose program reads the depth

static int behind_make(Cell *c, const Tests *t, UINT from, UINT end, int depth, int stencil) {
    c->note[FROM] = from, c->note[BEHIND] = end, c->note[WITH_DEPTH] = (UINT)depth, c->note[WITH_STENCIL] = (UINT)stencil;
    return (!depth || (c->pso[0] = writes_depth(c))) && (c->pso[1] = tested(c, CODE(behind_ps), t)) && depth_image(c, 0, W_2D, 1, 0) && seen_image(c);
}
// Behind open_seen(). A view that a program names has to be of its kind, even when the program leaves it alone.
static void draw_behind(Cell *c) {
    const View v = top(c), depth = plane_view(v, 0), stencil = plane_view(v, 1);
    const View none = {.form = DXGI_FORMAT_R32_UINT, .dim = W_2D, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    const UINT first = table(c, AS_FLOAT);
    if (c->note[WITH_DEPTH])
        srv(first + ON_2D, c->image, &depth);
    if (c->note[WITH_STENCIL])
        srv(first + ON_MS, c->image, &stencil);
    else
        srv(first + ON_MS, fillers + ON_2D, &none);
    use_table(c, first);
    draw_line(c, c->pso[1], behind_depth, behind_depth, (Now){.op = c->note[WITH_STENCIL]});
    bring(c, c->image + SEEN_BY);
}
static void check_seen(Cell *c, Check *k) {
    const Image *m = c->image + SEEN_BY;
    UINT at[5] = {0};
    at[4] = SEEN_BY;
    do {
        const int drawn = at[0] >= c->note[FROM] && at[0] < c->note[BEHIND];
        const Value read = {.f = {c->note[WITH_DEPTH] ? line_at(0, 1, at[0], EDGE) : 77,
                                  c->note[WITH_STENCIL] && at[0] >= EDGE / 2 ? MARK / 256.f : 0, behind_depth, 1}};
        UINT got[4];
        texel_of(m, at[0], at[1], 0, 0, got);
        lands(k, at, m->f, got, drawn ? &read : &untouched, exact);
    } while (++at[0] < EDGE || (at[0] = 0, ++at[1] < EDGE));
}
static void seen_check(Cell *c) {
    Check k;
    if (!open_check(&k, c, W_value, EDGE * EDGE + look_total(c)))
        return;
    check_seen(c, &k);
    check_looks(c, &k);
    close_check(&k, c);
}

static const Tests nearer = {.func = D3D12_COMPARISON_FUNC_GREATER};    // Passes where the slope is behind .5: columns 0 to 7
static void readonly_make(Cell *c) { behind_make(c, &nearer, 0, EDGE / 2, 1, 0); }
static void readonly_record(Cell *c) {
    const View v = top(c);
    slope_view(c, c->image, &v, 0, 1);
    to(c, c->image, D3D12_RESOURCE_STATE_DEPTH_READ | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    const D3D12_CPU_DESCRIPTOR_HANDLE depth = dsv(c, c->image, &v, has_stencil(c) ?
        D3D12_DSV_FLAG_READ_ONLY_DEPTH | D3D12_DSV_FLAG_READ_ONLY_STENCIL : D3D12_DSV_FLAG_READ_ONLY_DEPTH);
    open_seen(c, &depth);
    ID3D12GraphicsCommandList_OMSetStencilRef(c->list, MARK);
    draw_behind(c);
}
static void decal_make(Cell *c) {
    behind_make(c, &(Tests){.stencil_func = D3D12_COMPARISON_FUNC_EQUAL}, EDGE / 2, EDGE, 1, 0);
}
static void mark_make(Cell *c) {
    if (behind_make(c, &(Tests){.func = nearer.func, .stencil_func = D3D12_COMPARISON_FUNC_ALWAYS, .replace = 1}, 0, EDGE / 2, 1, 0))
        expect(c, look_marks(0, top(c), OTHER_MARK, MARK));
}
// The depth is only read, and the stencil behind it is written: the two planes have a state of their own.
static void mark_record(Cell *c) {
    Image *m = c->image;
    const View v = top(c);
    const UINT writes = D3D12_RESOURCE_STATE_DEPTH_WRITE, reads = D3D12_RESOURCE_STATE_DEPTH_READ | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    slope_view(c, m, &v, 0, 1);
    for (UINT level = 0; level < m->levels; ++level)
        barrier(c->list, m->res, level, writes, reads);
    const D3D12_CPU_DESCRIPTOR_HANDLE depth = dsv(c, m, &v, D3D12_DSV_FLAG_READ_ONLY_DEPTH);
    open_seen(c, &depth);
    ID3D12GraphicsCommandList_OMSetStencilRef(c->list, OTHER_MARK);
    draw_behind(c);
    for (UINT level = 0; level < m->levels; ++level)
        barrier(c->list, m->res, level, reads, writes);
    look_at_all(c);
}
static void planes_make(Cell *c) { behind_make(c, NULL, 0, EDGE, 1, 1); }
static void stencil_seen_make(Cell *c) { behind_make(c, NULL, 0, EDGE, 0, 1); }
static void planes_record(Cell *c) {
    const View v = top(c);
    if (c->note[WITH_DEPTH])
        slope_view(c, c->image, &v, 0, 1);
    else
        clear_view(c, c->image, &v, flat_depth, 0, MARK);
    to(c, c->image, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    open_seen(c, NULL);
    draw_behind(c);
}

// ---- A depth that no program can read. The second pass finds what the first one left.

static void denied_make(Cell *c) {
    const UINT flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    if ((c->pso[0] = writes_depth(c)) && (c->pso[1] = tested(c, CODE(plain_f_ps), &(Tests){.func = D3D12_COMPARISON_FUNC_EQUAL})) &&
        make_image(c, c->image, c->view, shape_of(c->view, W_2D, 0, 1, flags, 0), NULL, 0))
        seen_image(c);
}
static void denied_record(Cell *c) {
    const View v = top(c);
    slope_view(c, c->image, &v, 0, 1);
    const D3D12_CPU_DESCRIPTOR_HANDLE depth = dsv(c, c->image, &v, 0);
    open_seen(c, &depth);
    draw_line(c, c->pso[1], 0, 1, (Now){.value = {1, 2, 3, 4}});
    bring(c, c->image + SEEN_BY);
}
static void denied_check(Cell *c) {
    const Image *m = c->image + SEEN_BY;
    const Value drawn = {.f = {1, 2, 3, 4}};
    UINT at[5] = {0}, got[4];
    Check k;
    if (!open_check(&k, c, W_value, blocks_in(m)))
        return;
    do {
        texel_of(m, at[0], at[1], 0, 0, got);
        lands(&k, at, m->f, got, &drawn, 0);
    } while (advance(m, at));
    close_check(&k, c);
}

// ---- The smallest and the largest depth of ever larger squares, as culling uses them

enum { STEPS = 4 };
static void pyramid_make(Cell *c) {
    if ((c->pso[0] = writes_depth(c)) && (c->pso[1] = compute(c, 0, CODE(down2_f_cs))) && depth_image(c, 0, W_2D, 1, 0)) {
        D3D12_RESOURCE_DESC desc = shape_of(DXGI_FORMAT_R32G32_FLOAT, W_2D, STEPS, 1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, 0);
        desc.Width = desc.Height = EDGE / 2;
        make_image(c, c->image + 1, desc.Format, desc, NULL, 0);
    }
}
static void pyramid_record(Cell *c) {
    Image *m = c->image, *out = m + 1;
    const View v = top(c), depth = plane_view(depth_view(c, W_2DA, 0, 0, 1), 0);
    const UINT reads = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, writes = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    slope_view(c, m, &v, 0, 1);
    to(c, m, reads);
    to(c, out, writes);
    for (UINT i = 0; i < STEPS; ++i) {
        const UINT first = table(c, AS_FLOAT);
        View next = {.form = DXGI_FORMAT_R32G32_FLOAT, .dim = W_2DA, .mip = i, .mips = 1, .count = 1, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        uav(first + ON_WRITE + ON_2DA, out, &next);
        if (i)
            --next.mip, srv(first + ON_2DA, out, &next);
        else
            srv(first + ON_2DA, m, &depth);
        Now now = {.op = 1, .dim = i > 0};
        size_of(out, i, now.size);
        use_table(c, first);
        dispatch(c, c->pso[1], &now, (now.size[0] + 3) / 4, (now.size[1] + 3) / 4, 1);
        barrier(c->list, out->res, i, writes, reads);
    }
    out->state = reads;
    bring(c, out);
}
static void pyramid_check(Cell *c) {
    const Image *out = c->image + 1;
    UINT at[5] = {0};
    Check k;
    if (!open_check(&k, c, W_value, blocks_in(out)))
        return;
    do {
        const UINT wide = 2u << at[3];              // Columns of the depth behind one texel
        const float want[2] = {line_at(0, 1, at[0] * wide, EDGE), line_at(0, 1, (at[0] + 1) * wide - 1, EDGE)};
        const float slack[2] = {depth_slack(c, want[0]), depth_slack(c, want[1])};
        Value got;
        texel_of(out, at[0], at[1], 0, at[3], got.u);
        near_to(&k, at, got.f, want, slack, 2);
    } while (advance(out, at));
    close_check(&k, c);
}

static const Work depth_works[] = {
    {"clear-load", clear_load_make, clear_load_record, looks_check},
    {"draw-load", draw_load_make, draw_look_record, looks_check},
    {"draw-point", draw_point_make, draw_look_record, looks_check},
    {"draw-compare", draw_compare_make, draw_look_record, looks_check},
    {"readonly-dsv-srv", readonly_make, readonly_record, seen_check},
    {"array5-compare", array_make, slices_record, looks_check},
    {"mip1-dsv-srv", second_level_make, second_level_record, looks_check},
    {"cube-compare", cube_make, slices_record, looks_check},
    {"to-buffer", to_buffer_make, depth_out_record, depth_out_check},
    {"from-buffer", depth_in_make, depth_in_record, depth_in_check},
    {"image-to-image", copied_make, copied_record, looks_check},
    {"discard-clear", clear_load_make, discard_clear_record, looks_check},
    {"minmax-pyramid", pyramid_make, pyramid_record, pyramid_check},
    {"deny-srv", denied_make, denied_record, denied_check},
    {"stencil-load-cs", stencil_load_make, clear_load_record, looks_check},
    {"stencil-load-ps", stencil_seen_make, planes_record, seen_check},
    {"stencil-to-buffer", to_buffer_make, stencil_out_record, stencil_out_check},
    {"stencil-from-buffer", stencil_in_make, stencil_in_record, stencil_in_check},
    {"readonly-depth-write-stencil", mark_make, mark_record, seen_check},
    {"decal-stencil-test", decal_make, readonly_record, seen_check},
    {"one-plane-copy", one_plane_make, one_plane_record, looks_check},
    {"both-planes-srv", planes_make, planes_record, seen_check}};
GROUP(depth);
#undef LAST_GROUP
#define LAST_GROUP &group_depth
