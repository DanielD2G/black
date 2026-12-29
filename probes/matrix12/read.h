// Textures through every kind of read-only view, in a compute program: a load of each texel, a sample at its middle, a
// linear one a quarter of a texel further, the four texels of a gather, and both comparisons with a depth.
//
// Rules of the specification: 22.4.2 for the order of a gather, 5.8 for the clamp of a view, 19.1.3.3 for the components
// that a format lacks.

// Between two steps of all depth formats and of the values in the patterns.
static const float reference = .375f + 1 / 2048.f;

static UINT op_of(UINT word) {                      // As matrix.hlsl numbers them.
    static const UINT ops[] = {W_load, W_point, W_linear, W_gather, W_compare, W_gathercmp};
    UINT i = 0;
    while (i < COUNT(ops) - 1 && ops[i] != word)
        ++i;
    return i;
}
static int first_only(UINT word) { return op_of(word) >= 3; }   // It only sees the first level of a view.
static int is_cube(const View *v) { return v->dim == W_CUBE || v->dim == W_CUBEA; }

static UINT levels_seen(const Image *m, const View *v) { return v->mips ? v->mips : m->levels - v->mip; }
// Texels of a level of the view, as Now.size has them.
static void size_seen(const Image *m, const View *v, UINT level, UINT size[3]) {
    size_of(m, level, size);
    if (v->dim == W_1D || v->dim == W_2D)
        size[2] = 1;
    else if (v->dim == W_CUBE)
        size[2] = 6;
    else if (v->dim == W_CUBEA)
        size[2] = v->count ? 6 * v->count : (m->layers - v->slice) / 6 * 6;
    else if (v->dim != W_3D)
        size[2] = layers_in(m, v);
}
static UINT texels_seen(const Image *m, const View *v) {
    UINT size[3], total = 0;
    for (UINT i = 0; i < levels_seen(m, v); ++i)
        size_seen(m, v, v->mip + i, size), total += size[0] * size[1] * size[2];
    return total;
}
// Which texels an answer is compared for: the four of a gather go over the edge of a face, where cubes have rules of their own.
static int over_the_edge(const View *v, UINT word, const UINT size[3], UINT x, UINT y) {
    return is_cube(v) && (word == W_gather || word == W_gathercmp) && (x + 1 == size[0] || y + 1 == size[1]);
}

static Code read_code(const Cell *c, UINT word) {
    return word != W_load ? first_only(word) && word != W_gather ? CODE(compares_cs) : CODE(taps_cs) :
           c->open ? PICK(open, cs, as_of(c->view)) : PICK(load, cs, as_of(c->view));
}
static void read_make(Cell *c) {
    const Image *m = image_of(c);
    if (!m)
        return;
    const View v = view_of(c);
    for (UINT i = 0; i < c->checks; ++i)
        if (compute(c, c->check[i], read_code(c, c->check[i])))
            c->note[i] = results(c, 16 * texels_seen(m, &v));
}

static void read_record(Cell *c) {
    Image *m = c->image;
    const View v = view_of(c);
    const UINT as = as_of(c->view), all = table(c, as), at = register_of(v.dim);
    UINT single[16] = {0};
    fill(c, m);
    to(c, m, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    srv(all + at, m, &v);
    if (c->open) {
        const UINT first = open_table(c, as);
        srv(first + FAR_AWAY, m, &v);
        use_open_table(c, first);
    }
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        ID3D12PipelineState *pso = refused(c, word) ? NULL : compute(c, word, read_code(c, word));
        const float shift = word == W_gather || word == W_gathercmp || (word == W_linear && !is_cube(&v)) ? .25f : 0;
        Now now = {.op = op_of(word), .dim = at, .at = FAR_AWAY, .to = c->note[i], .value = {reference}, .more = {shift, shift, shift}};
        use_table(c, all);
        for (UINT level = 0; pso && level < levels_seen(m, &v); ++level) {
            size_seen(m, &v, v.mip + level, now.size);
            now.mip = level;
            if (first_only(word) && !c->clamp) {
                View one = v;
                one.mip += level, one.mips = 1, now.mip = 0;
                if (!single[level])
                    single[level] = table(c, as) + 1, srv(single[level] - 1 + at, m, &one);
                use_table(c, single[level] - 1);
            }
            dispatch_texels(c, pso, &now);
            now.to += 16 * now.size[0] * now.size[1] * now.size[2];
        }
    }
}

// ---- What each answer has to be

typedef struct { const Image *m; View v; UINT level, size[3]; } Seen;   // One level through a view.

