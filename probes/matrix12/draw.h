// Draws to targets of every format: to one level and one slice, over the picture that is there, and to several targets at
// once. All of each texture comes back, so that a neighbor of the level or of the slice shows when it was drawn to as well.

static const float exact = .6f, mixing = 1.5f;      // Steps of a format, for lands(). See 3.2.3.6 and 17.5.

// The numbers of `plain` are a line in x and one in y. They stay in the range of the format, whose own steps they rarely hit.
static void line_of(const Format *f, UINT word, const UINT size[3], Now *now) {
    static const float whole[2][4] = {{1, 2, 200, 2}, {-8, 5, 100, -2}}, rise[2][4] = {{1, 1, -1, 0}, {1, -1, -1, 0}};
    const UINT kind = kind_of(f), side = size[0] > size[1] ? size[0] : size[1];
    const int minus = kind == SINTS || kind == SNORM || (kind == FLOATS && f->part[0].bits > 11);
    float step = 1;
    while (step * (float)side > 1)
        step /= 2;
    for (UINT i = 0; i < 4; ++i) {
        float from = i < 2 ? step / 2 : 1 - step / 2, more = i < 2 ? step : -step;
        if (minus)
            from = 2 * from - 1, more *= 2;
        if (word == W_blend)                        // Alpha is a factor here, and there is room for the picture below.
            from = i < 3 ? from / 2 : .25f, more = i < 3 ? more / 2 : 0;
        if (integer(f))
            from = whole[minus][i], more = rise[minus][i] * (side > 16 ? .5f : 1);
        now->value[i] = from, now->more[i] = more;
    }
}
static Value on_line(const Now *now, const Format *f, UINT x, UINT y) {
    Value v;
    for (UINT i = 0; i < 4; ++i) {
        const float number = now->value[i] + now->more[i] * (float)(i & 1 ? y : x);
        if (integer(f))
            v.i[i] = (int)number;
        else
            v.f[i] = number;
    }
    return v;
}
// Two triangles over all of the viewport.
static void draw_over(Cell *c, ID3D12PipelineState *pso, Now *now) {
    float corners[6][4];
    square(corners, 0, 0, 1, 1, .5f, .5f, 1, 1);
    now->at = give(corners, sizeof(corners));
    draw(c, pso, now, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, 6);
}

// ---- One target

static void target_make(Cell *c) {
    if (!image_of(c))
        return;
    for (UINT i = 0; i < c->checks; ++i) {
        D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
        pipeline_of(c, &d);
        if (c->check[i] == W_blend) {
            D3D12_RENDER_TARGET_BLEND_DESC *b = d.BlendState.RenderTarget;
            b->BlendEnable = TRUE;
            b->SrcBlend = b->SrcBlendAlpha = D3D12_BLEND_ONE, b->DestBlend = b->DestBlendAlpha = D3D12_BLEND_SRC_ALPHA;
        }
        c->pso[i] = graphics(c, c->check[i], &d);
    }
}
static void target_record(Cell *c) {
    Image *m = c->image;
    const View v = view_of(c);
    for (UINT i = 0; i < c->checks; ++i) {
        Now now = {.op = 0};
        if (!c->pso[i])
            continue;
        fill(c, m);
        to(c, m, D3D12_RESOURCE_STATE_RENDER_TARGET);
        const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(c, m, &v);
        size_of(m, v.mip, now.size);
        line_of(m->f, c->check[i], now.size, &now);
        open_pass(c, 1, &color, NULL, now.size[0], now.size[1]);
        draw_over(c, c->pso[i], &now);
        bring(c, m);
        c->note[i] = (UINT)m->shown;
    }
}
static void target_check(Cell *c) {
    Image *m = c->image;
    const View v = view_of(c);
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        UINT at[5] = {0}, mask[4];
        Now now = {.op = 0};
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, blocks_in(m)))
            continue;
        m->shown = c->note[i];
        mask_of_image(m, mask);
        size_of(m, v.mip, now.size);
        line_of(m->f, word, now.size, &now);
        do {
            UINT got[4], old[4];
            texel_of(m, at[0], at[1], at[2], at[3], got);
            pattern_of(m, at, old);
            if (at[3] != v.mip || at[2] != v.slice) {       // No program names a slice, so only the first one of the view.
                same(&k, at, got, old, mask, 4);
                continue;
            }
            Value want = on_line(&now, m->f, at[0], at[1]), below;
            decode(m->f, old, at[0], &below);
            for (UINT n = 0; word == W_blend && n < 4; ++n)
                want.f[n] += below.f[n] * now.value[3];
            lands(&k, at, m->f, got, &want, word == W_blend ? mixing : exact);
        } while (advance(m, at));
        close_check(&k, c);
    }
}

// ---- Several targets

enum { PASS = 16 };                                 // Pixels of a side

