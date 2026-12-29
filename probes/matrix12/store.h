// Textures through writable views: a load, a store of another picture, and each atomic operation. All of the texture comes
// back, so that a neighbor of the level or of the slices that the view does not have shows when it was written too.

enum { OTHERS = 80 };                               // Slices behind the picture: the values that a store brings.

// Atomic operations, as matrix.hlsl numbers them.
static const UINT atomics[] = {W_exchange, W_add, W_min, W_max, W_and, W_or, W_xor, W_compare};
static int atomic_of(UINT word) {                   // -1 for the other checks
    for (UINT i = 0; i < COUNT(atomics); ++i)
        if (atomics[i] == word)
            return (int)i;
    return -1;
}
static UINT changed(int op, int sign, UINT old, UINT v, UINT expected) {
    const int less = sign ? (int)v < (int)old : v < old;
    switch (op) {
    case 1: return old + v;
    case 2: return less ? v : old;
    case 3: return less ? old : v;
    case 4: return old & v;
    case 5: return old | v;
    case 6: return old ^ v;
    case 7: return old == expected ? v : old;
    }
    return v;
}

// The texel of the resource behind one of the view.
static void place_in(const View *v, UINT x, UINT y, UINT z, UINT at[5]) {
    at[0] = x, at[1] = y, at[2] = z + v->slice, at[3] = v->mip, at[4] = 0;
}
static void size_written(const Image *m, const View *v, UINT size[3]) {
    size_of(m, v->mip, size);
    size[2] = v->dim == W_1D || v->dim == W_2D ? 1 : layers_in(m, v);
}
static UINT texels_of(const UINT size[3]) { return size[0] * size[1] * size[2]; }
static void brought(const Image *m, const UINT at[5], UINT raw[4]) {
    pattern(m->f, at[0], at[1], at[2] + OTHERS, at[3], raw);
}

// The variant of store or fetch: the program says of a normalized format that it is one.
#define PICK_WRITE(name, f) (kind_of(f) == UNORM ? CODE(name##_unorm_cs) : kind_of(f) == SNORM ? CODE(name##_snorm_cs) : \
                             PICK(name, cs, as_of((f)->id)))
static Code store_code(const Cell *c, UINT word) {
    const Format *f = formats + c->view;
    return word == W_store ? PICK_WRITE(store, f) : word == W_load ? PICK_WRITE(fetch, f) : PICK(atomic, cs, as_of(c->view));
}
static void store_make(Cell *c) {
    const Image *m = image_of(c);
    if (!m)
        return;
    const View v = view_of(c);
    UINT size[3];
    size_written(m, &v, size);
    for (UINT i = 0; i < c->checks; ++i)
        if (compute(c, c->check[i], store_code(c, c->check[i])) && c->check[i] != W_store)
            c->note[i] = results(c, (c->check[i] == W_load ? 16 : 4) * texels_of(size));
}
static void store_record(Cell *c) {
    Image *m = c->image;
    const View v = view_of(c);
    const UINT first = table(c, as_of(c->view));
    Now now = {.dim = register_of(v.dim)};
    size_written(m, &v, now.size);
    now.at = (UINT)take(&used.upload, 16 * texels_of(now.size));
    for (UINT i = 0; i < texels_of(now.size); ++i) {    // What a store or an atomic operation brings.
        UINT at[5], raw[4];
        Value value;
        place_in(&v, i % now.size[0], i / now.size[0] % now.size[1], i / now.size[0] / now.size[1], at);
        brought(m, at, raw);
        decode(m->f, raw, at[0], &value);
        memcpy(up + now.at + 16 * i, value.u, 16);
    }
    uav(first + ON_WRITE + now.dim, m, &v);
    use_table(c, first);
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        ID3D12PipelineState *pso = refused(c, word) ? NULL : compute(c, word, store_code(c, word));
        const int op = atomic_of(word);
        if (!pso)
            continue;
        fill(c, m);
        if (op >= 0) {                              // The value that one of the texels has, and none of the others.
            UINT at[5], raw[4];
            place_in(&v, 5, now.size[1] / 2, now.size[2] / 2, at);
            pattern_of(m, at, raw);
            now.op = (UINT)op, now.mip = raw[0];
        }
        now.to = c->note[i];
        to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        dispatch_texels(c, pso, &now);
        if (word == W_load)
            continue;
        bring(c, m);
        c->note[i + CHECKS] = (UINT)m->shown;
    }
}

static void store_check(Cell *c) {
    Image *m = c->image;
    const View v = view_of(c);
    const Format *f = formats + c->view;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        const int op = atomic_of(word);
        UINT size[3], at[5] = {0}, mask[4], expected[4];
        Check k;
        if (refused(c, word))
            continue;
        size_written(m, &v, size);
        const UINT texels = texels_of(size), *got = answer(c->note[i]);
        if (!open_check(&k, c, word, word == W_load ? texels : blocks_in(m)))
            continue;
        for (UINT n = 0; word == W_load && n < texels; ++n) {
            Value want;
            float slack[4];
            place_in(&v, n % size[0], n / size[0] % size[1], n / size[0] / size[1], at);
            texel(f, at[0], at[1], at[2], at[3], &want, slack);
            like(&k, at, f, got + 4 * n, &want, slack);
        }
        if (word != W_load) {
            place_in(&v, 5, size[1] / 2, size[2] / 2, at);
            pattern_of(m, at, expected);
            memset(at, 0, sizeof(at));
            mask_of_image(m, mask);
            m->shown = c->note[i + CHECKS];
            do {
                UINT is[4], old[4], other[4];
                texel_of(m, at[0], at[1], at[2], at[3], is);
                pattern_of(m, at, old);
                brought(m, at, other);
                if (at[3] != v.mip || at[2] < v.slice || at[2] >= v.slice + size[2])
                    same(&k, at, is, old, mask, 4);
                else if (op < 0)
                    nearly(&k, at, f, is, other, kind_of(f) != FLOATS);
                else {                              // The new value, and the old one that the program got.
                    const UINT there = at[0] + size[0] * (at[1] + size[1] * (at[2] - v.slice));
                    same(&k, at, (UINT[2]){is[0], got[there]},
                         (UINT[2]){changed(op, kind_of(f) == SINTS, old[0], other[0], expected[0]), old[0]}, NULL, 2);
                }
            } while (advance(m, at));
        }
        close_check(&k, c);
    }
}

static const Work store_works[] = {{NULL, store_make, store_record, store_check}};
GROUP(store);
#undef LAST_GROUP
#define LAST_GROUP &group_store
