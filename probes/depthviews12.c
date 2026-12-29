// A few value checks that must pass even when the full matrix still has gaps.
#define entry matrix_entry
#include "matrix12.c"
#undef entry

// The copy destination is sampled but cannot be bound as a depth attachment.
static void sampled_copy_make(Cell *c) {
    D3D12_RESOURCE_DESC desc = shape_of(formats[c->view].parent, W_2D, 1, 1, 0, 0);
    if ((c->pso[0] = writes_depth(c)) && depth_image(c, 0, W_2D, 1, 1) &&
        make_image(c, c->image + 1, c->view, desc, NULL, 0) &&
        expect(c, look_slope(1, plane_view(top(c), 0), W_load)))
        expect(c, look_marks(1, top(c), 0, 0));
}

static void sampled_copy_record(Cell *c) {
    Image *from = c->image, *at = from + 1;
    const View v = top(c);
    slope_view(c, from, &v, 0, 1);
    to(c, from, D3D12_RESOURCE_STATE_COPY_SOURCE);
    to(c, at, D3D12_RESOURCE_STATE_COPY_DEST);
    const D3D12_TEXTURE_COPY_LOCATION src = in_image(from, 0), dst = in_image(at, 0);
    ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &dst, 0, 0, 0, &src, NULL);
    look_at_all(c);
}

static void first_make(Cell *c) {
    if (depth_image(c, 0, W_2D, 1, c->vmip + 1) &&
        expect(c, look_flat(0, plane_view(top(c), 0), 0)))
        expect(c, look_marks(0, top(c), 0, c->open ? MARK : 0));
}

static void first_record(Cell *c) {
    if (c->open) {
        Image *m = c->image;
        const View v = top(c);
        const D3D12_CPU_DESCRIPTOR_HANDLE at = dsv(c, m, &v, 0);
        const D3D12_RECT half = {EDGE / 2, 0, EDGE, EDGE};
        to(c, m, D3D12_RESOURCE_STATE_DEPTH_WRITE);
        ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, at, D3D12_CLEAR_FLAG_STENCIL, 0, MARK, 1, &half);
    }
    look_at_all(c);
}

static void stencil_read_make(Cell *c) {
    const Tests t = {.func = D3D12_COMPARISON_FUNC_ALWAYS, .write = 1};
    // A single level aliases the attachment directly, without a window.
    c->note[BEHIND] = EDGE;
    c->note[WITH_STENCIL] = 1;
    if ((c->pso[1] = tested(c, CODE(behind_ps), &t)) && depth_image(c, 0, W_2D, 1, 1) && seen_image(c))
        expect(c, look_flat(0, plane_view(top(c), 0), behind_depth));
}

static void stencil_read_record(Cell *c) {
    Image *m = c->image;
    const View v = top(c);
    const UINT writes = D3D12_RESOURCE_STATE_DEPTH_WRITE;
    const UINT reads = D3D12_RESOURCE_STATE_DEPTH_READ | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    if (c->open)
        to(c, m, writes);
    else
        clear_view(c, m, &v, flat_depth, 0, MARK);
    barrier(c->list, m->res, m->levels, writes, reads);
    const D3D12_CPU_DESCRIPTOR_HANDLE depth = dsv(c, m, &v, D3D12_DSV_FLAG_READ_ONLY_STENCIL);
    open_seen(c, &depth);
    draw_behind(c);
    if (c->open)
        c->note[WITH_STENCIL] = 0;   // Every stencil texel was zero.
    barrier(c->list, m->res, m->levels, reads, writes);
    look_at_all(c);
}

// A Load below floor(ResourceMinLODClamp) is out of bounds. Higher
// mip numbers still refer to the same texels, relative to MostDetailedMip.
static void clamped_read(Cell *c) {
    const Image *m = c->image;
    const View v = view_of(c);
    Check k;
    const UINT word = c->check[0];
    if (!open_check(&k, c, word, texels_seen(m, &v)))
        return;
    const UINT *got = answer(c->note[0]);
    Seen s = {.m = m, .v = v};
    for (s.level = v.mip; s.level < v.mip + levels_seen(m, &v); ++s.level) {
        size_seen(m, &v, s.level, s.size);
        for (UINT y = 0; y < s.size[1]; ++y)
            for (UINT x = 0; x < s.size[0]; ++x, got += 4) {
                Value want = {0};
                if (word == W_gathercmp)
                    for (UINT i = 0; i < 4; ++i)
                        want.f[i] = 1;  // The reference is greater than zero.
                else if (c->view == 41)
                    want.f[3] = 1;
                if (c->view == 42)
                    want.u[3] = 1;
                float slack[4] = {0};
                if (word == W_load && s.level >= (UINT)v.clamp)
                    read_answer(&s, W_load, x, y, 0, &want, slack);
                like(&k, (UINT[5]){x, y, 0, s.level, 0}, formats + c->view, got, &want, slack);
            }
    }
    close_check(&k, c);
}

