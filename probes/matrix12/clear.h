// Clears through every kind of view. The texture gets its picture again before each of them, and all of it comes back: the
// new value where the view and its rectangles are, the old bits everywhere else.

enum { CLEAR_FIRST = 16, CLEAR_COUNT = 32, STENCIL = 0x5a };    // The elements that the view of a buffer has, of 64.
static const float clear_depth = .375f;
// Over the range of small components: ClearUnorderedAccessViewUint keeps the low bits of each number. As floats of any size
// none of them is a NaN.
static const Value clear_words = {{0x40d13456, 0x41e24579, 0x42f3569a, 0x431467bf}};
// Four different numbers: with equal ones a wrong component would not show.
static Value clear_color(const Format *f) {
    return integer(f) ? (Value){.u = {1, 2, 3, 4}} : (Value){.f = {.2f, .4f, .6f, .8f}};
}

// The bits that they leave. A clear holds whole numbers in the range of the format: 4 becomes 3 in two bits. See 5.2.3.3.
static void clear_bits(const Format *f, UINT raw[4]) {
    Value color = clear_color(f);
    for (UINT k = 0; integer(f) && k < 4; ++k)
        color.u[k] = color.u[k] > ones(f->part[k].bits) ? ones(f->part[k].bits) : color.u[k];
    encode(f, &color, raw);
}

// The view and the rectangles of a check. Zero rectangles are all of the view.
static UINT area_of(const Cell *c, UINT word, const Image *m, View *v, D3D12_RECT rects[2]) {
    *v = view_of(c);
    switch (word) {
    case W_rect:
        v->mip = m->levels > 1;
        if (m->layers > 1)
            v->slice = 1, v->count = 1;
        rects[0] = (D3D12_RECT){1, 1, 3, 4}, rects[1] = (D3D12_RECT){4, 2, 7, 8};
        if (m->desc.Height == 1)
            rects[0].top = rects[1].top = 0, rects[0].bottom = rects[1].bottom = 1;
        return 2;
    case W_slice:
        v->mip = 1, v->slice = 2, v->count = 1;
        break;
    case W_float:                                   // `uint` has all of the first level, this one a part of the second.
        v->mip = 1, v->slice = 1, v->count = 2;
        break;
    }
    return 0;
}
static int inside(const Image *m, const View *v, UINT count, const D3D12_RECT *rects, const UINT at[5]) {
    if (at[3] != v->mip || at[2] < v->slice || at[2] >= v->slice + layers_in(m, v))
        return 0;
    for (UINT i = 0; i < count; ++i)
        if (at[0] >= (UINT)rects[i].left && at[0] < (UINT)rects[i].right && at[1] >= (UINT)rects[i].top && at[1] < (UINT)rects[i].bottom)
            return 1;
    return !count;
}
static UINT planes_of(const Cell *c, UINT word) {   // D3D12_CLEAR_FLAGS
    return word == W_depth ? D3D12_CLEAR_FLAG_DEPTH : word == W_stencil ? D3D12_CLEAR_FLAG_STENCIL :
           D3D12_CLEAR_FLAG_DEPTH | (formats[c->view].planes > 1 ? D3D12_CLEAR_FLAG_STENCIL : 0);
}

static void clear_make(Cell *c) {
    if (c->dim == W_BUFFER)
        make_buffer(c, c->image, c->view, 64 * formats[c->view].bytes, c->flags);
    else
        image_of(c);
}
static void clear_record(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        const int whole = integer(m->f);
        View v;
        D3D12_RECT rects[2];
        const UINT count = area_of(c, word, m, &v, rects);
        const Value color = clear_color(m->f);
        if (c->dim == W_BUFFER)
            fill_buffer(c, m);
        else
            fill(c, m);
        if (c->how == W_rtv) {
            float numbers[4];
            for (UINT k = 0; k < 4; ++k)
                numbers[k] = whole ? (float)color.u[k] : color.f[k];
            to(c, m, D3D12_RESOURCE_STATE_RENDER_TARGET);
            ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, rtv(c, m, &v), numbers, count, rects);
        } else if (c->how == W_dsv) {
            to(c, m, D3D12_RESOURCE_STATE_DEPTH_WRITE);
            ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, dsv(c, m, &v, 0), planes_of(c, word), clear_depth, STENCIL, count, rects);
        } else {
            const D3D12_UNORDERED_ACCESS_VIEW_DESC d = c->dim == W_BUFFER ? buffer_uav_desc(c->view, 0, CLEAR_FIRST, CLEAR_COUNT) : uav_desc(m, &v);
            to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            clear_uav(c, m->res, &d, word == W_uint ? &clear_words : &color, word == W_float, 0, NULL);
        }
        if (c->dim == W_BUFFER)
            bring_buffer(c, m);
        else
            bring(c, m);
        c->note[i] = (UINT)m->shown;
    }
}

// What the clear leaves of the bits that were there.
static void cleared(const Cell *c, UINT word, const Format *f, UINT raw[4]) {
    if (c->how == W_dsv) {
        if (planes_of(c, word) & D3D12_CLEAR_FLAG_DEPTH)
            put(raw, f->part[0].at, f->part[0].bits, part_bits(f, 0, clear_depth));
        if (planes_of(c, word) & D3D12_CLEAR_FLAG_STENCIL)
            put(raw, f->part[1].at, f->part[1].bits, STENCIL);
    } else if (word == W_uint) {
        for (UINT k = 0; k < 4; ++k)
            if (f->part[k].kind)
                put(raw, f->part[k].at, f->part[k].bits, clear_words.u[k]);
    } else
        clear_bits(f, raw);
}
static void clear_check(Cell *c) {
    Image *m = c->image;
    const int line = c->dim == W_BUFFER;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, line ? elements_in(m) : blocks_in(m)))
            continue;
        View v;
        D3D12_RECT rects[2];
        const UINT count = area_of(c, word, m, &v, rects);
        UINT at[5] = {0}, mask[4], got[4], want[4];
        m->shown = c->note[i];
        mask_of_image(m, mask);
        do {
            pattern_of(m, at, want);
            if (line)
                element_of(m, at[0], got);
            else
                texel_of(m, at[0], at[1], at[2], at[3], got);
            if (line ? at[0] < CLEAR_FIRST || at[0] >= CLEAR_FIRST + CLEAR_COUNT : !inside(m, &v, count, rects, at)) {
                same(&k, at, got, want, mask, 4);
                continue;
            }
            cleared(c, word, m->f, want);
            if (word == W_uint)
                same(&k, at, got, want, mask, 4);
            else
                nearly(&k, at, m->f, got, want, 1);
        } while (line ? ++at[0] < elements_in(m) : (UINT)advance(m, at));
        close_check(&k, c);
    }
}

static const Work clear_works[] = {{NULL, clear_make, clear_record, clear_check}};
GROUP(clear);
#undef LAST_GROUP
#define LAST_GROUP &group_clear
