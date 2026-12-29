// Calls that Direct3D takes and that hardly anybody thinks of: with nothing to do, in an odd order, at the end of a heap, on
// other queues, with arguments from the GPU. Some of them break a rule that only the debug layer looks at. The process goes on
// behind each one, and what is drawn around it is right. The pictures are those of the turns in alias.h.

enum { FAR_HEAP = 1000000, GROUPS_OF_64 = 16 * 16 / 64 };
// Cell.note: where the picture of image i lies and how it began, and two places for what a program read.
enum { BEGAN = 6, ROOM_OF = 12, TURN_OF = 14 };

static void shown_as(Cell *c, UINT i, UINT step, UINT turn) {
    c->note[i] = turn_ends(c, c->image + i), c->note[BEGAN + i] = step * TURNS + turn;
}
static int will_read(Cell *c, UINT i, UINT turn) {  // The color of a turn, through a view
    c->note[TURN_OF + i] = turn + 1, c->note[ROOM_OF + i] = results(c, 16 * 16 * 16);
    return compute(c, 0, CODE(load_f_cs)) != NULL;
}
static const View all_of_it = {.form = DXGI_FORMAT_R8G8B8A8_UNORM, .dim = W_2D, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
static Now reading(const Cell *c, UINT i) { return (Now){.size = {16, 16, 1}, .dim = ON_2D, .to = c->note[ROOM_OF + i]}; }
static void behave_check(Cell *c) {
    UINT total = 0;
    Check k;
    for (UINT i = 0; i < BEGAN; ++i)
        total += c->note[BEGAN + i] ? turn_total(c->image + i) : 0;
    if (!open_check(&k, c, W_value, total + 256 * (!!c->note[TURN_OF] + !!c->note[TURN_OF + 1])))
        return;
    for (UINT i = 0; i < BEGAN; ++i)
        if (c->note[BEGAN + i])
            turn_check(&k, c->image + i, c->note[BEGAN + i] / TURNS, c->note[BEGAN + i] % TURNS, c->note[i]);
    for (UINT i = 0; i < 2; ++i)
        for (UINT n = 0; c->note[TURN_OF + i] && n < 256; ++n) {
            const Value want = turn_color(c->note[TURN_OF + i] - 1), *got = (const Value *)answer(c->note[ROOM_OF + i]);
            near_to(&k, (UINT[5]){n % 16, n / 16, 0, 0, i}, got[n].f, want.f, (const float[4]){1 / 255.f, 1 / 255.f, 1 / 255.f, 1 / 255.f}, 4);
        }
    close_check(&k, c);
}

// ---- Textures and draws

static void one_target_make(Cell *c) {
    if (place(c, 0, &a_target, NULL, 0))
        c->pso[0] = painter(c, c->image);
}
static void two_targets_make(Cell *c) {
    one_target_make(c);
    place(c, 1, &a_target, NULL, 0);
}
static void three_targets_make(Cell *c) {
    two_targets_make(c);
    place(c, 2, &a_target, NULL, 0);
}
static void one_written_make(Cell *c) {
    if (place(c, 0, &a_written, NULL, 0))
        c->pso[0] = painter(c, c->image);
}
static void open_target(Cell *c, Image *m) {        // Behind a clear with the color of the first turn
    turn_begins(c, m, W_clear, 0);
    const D3D12_CPU_DESCRIPTOR_HANDLE at = rtv(c, m, &all_of_it);
    open_pass(c, 1, &at, NULL, 16, 16);
}
static void line_over(Cell *c, const Image *m, UINT turn) {
    Now now = turn_line(m, turn);
    draw_over(c, c->pso[0], &now);
}
static void arm(Cell *c, const Image *m, UINT turn) {   // All that a draw needs but the draw
    Now now = turn_line(m, turn);
    float corners[6][4];
    square(corners, 0, 0, 1, 1, .5f, .5f, 1, 1);
    now.at = give(corners, sizeof(corners));
    ID3D12GraphicsCommandList_SetPipelineState(c->list, c->pso[0]);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(c->list, 0, sizeof(now) / 4, &now, 0);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(c->list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
}

// ---- Nothing to do

static void empty_draw_record(Cell *c) {
    open_target(c, c->image);
    arm(c, c->image, 1);
    ID3D12GraphicsCommandList_DrawInstanced(c->list, 0, 1, 0, 0);
    shown_as(c, 0, W_clear, 0);
}
static void no_instances_record(Cell *c) {
    open_target(c, c->image);
    arm(c, c->image, 1);
    ID3D12GraphicsCommandList_DrawInstanced(c->list, 6, 0, 0, 0);
    shown_as(c, 0, W_clear, 0);
}
static void empty_dispatch_record(Cell *c) {
    turn_begins(c, c->image, W_clear, 0);
    const Now now = store_now(c->image, 1);
    use_table(c, store_table(c, c->image));
    dispatch(c, c->pso[0], &now, 0, 1, 1);
    shown_as(c, 0, W_clear, 0);
}
static void empty_rects_record(Cell *c) {
    const D3D12_RECT nothing = {4, 4, 4, 12};
    turn_begins(c, c->image, W_clear, 0);
    ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, rtv(c, c->image, &all_of_it), turn_color(1).f, 1, &nothing);
    shown_as(c, 0, W_clear, 0);
}
static void no_viewport_record(Cell *c) {
    const D3D12_VIEWPORT port = {.MaxDepth = 1};
    open_target(c, c->image);
    ID3D12GraphicsCommandList_RSSetViewports(c->list, 1, &port);
    line_over(c, c->image, 1);
    shown_as(c, 0, W_clear, 0);
}
static void no_bytes_make(Cell *c) { make_buffer(c, c->image, DXGI_FORMAT_R32_UINT, 1024, 0); }
static void no_bytes_record(Cell *c) {
    turn_begins(c, c->image, W_copy, 0);
    ID3D12GraphicsCommandList_CopyBufferRegion(c->list, c->image->res, 16, upload, 0, 0);
    shown_as(c, 0, W_copy, 0);
}

// ---- Discards, clears and barriers

static void discard_anywhere_record(Cell *c) {      // Its rule asks for the state of a target.
    ID3D12GraphicsCommandList_DiscardResource(c->list, c->image->res, NULL);
    turn_begins(c, c->image, W_clear, 1);
    shown_as(c, 0, W_clear, 1);
}
static void half_barrier(Cell *c, UINT flags) {
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Flags = flags, .Transition = {c->image->res,
        D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(c->list, 1, &b);
}
static void split_barrier_record(Cell *c) {
    turn_begins(c, c->image, W_clear, 0);
    half_barrier(c, D3D12_RESOURCE_BARRIER_FLAG_BEGIN_ONLY);
    turn_begins(c, c->image + 1, W_clear, 1);
    half_barrier(c, D3D12_RESOURCE_BARRIER_FLAG_END_ONLY);
    c->image->state = D3D12_RESOURCE_STATE_COPY_SOURCE;
    shown_as(c, 0, W_clear, 0);
    shown_as(c, 1, W_clear, 1);
}
static void wrong_state_record(Cell *c) {
    turn_begins(c, c->image, W_clear, 0);
    c->image->state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;       // It is still a target.
    shown_as(c, 0, W_clear, 0);
}
static void same_state_record(Cell *c) {
    turn_begins(c, c->image, W_clear, 0);
    barrier(c->list, c->image->res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET);
    shown_as(c, 0, W_clear, 0);
}

// ---- Heaps of descriptors

static Heap descriptors(Cell *c, UINT count) {      // For programs
    const D3D12_DESCRIPTOR_HEAP_DESC d = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = count,
                                          .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    Heap h = {.step = views.step};
    const HRESULT hr = ID3D12Device_CreateDescriptorHeap(device, &d, &IID_ID3D12DescriptorHeap, (void **)&h.heap);
    if (!got(c, 0, hr, h.heap, "CreateDescriptorHeap"))
        return h;
    keep(c, h.heap);
    h.cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(h.heap).ptr;
    h.gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(h.heap).ptr;
    return h;
}
static Heap own_views[CELLS][2];                    // They belong to the cell with this seat.
static int own_heaps(Cell *c, UINT heaps, UINT count) {
    for (UINT i = 0; i < heaps; ++i)
        if (!(own_views[c->seat][i] = descriptors(c, count)).heap)
            return 0;
    return 1;
}
static void set_heap(Cell *c, const Heap *h) {
    ID3D12DescriptorHeap *const both[2] = {h->heap, samplers.heap};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(c->list, 2, both);
}

static void outside_heap_make(Cell *c) {
    if (place(c, 0, &a_written, NULL, 0))
        own_heaps(c, 1, 1);
}
static void outside_heap_record(Cell *c) {          // The list has another heap. What the processor sees says all.
    const Heap *own = own_views[c->seat];
    const UINT aside = next(&asides, c, &c->asides, 1);
    const D3D12_UNORDERED_ACCESS_VIEW_DESC d = uav_desc(c->image, &all_of_it);
    ID3D12Device_CreateUnorderedAccessView(device, c->image->res, NULL, &d, cpu(own, 0));
    ID3D12Device_CreateUnorderedAccessView(device, c->image->res, NULL, &d, cpu(&asides, aside));
    to(c, c->image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(c->list, gpu(own, 0), cpu(&asides, aside), c->image->res, turn_color(1).f, 0, NULL);
    shown_as(c, 0, W_clear, 1);
}

// One heap for 16 views of which only the two that the program looks at were ever written.
static void unwritten_make(Cell *c) {
    Shape half = a_written;
    half.wide = half.high = 8;
    if (own_heaps(c, 1, IN_TABLE) && place(c, 0, &half, NULL, 0) && place(c, 1, &a_target, NULL, 0))
        c->pso[0] = compute(c, 0, CODE(down2_unorm_cs));
}
static void unwritten_record(Cell *c) {
    Image *m = c->image, *from = m + 1;
    const Heap usual = views;
    View v = all_of_it;
    v.dim = W_2DA;
    turn_begins(c, from, W_clear, 1);
    to(c, from, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    views = own_views[c->seat][0];
    srv(ON_2DA, from, &v);
    uav(ON_WRITE + ON_2DA, m, &v);
    set_heap(c, &views);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 3, gpu(&views, 0));
    dispatch(c, c->pso[0], &(Now){.size = {8, 8, 1}}, 2, 2, 1);
    views = usual;
    shown_as(c, 0, W_clear, 1);
}
static void bound_target_make(Cell *c) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    if (!place(c, 0, &a_target, NULL, 0) || !place(c, 1, &a_target, NULL, 0))
        return;
    pipeline_of(c, &d);
    d.PS = program(CODE(texel_ps)), d.RTVFormats[0] = a_target.form;
    c->pso[0] = graphics(c, 0, &d);
}
static void bound_target_record(Cell *c) {
    Image *m = c->image, *from = m + 1;
    const UINT first = table(c, AS_FLOAT);
    View slices = all_of_it;
    Now now = {.size = {16, 16, 1}};
    slices.dim = W_2DA;
    turn_begins(c, from, W_clear, 1);
    to(c, from, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    open_target(c, m);
    srv(first + ON_2D, from, &all_of_it);
    srv(first + ON_2DA, m, &slices);                // The program reads the other one only.
    use_table(c, first);
    draw_over(c, c->pso[0], &now);
    shown_as(c, 0, W_clear, 1);
}

// The view is written between the list and its submission.
static void late_view_make(Cell *c) {
    if (!place(c, 0, &a_target, NULL, 0) || !place(c, 1, &a_target, NULL, 0) || !begin(c))
        return;
    const UINT first = table(c, AS_FLOAT);
    for (UINT i = 0; i < 2; ++i) {
        turn_begins(c, c->image + i, W_clear, i);
        to(c, c->image + i, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    }
    ID3D12CommandList *list = finished(c);
    if (!sent(c, 1, &list) || !will_read(c, 0, 1) || !begin(c))
        return;
    const Now now = reading(c, 0);
    srv(first + ON_2D, c->image, &all_of_it);
    use_table(c, first);
    dispatch_texels(c, compute(c, 0, CODE(load_f_cs)), &now);
    list = finished(c);
    srv(first + ON_2D, c->image + 1, &all_of_it);
    sent(c, 1, &list);
}

// The last entry of the largest heap that a list may have, from one and from two of them.
static void far_heaps(Cell *c, UINT count) {
    full = 1;
    if (!own_heaps(c, count, FAR_HEAP) || !compute(c, 0, CODE(open_f_cs)))
        return;
    for (UINT i = 0; i < count; ++i)
        if (!place(c, i, &a_target, NULL, 0) || !will_read(c, i, i))
            return;
}
static void far_heap_make(Cell *c) { far_heaps(c, 1); }
static void far_heaps_make(Cell *c) { far_heaps(c, 2); }
static void far_heaps_record(Cell *c) {
    const Heap usual = views;
    const UINT begins = FAR_HEAP - FAR_AWAY - 1;
    for (UINT i = 0; i < 2 && c->image[i].res; ++i) {
        turn_begins(c, c->image + i, W_clear, i);
        to(c, c->image + i, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    }
    for (UINT i = 0; i < 2 && c->image[i].res; ++i) {
        const View other = {.form = DXGI_FORMAT_R32_FLOAT, .dim = W_2D, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        Now now = reading(c, i);
        now.at = FAR_AWAY;
        views = own_views[c->seat][i];
        table_from(0, AS_FLOAT);
        for (UINT n = 0; n < FAR_AWAY; ++n)         // Metal has no empty ones.
            srv(begins + n, fillers + ON_2D, &other);
        srv(FAR_HEAP - 1, c->image + i, &all_of_it);
        set_heap(c, &views);
        use_table(c, 0);
        use_open_table(c, begins);
        dispatch_texels(c, compute(c, 0, CODE(open_f_cs)), &now);
    }
    views = usual;
}

// ---- Pipelines and roots

static void no_depth_make(Cell *c) {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    if (!place(c, 0, &a_target, NULL, 0))
        return;
    pipeline_of(c, &d);
    d.RTVFormats[0] = a_target.form, d.DepthStencilState.DepthEnable = TRUE;
    d.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL, d.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    c->pso[0] = graphics(c, 0, &d);
}
static void line_record(Cell *c) {
    open_target(c, c->image);
    line_over(c, c->image, 1);
    shown_as(c, 0, W_discard_draw, 1);
}
static void twice_make(Cell *c) {                   // The same words, and no cache in the way.
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    if (!place(c, 0, &a_target, NULL, 0))
        return;
    pipeline_of(c, &d);
    d.RTVFormats[0] = a_target.form;
    for (UINT i = 0; i < 2; ++i) {
        const HRESULT hr = ID3D12Device_CreateGraphicsPipelineState(device, &d, &IID_ID3D12PipelineState, (void **)(c->pso + i));
        if (!got(c, 0, hr, c->pso[i], "CreateGraphicsPipelineState"))
            return;
        keep(c, c->pso[i]);
    }
}
static void twice_record(Cell *c) {
    open_target(c, c->image);
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_RECT half = {0, 8 * (LONG)i, 16, 8 * (LONG)i + 8};
        Now now = turn_line(c->image, 1);
        ID3D12GraphicsCommandList_RSSetScissorRects(c->list, 1, &half);
        draw_over(c, c->pso[i], &now);
    }
    shown_as(c, 0, W_discard_draw, 1);
}
static void roots_again_make(Cell *c) {
    two_targets_make(c);
    will_read(c, 0, 2);
}
static void roots_again_record(Cell *c) {
    Image *m = c->image, *from = m + 1;
    const UINT first = table(c, AS_FLOAT);
    const Now now = reading(c, 0);
    turn_begins(c, from, W_clear, 2);
    to(c, from, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    srv(first + ON_2D, from, &all_of_it);
    use_table(c, first);
    ID3D12GraphicsCommandList_SetComputeRootSignature(c->list, roots);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(c->list, roots);
    dispatch_texels(c, compute(c, 0, CODE(load_f_cs)), &now);
    line_record(c);
}
static void no_vertices_make(Cell *c) {
    static const D3D12_INPUT_ELEMENT_DESC input = {"IN", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0};
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    if (!place(c, 0, &a_target, NULL, 0))
        return;
    pipeline_of(c, &d);
    d.RTVFormats[0] = a_target.form, d.InputLayout = (D3D12_INPUT_LAYOUT_DESC){&input, 1};
    d.VS = program(CODE(taken_f_vs)), d.PS = program(CODE(fetched_f_ps));
    c->pso[0] = graphics(c, 0, &d);
    c->note[ROOM_OF] = results(c, 16 * 6);
}
static void no_vertices_record(Cell *c) {
    Now now = {.to = c->note[ROOM_OF]};
    open_target(c, c->image);
    draw_over(c, c->pso[0], &now);
}
static void no_vertices_check(Cell *c) {
    static const UINT zeros[4];
    Check k;
    if (!open_check(&k, c, W_value, 2))
        return;
    for (UINT i = 0; i < 2; ++i)                    // The first vertex of each triangle
        same(&k, (UINT[5]){3 * i}, answer(c->note[ROOM_OF]) + 4 * 3 * i, zeros, NULL, 4);
    close_check(&k, c);
}

// ---- Newer calls with the values that change nothing

static void *newer(Cell *c, const IID *iid) {
    void *list = NULL;
    const HRESULT hr = ID3D12GraphicsCommandList_QueryInterface(c->list, iid, &list);
    return got(c, 0, hr, list, "QueryInterface") ? keep(c, list) : NULL;
}
static void depth_bounds_record(Cell *c) {
    ID3D12GraphicsCommandList1 *list = newer(c, &IID_ID3D12GraphicsCommandList1);
    if (list)
        ID3D12GraphicsCommandList1_OMSetDepthBounds(list, 0, 1);
    line_record(c);
}
static void no_positions_record(Cell *c) {
    ID3D12GraphicsCommandList1 *list = newer(c, &IID_ID3D12GraphicsCommandList1);
    if (list)
        ID3D12GraphicsCommandList1_SetSamplePositions(list, 0, 0, NULL);
    line_record(c);
}
static void view_mask_record(Cell *c) {
    ID3D12GraphicsCommandList1 *list = newer(c, &IID_ID3D12GraphicsCommandList1);
    if (list)
        ID3D12GraphicsCommandList1_SetViewInstanceMask(list, 1);
    line_record(c);
}
static void shading_rate_record(Cell *c) {
    ID3D12GraphicsCommandList5 *list = newer(c, &IID_ID3D12GraphicsCommandList5);
    if (list)
        ID3D12GraphicsCommandList5_RSSetShadingRate(list, D3D12_SHADING_RATE_1X1, NULL);
    line_record(c);
}
static void no_streams_record(Cell *c) {
    ID3D12GraphicsCommandList_SOSetTargets(c->list, 0, 0, NULL);
    line_record(c);
}

// ---- Memory

static void existing_heap_make(Cell *c) {           // Nobody announces it.
    ID3D12Device3 *newer_device = NULL;
    ID3D12Heap *heap = NULL;
    void *memory = VirtualAlloc(NULL, 1 << 16, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    HRESULT hr = ID3D12Device_QueryInterface(device, &IID_ID3D12Device3, (void **)&newer_device);
    if (!got(c, 0, hr, newer_device, "QueryInterface"))
        return;
    hr = ID3D12Device3_OpenExistingHeapFromAddress(newer_device, memory, &IID_ID3D12Heap, (void **)&heap);
    ID3D12Device3_Release(newer_device);
    if (got(c, 0, hr, heap, "OpenExistingHeapFromAddress"))
        say(". %u %s", c->number, name_of(W_value)), keep(c, heap);
    else
        VirtualFree(memory, 0, MEM_RELEASE);
}
static void mapped_make(Cell *c) {                  // A buffer to write and one to read, both mapped without a range
    static const UINT kinds[2] = {D3D12_HEAP_TYPE_UPLOAD, D3D12_HEAP_TYPE_READBACK};
    static const UINT states[2] = {D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATE_COPY_DEST};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 4 * 64, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    UINT *data = NULL;
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_HEAP_PROPERTIES heap = {.Type = kinds[i]};
        ID3D12Resource **r = &c->image[i].res;
        const HRESULT hr = ID3D12Device_CreateCommittedResource(device, &heap, 0, &desc, states[i], NULL, &IID_ID3D12Resource, (void **)r);
        if (!got(c, 0, hr, *r, "CreateCommittedResource"))
            return;
    }
    const HRESULT hr = ID3D12Resource_Map(c->image->res, 0, NULL, (void **)&data);
    if (!got(c, 0, hr, data, "Map"))
        return;
    for (UINT i = 0; i < 64; ++i)
        data[i] = some_word(i);
    ID3D12Resource_Unmap(c->image->res, 0, NULL);
}
static void mapped_record(Cell *c) { ID3D12GraphicsCommandList_CopyBufferRegion(c->list, c->image[1].res, 0, c->image->res, 0, 4 * 64); }
static void mapped_check(Cell *c) {
    const UINT *data = NULL;
    Check k;
    const HRESULT hr = ID3D12Resource_Map(c->image[1].res, 0, NULL, (void **)&data);
    if (!open_check(&k, c, W_value, 64))
        return;
    for (UINT i = 0; i < 64; ++i) {
        const UINT word = some_word(i), is = SUCCEEDED(hr) && data ? data[i] : ~word;
        same(&k, (UINT[5]){i}, &is, &word, NULL, 1);
    }
    ID3D12Resource_Unmap(c->image[1].res, 0, NULL);
    close_check(&k, c);
}
// The list still runs when its texture goes. Nothing is promised but that the process goes on.
static void gone_make(Cell *c) {
    if (!place(c, 0, &a_target, NULL, 0) || !begin(c))
        return;
    turn_begins(c, c->image, W_clear, 0);
    turn_ends(c, c->image);
    ID3D12CommandList *list = finished(c);
    if (!list)
        return;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &list);
    ID3D12Resource_Release(c->image->res);
    c->image->res = NULL;
    if (!wait_gpu())
        refuse(c, 0, E_FAIL, "GetCompletedValue");
}
static void gone_check(Cell *c) {
    Check k;
    if (open_check(&k, c, W_value, 0))
        close_check(&k, c);
}

// ---- Buffers that the GPU writes

enum { WORDS = 256, TURNED = 64 };                  // Of the buffer, and those that a program turns around
static const UINT immediate_at[2] = {4, 9}, immediate[2] = {0x1234abcd, 0x89765432};
static void words_make(Cell *c) { make_buffer(c, c->image, DXGI_FORMAT_R32_UINT, 4 * WORDS, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS); }
static void immediate_record(Cell *c) {
    const D3D12_GPU_VIRTUAL_ADDRESS at = ID3D12Resource_GetGPUVirtualAddress(c->image->res);
    const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER writes[2] = {{at + 4 * immediate_at[0], immediate[0]}, {at + 4 * immediate_at[1], immediate[1]}};
    ID3D12GraphicsCommandList2 *list = newer(c, &IID_ID3D12GraphicsCommandList2);
    fill_buffer(c, c->image);
    if (list) {
        // The second write to the same bytes needs a barrier in front of it.
        to(c, c->image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        to(c, c->image, D3D12_RESOURCE_STATE_COPY_DEST);
        ID3D12GraphicsCommandList2_WriteBufferImmediate(list, 2, writes, NULL);
    }
    bring_buffer(c, c->image);
}
static void immediate_check(Cell *c) {
    Check k;
    if (!open_check(&k, c, W_value, WORDS))
        return;
    for (UINT i = 0; i < WORDS; ++i) {
        UINT got[4], want[4];
        element_of(c->image, i, got);
        element(c->image, i, want);
        same(&k, (UINT[5]){i}, got, i == immediate_at[0] ? immediate : i == immediate_at[1] ? immediate + 1 : want, NULL, 1);
    }
    close_check(&k, c);
}
static void turned_make(Cell *c) {
    words_make(c);
    c->pso[0] = compute(c, 0, CODE(raw_cs));
    c->note[ROOM_OF] = results(c, 4 * TURNED);
}
// Each of three programs needs what the one before it wrote, and the barriers between them name no resource.
static void turned_record(Cell *c) {
    const UINT first = table(c, AS_UINT);
    const D3D12_UNORDERED_ACCESS_VIEW_DESC d = buffer_uav_desc(0, 0, 0, WORDS);
    const D3D12_SHADER_RESOURCE_VIEW_DESC s = buffer_srv_desc(0, 0, 0, WORDS);
    const Now now = {.op = 2, .to = c->note[ROOM_OF]};
    fill_buffer(c, c->image);
    to(c, c->image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12Device_CreateUnorderedAccessView(device, c->image->res, NULL, &d, cpu(&views, first + ON_WRITE));
    ID3D12Device_CreateShaderResourceView(device, c->image->res, &s, cpu(&views, first + ON_BUFFER));   // The program has it too.
    use_table(c, first);
    for (UINT i = 0; i < 3; ++i) {
        dispatch(c, c->pso[0], &now, 1, 1, 1);
        settle(c, NULL);
    }
    bring_buffer(c, c->image);
}
static void turned_check(Cell *c) {                 // Three times around, and the last one read what it was after two.
    Check k;
    if (!open_check(&k, c, W_value, WORDS))
        return;
    for (UINT i = 0; i < WORDS; ++i) {
        UINT got[4], want[4];
        element_of(c->image, i, got);
        element(c->image, i, want);
        if (i < TURNED)
            same(&k, (UINT[5]){i}, (UINT[2]){got[0], answer(c->note[ROOM_OF])[i]}, (UINT[2]){~want[0], want[0]}, NULL, 2);
        else
            same(&k, (UINT[5]){i}, got, want, NULL, 1);
    }
    close_check(&k, c);
}

static ID3D12CommandSignature *signature(Cell *c, UINT kind, UINT stride) {
    const D3D12_INDIRECT_ARGUMENT_DESC one = {.Type = kind};
    const D3D12_COMMAND_SIGNATURE_DESC d = {.ByteStride = stride, .NumArgumentDescs = 1, .pArgumentDescs = &one};
    ID3D12CommandSignature *s = NULL;
    const HRESULT hr = ID3D12Device_CreateCommandSignature(device, &d, NULL, &IID_ID3D12CommandSignature, (void **)&s);
    return got(c, 0, hr, s, "CreateCommandSignature") ? keep(c, s) : NULL;
}
static void indirect_dispatch_make(Cell *c) {
    if (!signature(c, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, sizeof(D3D12_DISPATCH_ARGUMENTS)))
        return;
    one_written_make(c);
    if (make_buffer(c, c->image + 1, DXGI_FORMAT_R32_UINT, 8 * 12, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        c->pso[1] = compute(c, 0, CODE(structured_store12_cs));
}
static void indirect_dispatch_record(Cell *c) {
    static const UINT rows[8][3] = {{GROUPS_OF_64, 1, 1}};
    Image *m = c->image, *arguments = m + 1;
    const UINT first = table(c, AS_UINT);
    const D3D12_UNORDERED_ACCESS_VIEW_DESC d = buffer_uav_desc(0, 12, 0, 8);
    to(c, arguments, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12Device_CreateUnorderedAccessView(device, arguments->res, NULL, &d, cpu(&views, first + ON_WRITE));
    use_table(c, first);
    dispatch(c, c->pso[1], &(Now){.at = give(rows, sizeof(rows))}, 1, 1, 1);
    to(c, arguments, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    turn_begins(c, m, W_clear, 0);
    settle(c, m->res);
    const Now now = store_now(m, 1);
    use_table(c, store_table(c, m));
    ID3D12GraphicsCommandList_SetPipelineState(c->list, c->pso[0]);
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(c->list, 0, sizeof(now) / 4, &now, 0);
    ID3D12GraphicsCommandList_ExecuteIndirect(c->list, (ID3D12CommandSignature *)c->kept[0], 1, arguments->res, 0, NULL, 0);
    shown_as(c, 0, W_discard_draw, 1);
}
static void indirect_draw_make(Cell *c) {
    if (signature(c, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, sizeof(D3D12_DRAW_ARGUMENTS)))
        two_targets_make(c);
}
static void indirect_draw_record(Cell *c) {
    const struct { D3D12_DRAW_ARGUMENTS draw; UINT counts[2]; } all = {{6, 1, 0, 0}, {0, 1}};
    const UINT at = give(&all, sizeof(all));
    for (UINT i = 0; i < 2; ++i) {
        open_target(c, c->image + i);
        arm(c, c->image + i, 1);
        ID3D12GraphicsCommandList_ExecuteIndirect(c->list, (ID3D12CommandSignature *)c->kept[0], 1, upload, at, upload,
                                                  at + sizeof(all.draw) + 4 * i);
    }
    shown_as(c, 0, W_clear, 0);
    shown_as(c, 1, W_discard_draw, 1);
}
// EQUAL_ZERO leaves the draws out when all 64 bits are zero, and the other one when one of them is not.
static void predicate_record(Cell *c) {
    static const UINT64 words[2] = {0, (UINT64)1 << 32};
    static const struct { UINT word, op, drawn; } tries[3] = {{0, D3D12_PREDICATION_OP_EQUAL_ZERO, 0}, {1, D3D12_PREDICATION_OP_EQUAL_ZERO, 1},
                                                             {1, D3D12_PREDICATION_OP_NOT_EQUAL_ZERO, 0}};
    const UINT at = give(words, sizeof(words));
    for (UINT i = 0; i < COUNT(tries); ++i) {
        open_target(c, c->image + i);
        ID3D12GraphicsCommandList_SetPredication(c->list, upload, at + 8 * tries[i].word, tries[i].op);
        line_over(c, c->image + i, 1);
        ID3D12GraphicsCommandList_SetPredication(c->list, NULL, 0, D3D12_PREDICATION_OP_EQUAL_ZERO);
        shown_as(c, i, tries[i].drawn ? W_discard_draw : W_clear, tries[i].drawn);
    }
}

// ---- Other queues. The direct one waits for them on the GPU, and its own list brings the picture.

static ID3D12CommandQueue *other_begin(Cell *c, UINT kind) {
    const D3D12_COMMAND_QUEUE_DESC d = {.Type = kind};
    ID3D12CommandQueue *other = NULL;
    ID3D12CommandAllocator *own = NULL;
    HRESULT hr = ID3D12Device_CreateCommandQueue(device, &d, &IID_ID3D12CommandQueue, (void **)&other);
    if (!got(c, 0, hr, other, "CreateCommandQueue"))
        return NULL;
    keep(c, other);
    hr = ID3D12Device_CreateCommandAllocator(device, kind, &IID_ID3D12CommandAllocator, (void **)&own);
    if (!got(c, 0, hr, own, "CreateCommandAllocator"))
        return NULL;
    hr = ID3D12Device_CreateCommandList(device, 0, kind, own, NULL, &IID_ID3D12GraphicsCommandList, (void **)&c->list);
    if (!got(c, 0, hr, c->list, "CreateCommandList")) {
        keep(c, own);
        return NULL;
    }
    keep(c, own);
    if (kind == D3D12_COMMAND_LIST_TYPE_COMPUTE) {
        set_heap(c, &views);
        ID3D12GraphicsCommandList_SetComputeRootSignature(c->list, roots);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(c->list, 1, ID3D12Resource_GetGPUVirtualAddress(upload));
        ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(c->list, 2, ID3D12Resource_GetGPUVirtualAddress(work));
    }
    return other;
}
static void other_end(Cell *c, ID3D12CommandQueue *other) {
    to(c, c->image, D3D12_RESOURCE_STATE_COMMON);
    ID3D12CommandList *list = finished(c);
    if (!list)
        return;
    ID3D12CommandQueue_ExecuteCommandLists(other, 1, &list);
    const HRESULT hr = ID3D12CommandQueue_Signal(other, fence, ++serial);
    if (FAILED(hr) || FAILED(ID3D12CommandQueue_Wait(queue, fence, serial)))
        refuse(c, 0, hr, "Signal");
}
static void compute_queue_make(Cell *c) {
    one_written_make(c);
    ID3D12CommandQueue *other = c->pso[0] ? other_begin(c, D3D12_COMMAND_LIST_TYPE_COMPUTE) : NULL;
    if (!other)
        return;
    const Now now = store_now(c->image, 1);
    to(c, c->image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 3, gpu(&views, store_table(c, c->image)));
    dispatch_texels(c, c->pso[0], &now);
    other_end(c, other);
}
static void picture_record(Cell *c) { shown_as(c, 0, W_discard_draw, 1); }
static void discard_in_compute_make(Cell *c) {
    one_written_make(c);
    ID3D12CommandQueue *other = c->pso[0] ? other_begin(c, D3D12_COMMAND_LIST_TYPE_COMPUTE) : NULL;
    if (!other)
        return;
    to(c, c->image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12GraphicsCommandList_DiscardResource(c->list, c->image->res, NULL);
    turn_begins(c, c->image, W_clear, 1);
    other_end(c, other);
}
static void color_record(Cell *c) { shown_as(c, 0, W_clear, 1); }
static void copy_queue_make(Cell *c) {
    ID3D12CommandQueue *other = place(c, 0, &a_written, NULL, 0) ? other_begin(c, D3D12_COMMAND_LIST_TYPE_COPY) : NULL;
    if (!other)
        return;
    turn_begins(c, c->image, W_copy, 1);
    other_end(c, other);
}
static void copied_picture_record(Cell *c) { shown_as(c, 0, W_copy, 1); }

static const Work behave_works[] = {
    {"clear-uav-outside-heap", outside_heap_make, outside_heap_record, behave_check},
    {"discard-wrong-state", one_target_make, discard_anywhere_record, behave_check},
    {"discard-in-compute", discard_in_compute_make, color_record, behave_check},
    {"depth-on-without-dsv", no_depth_make, line_record, behave_check},
    {"existing-heap", existing_heap_make, NULL, NULL},
    {"unwritten-srv-unused", unwritten_make, unwritten_record, behave_check},
    {"descriptor-after-record", late_view_make, NULL, behave_check},
    {"heap-1000000", far_heap_make, far_heaps_record, behave_check},
    {"two-heaps-1000000", far_heaps_make, far_heaps_record, behave_check},
    {"split-barrier", two_targets_make, split_barrier_record, behave_check},
    {"barrier-from-wrong-state", one_target_make, wrong_state_record, behave_check},
    {"barrier-to-same-state", one_target_make, same_state_record, behave_check},
    {"empty-draw", one_target_make, empty_draw_record, behave_check},
    {"empty-dispatch", one_written_make, empty_dispatch_record, behave_check},
    {"zero-instances", one_target_make, no_instances_record, behave_check},
    {"empty-rects", one_target_make, empty_rects_record, behave_check},
    {"copy-zero-bytes", no_bytes_make, no_bytes_record, behave_check},
    {"map-null-range", mapped_make, mapped_record, mapped_check},
    {"release-after-execute", gone_make, NULL, gone_check},
    {"same-pso-twice", twice_make, twice_record, behave_check},
    {"root-signature-again", roots_again_make, roots_again_record, behave_check},
    {"viewport-zero", one_target_make, no_viewport_record, behave_check},
    {"draw-without-vertices", no_vertices_make, no_vertices_record, no_vertices_check},
    {"target-as-unused-srv", bound_target_make, bound_target_record, behave_check},
    {"compute-queue", compute_queue_make, picture_record, behave_check},
    {"copy-queue", copy_queue_make, copied_picture_record, behave_check},
    {"indirect-dispatch", indirect_dispatch_make, indirect_dispatch_record, behave_check},
    {"indirect-draw-count0", indirect_draw_make, indirect_draw_record, behave_check},
    {"predication", three_targets_make, predicate_record, behave_check},
    {"write-immediate", words_make, immediate_record, immediate_check},
    {"null-uav-barrier", turned_make, turned_record, turned_check},
    {"depth-bounds-default", one_target_make, depth_bounds_record, behave_check},
    {"sample-positions-none", one_target_make, no_positions_record, behave_check},
    {"stream-targets-none", one_target_make, no_streams_record, behave_check},
    {"shading-rate-1x1", one_target_make, shading_rate_record, behave_check},
    {"view-mask-1", one_target_make, view_mask_record, behave_check}};
GROUP(behave);
#undef LAST_GROUP
#define LAST_GROUP &group_behave