static int passed;
static void verify(Cell *c) {
    if (c->clamp && (c->check[0] == W_load || c->check[0] == W_gather || c->check[0] == W_gathercmp))
        clamped_read(c);
    else
        work_of(c->key)->check(c);
    passed = left(c) == c->checks && !c->bad;
}

UINT64 entry(void) {
    static char cases[][128] = {
        "depth/D32_FLOAT_S8X24_UINT/clear-load value view=20",
        "depth/D32_FLOAT_S8X24_UINT/clear-load value view=20 open=1",
        "depth/D32_FLOAT_S8X24_UINT/clear-load value view=20 open=1 vmip=1",
        "depth/D32_FLOAT_S8X24_UINT/stencil-load-ps value view=20 open=1",
        "copy/D32_FLOAT_S8X24_UINT/2DA buffer,whole,region res=20 dim=2DA flags=2",
        "depth/D32_FLOAT_S8X24_UINT/one-plane-copy value view=20",
        "depth/D32_FLOAT_S8X24_UINT/image-to-image value view=20",
        "depth/D32_FLOAT_S8X24_UINT/cube-compare value view=20",
        "read/19.R32_FLOAT_X8X24_TYPELESS/CUBEA point,compare res=19 view=21 dim=CUBEA flags=2",
        "depth/D32_FLOAT_S8X24_UINT/readonly-depth-write-stencil value view=20",
        "read/19.X32_TYPELESS_G8X24_UINT/1D load res=19 view=22 dim=1D flags=2",
        "read/19.X32_TYPELESS_G8X24_UINT/1DA load res=19 view=22 dim=1DA flags=2",
        "read/19.X32_TYPELESS_G8X24_UINT/2DA load res=19 view=22 dim=2DA flags=2",
        "read/view/lod-clamp point res=28 dim=2D clamp=0x40000000",
        "read/view/lod-load load res=28 dim=2D vmip=1 clamp=0x40100000",
        "read/view/lod-gather gather res=28 dim=2D clamp=0x40000000",
        "read/view/lod-gathercmp gathercmp res=41 dim=2D clamp=0x40000000",
        "read/view/lod-r32 load res=41 dim=2D clamp=0x40000000",
        "read/view/lod-u32 load res=42 dim=2D clamp=0x40000000",
        "read/view/indexed-load load res=28 dim=2D clamp=0x40000000 open=1",
        "read/view/indexed-control load res=28 dim=2D open=1",
        "read/view/lod-open point res=28 dim=2D",
        "depth/D32_FLOAT_S8X24_UINT/stencil-load-ps value view=20",
    };
    read_format(&formats[10], 10, "R16G16B16A16_FLOAT", 9);
    read_format(&formats[19], 19, "R32G8X24_TYPELESS", 19);
    read_format(&formats[20], 20, "D32_FLOAT_S8X24_UINT", 19);
    read_format(&formats[21], 21, "R32_FLOAT_X8X24_TYPELESS", 19);
    read_format(&formats[22], 22, "X32_TYPELESS_G8X24_UINT", 19);
    read_format(&formats[28], 28, "R8G8B8A8_UNORM", 27);
    read_format(&formats[41], 41, "R32_FLOAT", 39);
    read_format(&formats[42], 42, "R32_UINT", 39);
    UINT level;
    open_device(&level);
    if (!alive())
        return 1;
    prepare();
    for (UINT i = 0; i < COUNT(cases); ++i) {
        Cell c = {0};
        read_cell(&c, cases[i], 1);
        Work test = *c.work;
        if (test.make == clear_load_make)
            test = (Work){NULL, first_make, first_record, looks_check};
        if (test.make == copied_make)
            test = (Work){NULL, sampled_copy_make, sampled_copy_record, looks_check};
        if (test.make == stencil_seen_make)
            test = (Work){NULL, stencil_read_make, stencil_read_record, seen_check};
        test.check = verify;
        c.work = &test;
        passed = 0;
        if (!run(&c, 1) || stuck || !passed)
            return 2 + i;
    }
    return 0xd5120000 | COUNT(cases);
}