static UINT bound(const Cell *c) { return c->bound ? c->bound : c->n; }
static int with(const Cell *c, UINT word) {
    for (UINT i = 0; i < bound(c); ++i)
        if (c->bind[i] == word)
            return 1;
    return 0;
}
static int programs_mix(const Cell *c) {
    for (UINT i = 0; i < c->n; ++i)
        if (c->rt[i] && integer(formats + c->rt[i]))
            return 1;
    return 0;
}
// The texture behind a target, NULL when there is none, and its view.
static Image *seen_by(Cell *c, UINT i, View *v) {
    const UINT how = c->bind[i];
    *v = (View){.form = how == W_bgra ? DXGI_FORMAT_B8G8R8A8_UNORM : c->rt[i] ? c->rt[i] : c->rt[0], .dim = W_2D, .count = 1};
    if (how == W_none || how == W_unwritten)
        return NULL;
    if (with(c, W_slice)) {                         // All of them are slices of one texture.
        v->dim = W_2DA, v->slice = i;
        return c->image;
    }
    v->mip = how == W_mip;
    return c->image + i;
}
static void several_make(Cell *c) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    pipeline_of(c, &d);
    d.PS = program(programs_mix(c) ? CODE(mixed_ps) : CODE(eight_ps));
    if (!(c->pso[0] = graphics(c, 0, &d)))
        return;
    for (UINT i = 0; i < bound(c); ++i) {
        View v;
        Image *m = seen_by(c, i, &v);
        if (!m || m->res)
            continue;
        D3D12_RESOURCE_DESC desc = shape_of(v.form, v.dim, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 0);
        if (c->bind[i] == W_half)
            desc.Width = desc.Height = PASS / 2;
        if (v.mip)                                  // The level is as large as the other targets.
            desc.Width = desc.Height = 2 * PASS, desc.MipLevels = 3;
        if (!make_image(c, m, v.form, desc, NULL, 0))
            return;
    }
}
static Now several_now(void) {
    return (Now){.size = {PASS, PASS, 1}, .value = {1 / 64.f, 1 / 64.f, 31 / 64.f, 31 / 64.f}, .more = {1 / 32.f, 1 / 32.f, -1 / 32.f, -1 / 32.f}};
}
static void several_record(Cell *c) {
    D3D12_CPU_DESCRIPTOR_HANDLE colors[8];
    Now now = several_now();
    for (UINT i = 0; i < COUNT(c->image); ++i)
        if (c->image[i].res) {
            fill(c, c->image + i);
            to(c, c->image + i, D3D12_RESOURCE_STATE_RENDER_TARGET);
        }
    for (UINT i = 0; i < bound(c); ++i) {
        View v;
        const Image *m = seen_by(c, i, &v);
        const D3D12_RENDER_TARGET_VIEW_DESC nothing = {.Format = v.form, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
        colors[i] = m ? rtv(c, m, &v) : cpu(&targets, c->bind[i] == W_none ? next(&targets, c, &c->targets, 1) : CELLS * TARGETS);
        if (c->bind[i] == W_none)
            ID3D12Device_CreateRenderTargetView(device, NULL, &nothing, colors[i]);
    }
    open_pass(c, bound(c), colors, NULL, PASS, PASS);
    draw_over(c, c->pso[0], &now);
    for (UINT i = 0; i < COUNT(c->image); ++i)
        if (c->image[i].res)
            bring(c, c->image + i);
}
// What target i gets from `eight` or from `mixed`.
static Value several_color(const Cell *c, UINT i, UINT x, UINT y) {
    const Now now = several_now();
    Value v;
    for (UINT n = 0; n < 4; ++n) {
        const float number = now.value[n] + now.more[n] * (float)(n & 1 ? y : x);
        if (integer(formats + c->rt[i]))
            v.i[n] = (int)(16 * number);
        else
            v.f[n] = number + (programs_mix(c) ? 0 : (float)i / 16);
    }
    return v;
}
static void several_check(Cell *c) {
    const int loose = with(c, W_bgra);              // Undefined, only the process has to go on.
    const UINT common = with(c, W_half) ? PASS / 2 : PASS;  // What lies outside of one of the targets is open.
    UINT total = 0;
    Check k;
    for (UINT i = 0; !loose && i < COUNT(c->image); ++i)
        if (c->image[i].res)
            total += common < PASS ? common * common : blocks_in(c->image + i);
    if (!open_check(&k, c, W_write, total))
        return;
    for (UINT i = 0; !loose && i < COUNT(c->image); ++i) {
        const Image *m = c->image + i;
        UINT at[5] = {0}, mask[4];
        if (!m->res)
            continue;
        mask_of_image(m, mask);
        do {
            UINT got[4], old[4], hit = 8;
            if (common < PASS && (at[0] >= common || at[1] >= common))
                continue;
            at[4] = i;
            for (UINT t = 0; t < bound(c) && t < c->n; ++t) {
                View v;
                if (seen_by(c, t, &v) == m && c->rt[t] && v.mip == at[3] && v.slice == at[2])
                    hit = t;
            }
            texel_of(m, at[0], at[1], at[2], at[3], got);
            pattern_of(m, at, old);
            if (hit < 8) {
                const Value want = several_color(c, hit, at[0], at[1]);
                lands(&k, at, m->f, got, &want, exact);
            } else
                same(&k, at, got, old, mask, 4);
        } while (advance(m, at));
    }
    close_check(&k, c);
}

static void draw_make(Cell *c) { (c->res ? target_make : several_make)(c); }
static void draw_record(Cell *c) { (c->res ? target_record : several_record)(c); }
static void draw_check(Cell *c) { (c->res ? target_check : several_check)(c); }

static const Work draw_works[] = {{NULL, draw_make, draw_record, draw_check}};
GROUP(draw);
#undef LAST_GROUP
#define LAST_GROUP &group_draw