// The value of a texel, whose place is held inside the level, and how far an answer may be from it.
static void one_texel(const Seen *s, UINT x, UINT y, UINT z, Value *v, float slack[4]) {
    const Format *f = s->m->f->id == s->v.form ? s->m->f : formats + s->v.form;
    const int volume = s->v.dim == W_3D;
    float from[4];
    x = x < s->size[0] ? x : s->size[0] - 1, y = y < s->size[1] ? y : s->size[1] - 1, z = z < s->size[2] ? z : s->size[2] - 1;
    texel(f, x, y, volume ? z : s->v.slice + z, s->level, v, from);
    mapped(s->v.map, integer(f), v);
    for (UINT c = 0; c < 4; ++c)
        slack[c] = (s->v.map >> 3 * c & 7) < 4 ? from[s->v.map >> 3 * c & 7] : 0;
}
// Weights of 3/4 and 1/4 along each axis, or for a cube only the middle of the texel.
static void linear_texel(const Seen *s, UINT x, UINT y, UINT z, Value *v, float slack[4]) {
    const Format *f = formats + s->v.form;
    const UINT axes = s->v.dim == W_3D ? 3 : s->v.dim == W_1D || s->v.dim == W_1DA ? 1 : 2, cube = is_cube(&s->v);
    double sum[4] = {0};
    float low[4], high[4], most[4] = {0};
    for (UINT i = 0; i < 1u << axes; ++i) {
        Value one;
        float away[4];
        double weight = 1;
        for (UINT k = 0; k < axes; ++k)
            weight *= cube ? !(i >> k & 1) : i >> k & 1 ? .25 : .75;
        one_texel(s, x + (i & 1), y + (i >> 1 & 1), z + (i >> 2 & 1), &one, away);
        for (UINT c = 0; c < 4; ++c) {
            sum[c] += weight * one.f[c];
            low[c] = i && low[c] < one.f[c] ? low[c] : one.f[c], high[c] = i && high[c] > one.f[c] ? high[c] : one.f[c];
            most[c] = most[c] > away[c] ? most[c] : away[c];
        }
    }
    for (UINT c = 0; c < 4; ++c) {                  // A filter has eight bits for its weights, 7.18.8.
        v->f[c] = (float)sum[c];
        slack[c] = most[c] + (high[c] - low[c]) / 256 + (f->code == PLAIN ? 2 * unit(f, c, v->f[c]) : 4 * most[c]) +
                   (f->code == BC6 ? 2.f / (1 << 24) : 0);  // The least step of a half.
    }
}
static void read_answer(const Seen *s, UINT word, UINT x, UINT y, UINT z, Value *v, float slack[4]) {
    static const UINT order[4][2] = {{0, 1}, {1, 1}, {1, 0}, {0, 0}};
    const int compares = word == W_compare || word == W_gathercmp;
    if (word == W_linear)
        linear_texel(s, x, y, z, v, slack);
    else if (word == W_gather || word == W_gathercmp)
        for (UINT c = 0; c < 4; ++c) {
            Value one;
            float away[4];
            one_texel(s, x + order[c][0], y + order[c][1], z, &one, away);
            v->u[c] = one.u[0], slack[c] = away[0];
        }
    else
        one_texel(s, x, y, z, v, slack);
    for (UINT c = 0; compares && c < 4; ++c) {
        v->f[c] = (word == W_gathercmp || !c) && reference >= v->f[c] ? 1 : 0;
        slack[c] = 0;
    }
}
static void read_check(Cell *c) {
    const Image *m = c->image;
    const View v = view_of(c);
    const Format *f = formats + c->view;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], levels = refused(c, word) ? 0 : levels_seen(m, &v);
        const UINT least = word == W_load ? 0 : (UINT)v.clamp;  // A sample goes no nearer than the clamp of the view.
        UINT total = 0;
        Seen s = {.m = m, .v = v};
        for (UINT level = 0; level < levels; ++level) {
            size_seen(m, &v, v.mip + level, s.size);
            const UINT edge = is_cube(&v) && (word == W_gather || word == W_gathercmp);
            total += (s.size[0] - edge) * (s.size[1] - edge) * s.size[2];
        }
        Check k;
        if (!levels || !open_check(&k, c, word, total))
            continue;
        const UINT *got = answer(c->note[i]);
        for (UINT level = 0; level < levels; ++level) {
            UINT size[3];
            const UINT seen = v.mip + level, closer = seen < least ? least - seen : 0;
            size_seen(m, &v, seen, size);
            s.level = seen + closer;
            size_seen(m, &v, s.level, s.size);
            for (UINT z = 0; z < size[2]; ++z)
                for (UINT y = 0; y < size[1]; ++y)
                    for (UINT x = 0; x < size[0]; ++x, got += 4) {
                        Value want;
                        float slack[4];
                        if (over_the_edge(&v, word, size, x, y))
                            continue;
                        read_answer(&s, word, x >> closer, y >> closer, z, &want, slack);
                        like(&k, (UINT[5]){x, y, z, seen, 0}, f, got, &want, slack);
                    }
        }
        close_check(&k, c);
    }
}

static const Work read_works[] = {{NULL, read_make, read_record, read_check}};
GROUP(read);
#undef LAST_GROUP
#define LAST_GROUP &group_read
