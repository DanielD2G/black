// Two resources at the same place of a heap, which take turns: the first one gets its contents and is read, then the second
// one, and then the first one begins again. An aliasing barrier stands before each turn, and each turn begins as Direct3D
// asks of a target in a heap: with a clear, a discard or a copy. What the other one left behind is never looked at.

enum { TURNS = 3 };
typedef struct { UINT form, dim, wide, high, flags; } Shape;

static int is_buffer(const Image *m) { return m->desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER; }
static int is_target(UINT flags) { return flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL); }
static D3D12_RESOURCE_DESC desc_of(const Shape *s) {
    D3D12_RESOURCE_DESC d = shape_of(s->form, W_2D, 1, 1, s->flags, 0);
    d.Width = s->wide, d.Height = s->high;
    if (s->dim == W_BUFFER)
        d.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, d.Format = DXGI_FORMAT_UNKNOWN, d.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    return d;
}
// The next place of a heap behind `at`, or 0.
static UINT64 room_of(Cell *c, const D3D12_RESOURCE_DESC *d, UINT64 at) {
    const D3D12_RESOURCE_ALLOCATION_INFO room = ID3D12Device_GetResourceAllocationInfo(device, 0, 1, d);
    if (room.SizeInBytes && room.SizeInBytes != ~(UINT64)0 && room.Alignment)
        return (at + room.SizeInBytes + 65535) & ~(UINT64)65535;
    refuse(c, 0, E_INVALIDARG, "GetResourceAllocationInfo");
    return 0;
}
static int place(Cell *c, UINT i, const Shape *s, ID3D12Heap *heap, UINT64 at) {
    return make_image(c, c->image + i, s->dim == W_BUFFER ? DXGI_FORMAT_R32_UINT : s->form, desc_of(s), heap, at);
}
static UINT heap_for(const Shape *a, const Shape *b) {      // One kind of resource, or tier 2 of heaps.
    if (a->dim == W_BUFFER || b->dim == W_BUFFER || !is_target(a->flags) != !is_target(b->flags))
        return D3D12_HEAP_FLAG_NONE;
    return is_target(a->flags) ? D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
}
static void hand_over(Cell *c, ID3D12Resource *before, ID3D12Resource *after) {
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(c->list, 1, &b);
}

// ---- The contents of a turn. No two turns have the same.

// A texture that is no target and that no program writes has only one way to begin.
static UINT step_of_turn(const Image *m, UINT step) { return m->desc.Flags ? step : W_copy; }
static Value turn_color(UINT turn) {
    const Value colors[TURNS] = {{.f = {.2f, .4f, .6f, .8f}}, {.f = {.8f, .6f, .4f, .2f}}, {.f = {.4f, .2f, .8f, .6f}}};
    return colors[turn];
}
static UINT turn_picture(UINT turn) { return turn * ANOTHER; }
static Now turn_line(const Image *m, UINT turn) {
    Now line = {.size = {(UINT)m->desc.Width, m->desc.Height, 1}}, now;
    line_of(m->f, W_load, line.size, &line);
    now = line;
    for (UINT i = 0; i < 4; ++i)
        if (turn == 1)                              // From the other side.
            now.value[i] = line.value[(i + 2) % 4], now.more[i] = line.more[(i + 2) % 4];
        else if (turn)
            now.value[i] = line.value[i] / 2, now.more[i] = line.more[i] / 2;
    return now;
}
static void turn_slope(UINT turn, float ends[2]) {
    static const float all[TURNS][2] = {{0, 1}, {1, 0}, {.25f, .75f}};
    ends[0] = all[turn][0], ends[1] = all[turn][1];
}

