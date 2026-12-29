// Textures with several samples for each texel: a clear reaches all of them, a program reads each one alone, and a resolve
// makes one number out of them. A draw gives every sample another color, so that a wrong one shows. The samples of a depth
// have the slope at their standard places, 19.2.4.

// In sixteenths of a pixel from its middle.
static const int two_places[2] = {4, -4}, four_places[4] = {-2, 6, -6, 2};

static int is_depth(const Cell *c) { return c->flags == D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL; }
static const Format *resolved_as(const Cell *c) { return formats + (c->to ? c->to : c->view); }
// The color of a slice, a line in x, in y and in the samples.
static Now sampled_now(const Cell *c, UINT slice) {
    const UINT room[3] = {c->count > 4 ? 64 : 32, 1, 1};
    Now now = {.op = 0};
    line_of(formats + c->view, W_load, room, &now);
    for (UINT i = 0; i < 4; ++i)
        now.value[i] += now.more[i] * (float)slice / 2;
    return now;
}

static Code sampled_code(const Cell *c) { return PICK(sampled, ps, as_of(c->view)); }
static Code samples_code(const Cell *c) { return is_depth(c) ? CODE(ms_f_cs) : PICK(ms, cs, as_of(c->view)); }
static void msaa_make(Cell *c) {
    Image *m = image_of(c);
    if (!m)
        return;
    if (is_depth(c))
        c->pso[0] = writes_depth(c);
    else if (!asked(c, W_clear)) {
        D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
        pipeline_of(c, &d);
        d.PS = program(sampled_code(c));
        c->pso[0] = graphics(c, 0, &d);
    }
    for (UINT i = 0; i < c->checks; ++i) {
        if (c->check[i] == W_clear || c->check[i] == W_load) {
            if (compute(c, c->check[i], samples_code(c)))
                c->note[i] = results(c, 16 * 16 * 16 * c->count * m->layers);
        } else if (!c->image[1].res)
            make_image(c, c->image + 1, resolved_as(c)->id, shape_of(c->to ? c->to : c->res, c->dim, 1, 1, is_depth(c) ? c->flags : 0, 0), NULL, 0);
    }
}

