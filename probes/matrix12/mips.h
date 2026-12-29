// The levels of a texture, each one made from the level above it: a program reads one and writes the next one of the same
// texture, which are in different states at that moment. What a level must hold comes from the level above as it came back, so
// that one wrong level does not make the others wrong.

// ---- One step

static UINT steps_as(const Cell *c) { return !strcmp(c->key + strlen(c->key) - 6, "minmax"); }     // `op` of the programs
static int drawn(const Cell *c) { return c->flags == D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET; }
static const Format *written_as(const Cell *c) { return formats + (c->to ? c->to : c->view); }

// Every slice of one level.
static void level_to(Cell *c, const Image *m, UINT level, UINT before, UINT after) {
    for (UINT i = 0; i < m->layers; ++i)
        barrier(c->list, m->res, sub_of(m, level, i, 0), before, after);
}

static void mips_make(Cell *c) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    if (!image_of(c))
        return;
    if (drawn(c)) {
        pipeline_of(c, &d);
        d.PS = program(CODE(texel_ps));
        c->pso[0] = graphics(c, 0, &d);
    } else
        c->pso[0] = compute(c, 0, c->dim == W_3D ? CODE(down3_cs) : kind_of(written_as(c)) == UNORM ? CODE(down2_unorm_cs) : CODE(down2_f_cs));
}
static void mips_record(Cell *c) {
    Image *m = c->image;
    const UINT shape = c->dim == W_3D ? W_3D : drawn(c) ? W_2D : W_2DA, at = register_of(shape);
    const UINT reads = drawn(c) ? D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE : D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    const UINT writes = drawn(c) ? D3D12_RESOURCE_STATE_RENDER_TARGET : D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    fill(c, m);
    to(c, m, reads);
    for (UINT level = 1; level < m->levels; ++level) {
        const UINT first = table(c, AS_FLOAT);
        const View above = {.form = c->view, .dim = shape, .mip = level - 1, .mips = 1, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        const View next = {.form = written_as(c)->id, .dim = shape, .mip = level};
        Now now = {.op = steps_as(c), .dim = m->f->part[1].kind != NOTHING};
        size_of(m, level, now.size);
        srv(first + at, m, &above);
        level_to(c, m, level, reads, writes);
        use_table(c, first);
        if (drawn(c)) {
            const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(c, m, &next);
            open_pass(c, 1, &color, NULL, now.size[0], now.size[1]);
            draw_over(c, c->pso[0], &now);
        } else {
            uav(first + ON_WRITE + at, m, &next);
            dispatch(c, c->pso[0], &now, (now.size[0] + 3) / 4, (now.size[1] + 3) / 4, c->dim == W_3D ? (now.size[2] + 3) / 4 : now.size[2]);
        }
        level_to(c, m, level, writes, reads);
    }
    bring(c, m);
}

// ---- What each level has to be

typedef struct { Value mean; float low[4], high[4]; } Above;
// The texels of the level above that become one. A volume that is one texel deep has none behind it: a load there gives zeros.
static Above above_of(const Image *m, const UINT at[5]) {
    const int volume = m->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const UINT count = volume ? 8 : 4;
    double sum[4] = {0};
    UINT size[3];
    Above a;
    size_of(m, at[3] - 1, size);
    for (UINT i = 0; i < count; ++i) {
        const UINT z = volume ? 2 * at[2] + (i >> 2) : at[2];
        UINT raw[4];
        Value v = {{0}};
        if (z < size[2]) {
            texel_of(m, 2 * at[0] + (i & 1), 2 * at[1] + (i >> 1 & 1), z, at[3] - 1, raw);
            decode(m->f, raw, 0, &v);
        }
        for (UINT k = 0; k < 4; ++k) {
            sum[k] += v.f[k];
            a.low[k] = i && a.low[k] < v.f[k] ? a.low[k] : v.f[k], a.high[k] = i && a.high[k] > v.f[k] ? a.high[k] : v.f[k];
        }
    }
    for (UINT k = 0; k < 4; ++k)
        a.mean.f[k] = (float)(sum[k] / count);
    return a;
}
static void mips_check(Cell *c) {
    const Image *m = c->image;
    const Format *f = written_as(c);
    UINT at[5] = {0}, mask[4];
    Check k;
    if (!open_check(&k, c, W_chain, blocks_in(m)))
        return;
    mask_of_image(m, mask);
    do {
        UINT got[4], old[4];
        texel_of(m, at[0], at[1], at[2], at[3], got);
        if (!at[3]) {
            pattern_of(m, at, old);
            same(&k, at, got, old, mask, 4);
            continue;
        }
        const Above a = above_of(m, at);
        if (steps_as(c)) {
            const Value ends = {.f = {a.low[0], a.high[1], 0, 1}};
            lands(&k, at, f, got, &ends, exact);
        } else if (drawn(c)) {                      // A filter has eight bits for its weights, 7.18.8.
            Value is;
            float slack[4];
            decode(f, got, 0, &is);
            for (UINT n = 0; n < 4; ++n)
                slack[n] = (a.high[n] - a.low[n]) / 256 + 1.1f * unit(f, n, a.mean.f[n]);
            near_to(&k, at, is.f, a.mean.f, slack, 4);
        } else
            lands(&k, at, f, got, &a.mean, exact);
    } while (advance(m, at));
    close_check(&k, c);
}

static const Work mips_works[] = {{NULL, mips_make, mips_record, mips_check}};
GROUP(mips);
#undef LAST_GROUP
#define LAST_GROUP &group_mips