static UINT state_of(const Image *m) {
    return m->desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET ? D3D12_RESOURCE_STATE_RENDER_TARGET :
           m->desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL ? D3D12_RESOURCE_STATE_DEPTH_WRITE : D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
}
// The pipeline that a turn draws or stores with.
static ID3D12PipelineState *painter(Cell *c, const Image *m) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    const UINT state = state_of(m);
    if (state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
        return compute(c, 0, PICK_WRITE(store, m->f));
    pipeline_of(c, &d);
    if (state == D3D12_RESOURCE_STATE_RENDER_TARGET)
        d.RTVFormats[0] = m->f->id;
    else {
        d.PS = (D3D12_SHADER_BYTECODE){0}, d.NumRenderTargets = 0, d.RTVFormats[0] = DXGI_FORMAT_UNKNOWN, d.DSVFormat = m->f->id;
        d.DepthStencilState.DepthEnable = TRUE, d.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    }
    return graphics(c, 0, &d);
}
static int ready(Cell *c, const Image *m, UINT step) { return step_of_turn(m, step) != W_discard_draw || painter(c, m); }

static void turn_clear(Cell *c, Image *m, UINT turn) {
    const View v = {.form = m->f->id, .dim = W_2D};
    const Value color = turn_color(turn);
    const UINT state = state_of(m);
    if (state == D3D12_RESOURCE_STATE_RENDER_TARGET)
        ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, rtv(c, m, &v), color.f, 0, NULL);
    else if (state == D3D12_RESOURCE_STATE_DEPTH_WRITE)
        ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, dsv(c, m, &v, 0), m->f->planes > 1 ? D3D12_CLEAR_FLAG_DEPTH |
                                                        D3D12_CLEAR_FLAG_STENCIL : D3D12_CLEAR_FLAG_DEPTH, color.f[0], (UINT8)(STENCIL + turn), 0, NULL);
    else {
        const D3D12_UNORDERED_ACCESS_VIEW_DESC d = is_buffer(m) ? buffer_uav_desc(m->f->id, 0, 0, elements_in(m)) : uav_desc(m, &v);
        clear_uav(c, m->res, &d, &color, !is_buffer(m), 0, NULL);
    }
}
// The table and the constants of a program that writes the picture of a turn.
static UINT store_table(Cell *c, const Image *m) {
    const View v = {.form = m->f->id, .dim = W_2D};
    const UINT first = table(c, as_of(m->f->id));
    const D3D12_UNORDERED_ACCESS_VIEW_DESC d = buffer_uav_desc(m->f->id, 0, 0, elements_in(m));
    if (is_buffer(m))
        ID3D12Device_CreateUnorderedAccessView(device, m->res, NULL, &d, cpu(&views, first + ON_WRITE));
    else
        uav(first + ON_WRITE + ON_2D, m, &v);
    return first;
}
static Now store_now(const Image *m, UINT turn) {
    const UINT wide = is_buffer(m) ? elements_in(m) : (UINT)m->desc.Width, high = m->desc.Height;
    const Now now = {.size = {wide, high, 1}, .dim = is_buffer(m) ? ON_BUFFER : ON_2D, .at = (UINT)take(&used.upload, 16 * wide * high)};
    for (UINT i = 0; i < wide * high; ++i) {
        UINT raw[4];
        Value value;
        pattern(m->f, i % wide, i / wide, turn_picture(turn), 0, raw);
        decode(m->f, raw, 0, &value);
        memcpy(up + now.at + 16 * i, value.u, 16);
    }
    return now;
}
static void turn_draw(Cell *c, Image *m, UINT turn) {
    const View v = {.form = m->f->id, .dim = W_2D};
    const UINT state = state_of(m), wide = (UINT)m->desc.Width, high = m->desc.Height;
    ID3D12PipelineState *pso = painter(c, m);
    ID3D12GraphicsCommandList_DiscardResource(c->list, m->res, NULL);
    if (state == D3D12_RESOURCE_STATE_RENDER_TARGET) {
        const D3D12_CPU_DESCRIPTOR_HANDLE at = rtv(c, m, &v);
        Now now = turn_line(m, turn);
        open_pass(c, 1, &at, NULL, wide, high);
        draw_over(c, pso, &now);
    } else if (state == D3D12_RESOURCE_STATE_DEPTH_WRITE) {
        const D3D12_CPU_DESCRIPTOR_HANDLE at = dsv(c, m, &v, 0);
        float ends[2];
        turn_slope(turn, ends);
        open_pass(c, 0, NULL, &at, wide, high);
        draw_line(c, pso, ends[0], ends[1], (Now){.op = 0});
    } else {
        const Now now = store_now(m, turn);
        use_table(c, store_table(c, m));
        dispatch_texels(c, pso, &now);
    }
}
static void turn_begins(Cell *c, Image *m, UINT step, UINT turn) {
    step = step_of_turn(m, step);
    if (step == W_copy) {
        m->other = turn_picture(turn);
        if (is_buffer(m))
            fill_buffer(c, m);
        else
            fill(c, m);
        return;
    }
    to(c, m, state_of(m));
    if (step == W_clear)
        turn_clear(c, m, turn);
    else
        turn_draw(c, m, turn);
}
static UINT turn_ends(Cell *c, Image *m) {          // Returns the place of what it brought.
    if (is_buffer(m))
        bring_buffer(c, m);
    else
        bring(c, m);
    return (UINT)m->shown;
}