// Every sample of every slice.
static void load_samples(Cell *c, UINT word, UINT room) {
    Image *m = c->image;
    const UINT at = c->dim == W_2DA ? ON_MSA : ON_MS, first = table(c, as_of(c->view));
    View v = {.form = c->view + is_depth(c), .dim = c->dim, .mips = 1, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    srv(first + at, m, &v);
    to(c, m, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    use_table(c, first);
    for (UINT slice = 0; slice < m->layers; ++slice) {
        const Now now = {.size = {16, 16, c->count}, .dim = register_of(c->dim), .at = slice, .to = room + 16 * 16 * 16 * c->count * slice};
        dispatch_texels(c, compute(c, word, samples_code(c)), &now);
    }
}
// `mode` moves a part of the texture to another place.
static const D3D12_RECT part_of_all = {4, 2, 12, 10};
enum { PART_X = 1, PART_Y = 3 };
static void resolve_all(Cell *c, UINT word) {
    Image *m = c->image, *one = m + 1;
    const UINT mode = c->mode ? c->mode : is_depth(c) ? word : 0, form = resolved_as(c)->id;
    if (is_depth(c)) {
        const View v = top(c);
        clear_view(c, one, &v, .75f, 0, 0);
    } else
        fill(c, one);
    to(c, m, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    to(c, one, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    if (mode) {
        ID3D12GraphicsCommandList1 *list = NULL;
        const HRESULT hr = ID3D12GraphicsCommandList_QueryInterface(c->list, &IID_ID3D12GraphicsCommandList1, (void **)&list);
        if (!got(c, word, hr, list, "QueryInterface"))
            return;
        ID3D12GraphicsCommandList1_ResolveSubresourceRegion(list, one->res, 0, is_depth(c) ? 0 : PART_X, is_depth(c) ? 0 : PART_Y, m->res, 0,
            is_depth(c) ? NULL : (D3D12_RECT *)&part_of_all, form,
            mode == W_min ? D3D12_RESOLVE_MODE_MIN : mode == W_max ? D3D12_RESOLVE_MODE_MAX : D3D12_RESOLVE_MODE_AVERAGE);
        ID3D12GraphicsCommandList1_Release(list);
    } else
        for (UINT slice = 0; slice < m->layers; ++slice)
            ID3D12GraphicsCommandList_ResolveSubresource(c->list, one->res, slice, m->res, slice, form);
    bring_plane(c, one, 0);
}
static void msaa_record(Cell *c) {
    Image *m = c->image;
    if (is_depth(c)) {
        const View v = top(c);
        slope_view(c, m, &v, 0, 1);
    } else
        for (UINT slice = 0; slice < m->layers; ++slice) {
            const View v = {.form = c->view, .dim = c->dim, .slice = slice, .count = 1};
            const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(c, m, &v);
            const Value numbers = clear_color(m->f);
            Value clear;
            for (UINT i = 0; i < 4; ++i)
                clear.f[i] = integer(m->f) ? (float)numbers.u[i] : numbers.f[i];
            to(c, m, D3D12_RESOURCE_STATE_RENDER_TARGET);
            ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, color, clear.f, 0, NULL);
            if (!c->pso[0])
                continue;
            Now now = sampled_now(c, slice);
            open_pass(c, 1, &color, NULL, 16, 16);
            draw_over(c, c->pso[0], &now);
        }
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        if (refused(c, word))
            continue;
        if (word == W_clear || word == W_load)
            load_samples(c, word, c->note[i]);
        else
            resolve_all(c, word), c->note[i] = (UINT)c->image[1].shown;
    }
}

// What a sample holds, as a program sees it.
static Value sample_of(const Cell *c, UINT x, UINT y, UINT slice, UINT sample) {
    const Format *f = formats + c->view;
    UINT raw[4];
    Value v = {{0}};
    if (is_depth(c)) {
        v.f[0] = line_at(0, 1, x, 16) + (float)(c->count > 2 ? four_places : two_places)[sample] / 256, v.f[3] = 1;
        return v;
    }
    if (c->pso[0]) {
        const Now now = sampled_now(c, slice);
        v = on_line(&now, f, x + 5 * sample, y + 5 * sample);
        encode(f, &v, raw);
    } else
        clear_bits(f, raw);
    decode(f, raw, 0, &v);
    return v;
}
static void check_samples(const Cell *c, Check *k, UINT room) {
    const Image *m = c->image;
    const UINT *is = answer(room);
    for (UINT n = 0; n < 16 * 16 * c->count * m->layers; ++n, is += 4) {
        const UINT at[5] = {n % 16, n / 16 % 16, n / 256 / c->count, 0, n / 256 % c->count};
        const Value want = sample_of(c, at[0], at[1], at[2], at[4]);
        float slack[4] = {0};
        for (UINT i = 0; i < 4; ++i)
            slack[i] = is_depth(c) ? i ? 0 : depth_slack(c, want.f[0]) : 1.1f * unit(m->f, i, want.f[i]);
        like(k, at, is_depth(c) ? formats + DXGI_FORMAT_R32_FLOAT : m->f, is, &want, slack);
    }
}
// The number that a resolve makes, or 0 where it leaves the old one.
static int resolved(const Cell *c, UINT mode, const UINT at[5], Value *v) {
    UINT x = at[0], y = at[1], raw[4];
    double sum[4] = {0};
    if (c->mode) {
        x += (UINT)part_of_all.left - PART_X, y += (UINT)part_of_all.top - PART_Y;
        if (x < (UINT)part_of_all.left || x >= (UINT)part_of_all.right || y < (UINT)part_of_all.top || y >= (UINT)part_of_all.bottom)
            return 0;
    }
    for (UINT s = 0; s < c->count; ++s) {
        Value one = sample_of(c, x, y, at[2], s);
        if (c->to)                                  // The mean is one of linear numbers, 5.7.
            encode(formats + c->view, &one, raw), decode(resolved_as(c), raw, 0, &one);
        for (UINT i = 0; i < 4; ++i) {
            sum[i] += one.f[i] / c->count;
            v->f[i] = !s || (mode == W_min ? one.f[i] < v->f[i] : one.f[i] > v->f[i]) ? one.f[i] : v->f[i];
        }
    }
    for (UINT i = 0; mode != W_min && mode != W_max && i < 4; ++i)
        v->f[i] = (float)sum[i];
    return 1;
}
static void msaa_check(Cell *c) {
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], mode = c->mode ? c->mode : word;
        const int loads = word == W_clear || word == W_load;
        Image *one = c->image + 1;
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, loads ? 256 * c->count * c->image->layers : blocks_in(one)))
            continue;
        if (loads) {
            check_samples(c, &k, c->note[i]);
            close_check(&k, c);
            continue;
        }
        UINT at[5] = {0}, mask[4];
        one->shown = c->note[i];
        mask_of_image(one, mask);
        do {
            UINT got[4], old[4];
            Value want;
            texel_of(one, at[0], at[1], at[2], 0, got);
            if (!resolved(c, mode, at, &want)) {
                pattern_of(one, at, old);
                same(&k, at, got, old, mask, 4);
            } else if (is_depth(c)) {
                const float z = part_value(one->f, 0, plane_bits(one->f, 0, got)), slack = depth_slack(c, want.f[0]);
                near_to(&k, at, &z, want.f, &slack, 1);
            } else
                lands(&k, at, one->f, got, &want, mixing);
        } while (advance(one, at));
        close_check(&k, c);
    }
}

static const Work msaa_works[] = {{NULL, msaa_make, msaa_record, msaa_check}};
GROUP(msaa);
#undef LAST_GROUP
#define LAST_GROUP &group_msaa
