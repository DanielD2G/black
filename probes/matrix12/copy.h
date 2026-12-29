// Pictures on their way: from a buffer to every level, slice and plane and back, to an equal texture as a whole and by
// region, and into a texture with another format, where one block becomes one texel.
//
// The second texture holds another picture before anything is copied to it, so that a copy that never ran shows.

enum { ANOTHER = 40 };                              // Image.other: more than any slice.

// What `region` moves: a box of the first level, or a level of a depth format, which has to be copied whole.
typedef struct { D3D12_BOX box; UINT from, level, layer, to; } Move;
static Move move_of(const Image *m) {
    const int line = m->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D, volume = m->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    Move v = {.box = {4, 4, 0, 12, 12, 1}, .layer = m->layers - 1, .to = m->layers / 2};
    if (line)
        v.box = (D3D12_BOX){16, 0, 0, 48, 1, 1};
    if (volume)
        v.box.front = 2, v.box.back = 6;
    if (m->desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL) {
        UINT size[3];
        size_of(m, 1, size);
        v.box = (D3D12_BOX){0, 0, 0, size[0], size[1], 1}, v.level = 1;
    }
    return v;
}

static void copy_make(Cell *c) {
    Image *a = image_of(c), *b = c->image + 1;
    if (!a)
        return;
    D3D12_RESOURCE_DESC desc = a->desc;
    const Format *f = a->f;
    if (c->to) {
        f = formats + c->to;
        desc.Format = c->to;
        desc.Flags = f->name[0] == 'D' ? D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL : 0;
        if (f->wide != a->f->wide) {
            desc.Width = desc.Width / a->f->wide * f->wide, desc.Height = desc.Height / a->f->high * f->high;
            desc.MipLevels = (UINT16)levels_of(&desc);
        }
        if (desc.Flags && !c->toplane)
            a->f = formats + DXGI_FORMAT_D32_FLOAT; // Numbers that a depth can have.
    }
    make_image(c, b, 0, desc, NULL, 0);
    b->f = f, b->other = ANOTHER;
}

static void copy_cast(Cell *c, Image *a, Image *b) {
    if (a->f->wide == b->f->wide && a->f->parent == b->f->parent) {
        ID3D12GraphicsCommandList_CopyResource(c->list, b->res, a->res);
        return;
    }
    for (UINT level = 0; level < a->levels && level < b->levels; ++level) {
        const D3D12_TEXTURE_COPY_LOCATION from = in_image(a, sub_of(a, level, 0, c->plane)), at = in_image(b, sub_of(b, level, 0, c->toplane));
        ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &at, 0, 0, 0, &from, NULL);
    }
}
static void copy_record(Cell *c) {
    Image *a = c->image, *b = a + 1;
    fill(c, a);
    fill(c, b);
    if (asked(c, W_cast)) {
        to(c, a, D3D12_RESOURCE_STATE_COPY_SOURCE);
        copy_cast(c, a, b);
        bring(c, b);
        return;
    }
    bring(c, a);
    const Move v = move_of(a);
    for (UINT plane = 0; plane < a->f->planes; ++plane) {
        const D3D12_TEXTURE_COPY_LOCATION from = in_image(a, sub_of(a, v.level, v.layer, plane)), at = in_image(b, sub_of(b, 1, v.to, plane));
        ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &at, 0, 0, 0, &from, v.level ? NULL : &v.box);
    }
    bring(c, b);
    c->note[0] = (UINT)b->shown;
    to(c, b, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyResource(c->list, b->res, a->res);
    bring(c, b);
}

static void wanted_by_cast(const Cell *c, const UINT at[5], UINT want[4]) {
    const Image *a = c->image, *b = a + 1;
    const UINT there[5] = {at[0] / b->f->wide * a->f->wide, at[1] / b->f->high * a->f->high, at[2], at[3]};
    UINT raw[4];
    pattern_of(b, at, want);
    if (at[3] >= a->levels)
        return;
    pattern_of(a, there, raw);
    if (a->f->planes < 2 && b->f->planes < 2) {
        memcpy(want, raw, sizeof(raw));
        return;
    }
    const UINT value = c->plane ? get(raw, second_plane(a->f), 8) : raw[0];
    if (c->toplane)
        put(want, second_plane(b->f), 8, value);
    else
        want[0] = value;
}
static void wanted_by_region(const Image *a, const Image *b, const UINT at[5], UINT want[4]) {
    const Move v = move_of(a);
    const int volume = a->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const UINT there[5] = {at[0] + v.box.left, at[1] + v.box.top, volume ? at[2] + v.box.front : v.layer, v.level};
    if (at[3] == 1 && there[0] < v.box.right && there[1] < v.box.bottom && (volume ? there[2] < v.box.back : at[2] == v.to))
        pattern_of(a, there, want);
    else
        pattern_of(b, at, want);
}
static void copy_check(Cell *c) {
    const Image *a = c->image;
    Image *b = c->image + 1;
    const UINT last = (UINT)b->shown;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        const Image *m = word == W_buffer ? a : b;
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, blocks_in(m)))
            continue;
        UINT at[5] = {0}, mask[4];
        mask_of_image(m, mask);
        b->shown = word == W_region ? c->note[0] : last;
        do {
            UINT got[4], want[4];
            texel_of(m, at[0], at[1], at[2], at[3], got);
            if (word == W_cast)
                wanted_by_cast(c, at, want);
            else if (word == W_region)
                wanted_by_region(a, b, at, want);
            else
                pattern_of(a, at, want);
            same(&k, at, got, want, mask, 4);
        } while (advance(m, at));
        close_check(&k, c);
    }
}

static const Work copy_works[] = {{NULL, copy_make, copy_record, copy_check}};
GROUP(copy);
#undef LAST_GROUP
#define LAST_GROUP &group_copy