static UINT turn_total(const Image *m) { return is_buffer(m) ? elements_in(m) : blocks_in(m); }
static void turn_check(Check *k, Image *m, UINT step, UINT turn, UINT shown_at) {
    const Now line = turn_line(m, turn);
    const Value color = turn_color(turn);
    const int depth = m->desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    UINT at[5] = {0, 0, 0, 0, turn}, mask[4], got[4], want[4];
    float ends[2];
    step = step_of_turn(m, step), m->shown = shown_at;
    turn_slope(turn, ends);
    mask_of_image(m, mask);
    do {
        if (is_buffer(m))
            element_of(m, at[0], got);
        else
            texel_of(m, at[0], at[1], 0, 0, got);
        pattern(m->f, at[0], at[1], turn_picture(turn), 0, want);
        if (step == W_clear && is_buffer(m))
            same(k, at, got, color.u, mask, 4);
        else if (step == W_clear) {
            Value v = color;
            if (depth)
                v.u[1] = STENCIL + turn;
            encode(m->f, &v, want);
            nearly(k, at, m->f, got, want, 1);
        } else if (step == W_copy || state_of(m) == D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
            same(k, at, got, want, mask, 4);
        else if (depth) {                           // Nobody wrote the stencil.
            const float z = part_value(m->f, 0, plane_bits(m->f, 0, got)), there = line_at(ends[0], ends[1], at[0], (UINT)m->desc.Width);
            const float slack = slack_of_depth(m->f, there);
            near_to(k, at, &z, &there, &slack, 1);
        } else {
            const Value v = on_line(&line, m->f, at[0], at[1]);
            lands(k, at, m->f, got, &v, exact);
        }
    } while (is_buffer(m) ? ++at[0] < elements_in(m) : (UINT)advance(m, at));
}

// ---- The turns of two resources

static void turns_make(Cell *c) {
    const Shape a = {c->res0, c->dim0, c->w0, c->h0, c->flags0}, b = {c->res1, c->dim1, c->w1, c->h1, c->flags1};
    const D3D12_RESOURCE_DESC one = desc_of(&a), two = desc_of(&b);
    const UINT64 end = room_of(c, &one, c->at), other_end = room_of(c, &two, c->at);
    if (!end || !other_end || !(c->image[0].heap = make_heap(c, end > other_end ? end : other_end, 0, heap_for(&a, &b))))
        return;
    if (place(c, 0, &a, c->image[0].heap, c->at) && place(c, 1, &b, c->image[0].heap, c->at) && ready(c, c->image, c->step))
        ready(c, c->image + 1, c->step);
}
static void turns_record(Cell *c) {
    Image *a = c->image, *b = a + 1;
    for (UINT turn = 0; turn < TURNS; ++turn) {
        Image *m = turn == 1 ? b : a;
        hand_over(c, !turn ? NULL : turn == 1 ? a->res : b->res, m->res);
        turn_begins(c, m, c->step, turn);
        c->note[turn] = turn_ends(c, m);
    }
}
static void turns_check(Cell *c) {
    Image *a = c->image, *b = a + 1;
    Check k;
    if (open_check(&k, c, W_second, turn_total(b))) {
        turn_check(&k, b, c->step, 1, c->note[1]);
        close_check(&k, c);
    }
    if (open_check(&k, c, W_first_again, 2 * turn_total(a))) {
        turn_check(&k, a, c->step, 0, c->note[0]);
        turn_check(&k, a, c->step, 2, c->note[2]);
        close_check(&k, c);
    }
}

// ---- With a name. Image i has the contents of turn i.

static const Shape a_target = {DXGI_FORMAT_R8G8B8A8_UNORM, W_2D, 16, 16, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
static const Shape a_written = {DXGI_FORMAT_R8G8B8A8_UNORM, W_2D, 16, 16, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};

static void turns_seen(Cell *c, UINT first, UINT step) {    // From `first` on, each image of the cell with its turn
    UINT total = 0;
    Check k;
    for (UINT i = first; i < TURNS && c->image[i].res; ++i)
        total += turn_total(c->image + i);
    if (!open_check(&k, c, W_value, total))
        return;
    for (UINT i = first; i < TURNS && c->image[i].res; ++i)
        turn_check(&k, c->image + i, step, i, c->note[i]);
    close_check(&k, c);
}
static void clears_check(Cell *c) { turns_seen(c, 0, W_clear); }

static void one_placed_make(Cell *c) {
    const D3D12_RESOURCE_DESC d = desc_of(&a_target);
    const UINT64 end = room_of(c, &d, 0);
    if (end && (c->image->heap = make_heap(c, end, 0, heap_for(&a_target, &a_target))) && place(c, 0, &a_target, c->image->heap, 0))
        ready(c, c->image, W_discard_draw);
}
static void null_before_record(Cell *c) {
    hand_over(c, NULL, c->image->res);
    turn_begins(c, c->image, W_clear, 0);
    c->note[0] = turn_ends(c, c->image);
}
static void null_both_record(Cell *c) {
    hand_over(c, NULL, NULL);
    turn_begins(c, c->image, W_clear, 0);
    c->note[0] = turn_ends(c, c->image);
}
static void one_placed_record(Cell *c) {
    hand_over(c, NULL, c->image->res);
    turn_begins(c, c->image, W_discard_draw, 0);
    c->note[0] = turn_ends(c, c->image);
}
static void one_placed_check(Cell *c) { turns_seen(c, 0, W_discard_draw); }

static void two_committed_make(Cell *c) {
    if (place(c, 0, &a_target, NULL, 0))
        place(c, 1, &a_target, NULL, 0);
}
// Both are there at once, so both keep what they have.
static void two_record(Cell *c) {
    Image *a = c->image, *b = a + 1;
    if (a->heap)                                    // A resource in a heap begins with one, the others have nothing to share.
        hand_over(c, NULL, a->res), hand_over(c, NULL, b->res);
    turn_begins(c, a, W_clear, 0);
    if (!a->heap)
        hand_over(c, a->res, b->res);
    turn_begins(c, b, W_clear, 1);
    if (!a->heap)
        hand_over(c, b->res, a->res);
    c->note[0] = turn_ends(c, a), c->note[1] = turn_ends(c, b);
}
static void side_by_side(Cell *c, const Shape *a, const Shape *b, UINT flags) {
    const D3D12_RESOURCE_DESC one = desc_of(a), two = desc_of(b);
    const UINT64 middle = room_of(c, &one, 0), end = middle ? room_of(c, &two, middle) : 0;
    if (end && (c->image->heap = make_heap(c, end, 0, flags)) && place(c, 0, a, c->image->heap, 0))
        place(c, 1, b, c->image->heap, middle);
}
static void heap_mixed_make(Cell *c) { side_by_side(c, &a_target, &a_written, D3D12_HEAP_FLAG_ALLOW_ALL_BUFFERS_AND_TEXTURES); }
static void heap_written_make(Cell *c) { side_by_side(c, &a_written, &a_written, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES); }
static void heap_targets_make(Cell *c) { side_by_side(c, &a_target, &a_target, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES); }

// The heap has room for the first level only. The refusal is the answer, but not one of the heap itself.
static void small_heap_make(Cell *c) {
    Shape large = a_target;
    large.wide = large.high = 512;
    D3D12_RESOURCE_DESC d = desc_of(&large);
    const UINT64 end = room_of(c, &d, 0);
    ID3D12Heap *heap = NULL;
    const D3D12_HEAP_DESC h = {end, {.Type = D3D12_HEAP_TYPE_DEFAULT}, 0, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    d.MipLevels = 0;
    const HRESULT hr = ID3D12Device_CreateHeap(device, &h, &IID_ID3D12Heap, (void **)&heap);
    if (SUCCEEDED(hr) && heap) {
        c->image->heap = heap;
        make_image(c, c->image, d.Format, d, heap, 0);
    }
    c->note[0] = (UINT)hr;
}
static void small_heap_check(Cell *c) {
    Check k;
    if (!open_check(&k, c, W_value, 1))
        return;
    same(&k, (UINT[5]){0}, c->note, (UINT[1]){S_OK}, NULL, 1);
    close_check(&k, c);
}

// These send lists of their own, and nothing is left for the one of the batch.
static void taken_again_make(Cell *c) {
    Image *again = c->image + 1;                    // The first one is not looked at.
    one_placed_make(c);
    if (!c->image->res || !begin(c))
        return;
    null_before_record(c);
    ID3D12CommandList *first = finished(c);
    if (!sent(c, 1, &first))
        return;
    ID3D12Resource_Release(c->image->res);
    c->image->res = NULL;
    if (!place(c, 1, &a_target, c->image->heap, 0) || !begin(c))
        return;
    hand_over(c, NULL, again->res);
    turn_begins(c, again, W_clear, 1);
    c->note[1] = turn_ends(c, again);
    ID3D12CommandList *second = finished(c);
    sent(c, 1, &second);
}
static void taken_again_check(Cell *c) { turns_seen(c, 1, W_clear); }
static void out_of_order_make(Cell *c) {
    ID3D12CommandList *lists[2];
    one_placed_make(c);
    if (!c->image->res || !place(c, 1, &a_target, c->image->heap, 0))
        return;
    for (UINT i = 2; i--;) {                        // The second one is written first.
        if (!begin(c))
            return;
        hand_over(c, i ? c->image->res : NULL, c->image[i].res);
        turn_begins(c, c->image + i, W_clear, i);
        c->note[i] = turn_ends(c, c->image + i);
        lists[i] = finished(c);
    }
    sent(c, 2, lists);
}

static const Work alias_works[] = {
    {"null-before", one_placed_make, null_before_record, clears_check},
    {"null-both", one_placed_make, null_both_record, clears_check},
    {"committed2", two_committed_make, two_record, clears_check},
    {"placed1", one_placed_make, one_placed_record, one_placed_check},
    {"small-heap", small_heap_make, NULL, small_heap_check},
    {"heap-0", heap_mixed_make, two_record, clears_check},
    {"heap-44", heap_written_make, two_record, clears_check},
    {"heap-84", heap_targets_make, two_record, clears_check},
    {"reuse-after-release", taken_again_make, NULL, taken_again_check},
    {"written-out-of-order", out_of_order_make, NULL, clears_check},
    {NULL, turns_make, turns_record, turns_check}};
GROUP(alias);
#undef LAST_GROUP
#define LAST_GROUP &group_alias
