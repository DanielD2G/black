// The methods of the device: every object with what it takes to make it
// again, and every descriptor.
#pragma once

static void own(Obj *o, const void *p, size_t n) { put(&o->made, p, n); }

static HRESULT WINAPI make_queue(ID3D12Device8 *d, const D3D12_COMMAND_QUEUE_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommandQueue(d, desc, iid, out);
    if (MADE(out)) {
        OPEN();
        PATCH(*out, real_queue, queue_hooks);
        real_release[K_QUEUE] = (void *)real_queue.Release;
        own(add(*out, K_QUEUE), desc, sizeof(*desc));
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_allocator(ID3D12Device8 *d, D3D12_COMMAND_LIST_TYPE type, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommandAllocator(d, type, iid, out);
    if (MADE(out)) {
        OPEN();
        PATCH(*out, real_allocator, allocator_hooks);
        real_release[K_ALLOC] = (void *)real_allocator.Release;
        own(add(*out, K_ALLOC), &type, 4);
        SHUT();
    }
    return hr;
}

static const Hook list_hooks[] = {
    {L_CLOSE, list_close}, {L_RESET, list_reset}, {L_CLEAR_STATE, list_clear_state}, {L_DRAW, list_draw},
    {L_DRAW_INDEXED, list_draw_indexed}, {L_DISPATCH, list_dispatch}, {L_COPY_BUFFER, list_copy_buffer},
    {L_COPY_TEXTURE, list_copy_texture}, {L_COPY_RESOURCE, list_copy_resource}, {L_COPY_TILES, list_copy_tiles},
    {L_RESOLVE, list_resolve}, {L_TOPOLOGY, list_topology}, {L_VIEWPORTS, list_viewports}, {L_SCISSORS, list_scissors},
    {L_BLEND, list_blend}, {L_STENCIL, list_stencil}, {L_PIPELINE, list_pipeline}, {L_BARRIER, list_barrier},
    {L_BUNDLE, list_bundle}, {L_HEAPS, list_heaps}, {L_C_ROOT, list_c_root}, {L_G_ROOT, list_g_root},
    {L_C_TABLE, list_c_table}, {L_G_TABLE, list_g_table}, {L_C_CONST, list_c_const}, {L_G_CONST, list_g_const},
    {L_C_CONSTS, list_c_consts}, {L_G_CONSTS, list_g_consts}, {L_C_CBV, list_c_cbv}, {L_G_CBV, list_g_cbv},
    {L_C_SRV, list_c_srv}, {L_G_SRV, list_g_srv}, {L_C_UAV, list_c_uav}, {L_G_UAV, list_g_uav},
    {L_INDEX, list_index}, {L_VERTEX, list_vertex}, {L_SO, list_output}, {L_TARGETS, list_targets},
    {L_CLEAR_DSV, list_clear_dsv}, {L_CLEAR_RTV, list_clear_rtv}, {L_CLEAR_UAV_UINT, list_clear_uint},
    {L_CLEAR_UAV_FLOAT, list_clear_float}, {L_DISCARD, list_discard}, {L_BEGIN_QUERY, list_begin_query},
    {L_END_QUERY, list_end_query}, {L_RESOLVE_QUERY, list_resolve_query}, {L_PREDICATION, list_predication},
    {L_INDIRECT, list_indirect}, {L_RESOLVE_REGION, list_resolve_region}, {L_IMMEDIATE, list_immediate},
    {L_BEGIN_PASS, list_begin_pass}, {L_END_PASS, list_end_pass}, {2, release_list},
};

static Obj *add_list(void *l, D3D12_COMMAND_LIST_TYPE type) {
    PATCH(l, real_list, list_hooks);
    real_release[K_LIST] = (void *)real_list.Release;
    Obj *o = add(l, K_LIST);
    own(o, &type, 4);
    return o;
}

static HRESULT WINAPI make_list(ID3D12Device8 *d, UINT node, D3D12_COMMAND_LIST_TYPE type, ID3D12CommandAllocator *a,
                                ID3D12PipelineState *p, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommandList(d, node, type, a, p, iid, out);
    if (MADE(out)) {
        OPEN();
        Obj *o = add_list(*out, type);
        if (armed) { // It starts open, as after a reset.
            u32 *w = event(L_RESET, idof(*out), 8);
            w[0] = idof(a), w[1] = idof(p);
            o->reset = sequence;
        }
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_list1(ID3D12Device8 *d, UINT node, D3D12_COMMAND_LIST_TYPE type,
                                 D3D12_COMMAND_LIST_FLAGS flags, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommandList1(d, node, type, flags, iid, out);
    if (MADE(out)) {
        OPEN();
        add_list(*out, type);
        SHUT();
    }
    return hr;
}

// Pipelines

static void add_pipeline(void *p, PipelineKind kind, const void *desc, size_t bytes) {
    enum { ROOM = 4096 };
    static uint64_t copy[ROOM / 8];
    OPEN();
    patch_release(p, K_PSO, release_pso);
    if (bytes > ROOM) {
        SHUT();
        return;
    }
    memcpy(copy, desc, bytes);
    Obj *root = NULL;
    if (kind == P_GRAPHICS) {
        root = find(((D3D12_GRAPHICS_PIPELINE_STATE_DESC *)copy)->pRootSignature);
        graphics_blobs((D3D12_GRAPHICS_PIPELINE_STATE_DESC *)copy);
    } else if (kind == P_COMPUTE) {
        root = find(((D3D12_COMPUTE_PIPELINE_STATE_DESC *)copy)->pRootSignature);
        compute_blobs((D3D12_COMPUTE_PIPELINE_STATE_DESC *)copy);
    } else {
        for (size_t at = 0; at + 16 <= bytes; at += 8)
            if (!root && (u32)copy[at / 8] == 0)
                root = find((void *)copy[at / 8 + 1]);
        if (!stream_blobs((uint8_t *)copy, bytes)) {
            ++unsupported;
            say("frame12: a pipeline stream has an unknown part\n");
        }
    }
    Obj *o = add(p, K_PSO);
    Pipeline head = {kind, (u32)bytes};
    own(o, &head, sizeof(head));
    own(o, copy, bytes);
    o->root = root ? root->id : 0;
    SHUT();
}

static HRESULT WINAPI make_graphics(ID3D12Device8 *d, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *desc, REFIID iid,
                                    void **out) {
    HRESULT hr = real_device.CreateGraphicsPipelineState(d, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_GRAPHICS, desc, sizeof(*desc));
    return hr;
}
static HRESULT WINAPI make_compute(ID3D12Device8 *d, const D3D12_COMPUTE_PIPELINE_STATE_DESC *desc, REFIID iid,
                                   void **out) {
    HRESULT hr = real_device.CreateComputePipelineState(d, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_COMPUTE, desc, sizeof(*desc));
    return hr;
}
static HRESULT WINAPI make_pipeline(ID3D12Device8 *d, const D3D12_PIPELINE_STATE_STREAM_DESC *desc, REFIID iid,
                                    void **out) {
    HRESULT hr = real_device.CreatePipelineState(d, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_STREAM, desc->pPipelineStateSubobjectStream, desc->SizeInBytes);
    return hr;
}

static HRESULT WINAPI load_graphics(ID3D12PipelineLibrary1 *l, const WCHAR *name,
                                    const D3D12_GRAPHICS_PIPELINE_STATE_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_library.LoadGraphicsPipeline(l, name, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_GRAPHICS, desc, sizeof(*desc));
    return hr;
}
static HRESULT WINAPI load_compute(ID3D12PipelineLibrary1 *l, const WCHAR *name,
                                   const D3D12_COMPUTE_PIPELINE_STATE_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_library.LoadComputePipeline(l, name, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_COMPUTE, desc, sizeof(*desc));
    return hr;
}
static HRESULT WINAPI load_pipeline(ID3D12PipelineLibrary1 *l, const WCHAR *name,
                                    const D3D12_PIPELINE_STATE_STREAM_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_library.LoadPipeline(l, name, desc, iid, out);
    if (MADE(out))
        add_pipeline(*out, P_STREAM, desc->pPipelineStateSubobjectStream, desc->SizeInBytes);
    return hr;
}
static const Hook library_hooks[] = {
    {SLOT(ID3D12PipelineLibrary1, LoadGraphicsPipeline), load_graphics},
    {SLOT(ID3D12PipelineLibrary1, LoadComputePipeline), load_compute},
    {SLOT(ID3D12PipelineLibrary1, LoadPipeline), load_pipeline},
};
static HRESULT WINAPI make_library(ID3D12Device8 *d, const void *blob, SIZE_T n, REFIID iid, void **out) {
    HRESULT hr = real_device.CreatePipelineLibrary(d, blob, n, iid, out);
    if (MADE(out)) {
        OPEN();
        PATCH(*out, real_library, library_hooks);
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_root(ID3D12Device8 *d, UINT node, const void *code, SIZE_T n, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateRootSignature(d, node, code, n, iid, out);
    if (MADE(out)) {
        OPEN();
        patch_release(*out, K_ROOT, release_root);
        const void *at = code;
        blob(&at, n);
        Block b = {(u64)at, n};
        Obj *o = find(*out);
        // The same signature may come back as the same object.
        if (!o || o->kind != K_ROOT || memcmp(o->made.p, &b, sizeof(b)))
            own(add(*out, K_ROOT), &b, sizeof(b));
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_signature(ID3D12Device8 *d, const D3D12_COMMAND_SIGNATURE_DESC *desc,
                                     ID3D12RootSignature *root, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommandSignature(d, desc, root, iid, out);
    if (MADE(out)) {
        OPEN();
        patch_release(*out, K_SIG, release_sig);
        Obj *o = add(*out, K_SIG), *r = find(root);
        o->root = r ? r->id : 0;
        Signature s = {o->root, desc->ByteStride, desc->NumArgumentDescs, 0};
        own(o, &s, sizeof(s));
        own(o, desc->pArgumentDescs, desc->NumArgumentDescs * sizeof(*desc->pArgumentDescs));
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_query(ID3D12Device8 *d, const D3D12_QUERY_HEAP_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateQueryHeap(d, desc, iid, out);
    if (MADE(out)) {
        OPEN();
        patch_release(*out, K_QUERY, release_query);
        own(add(*out, K_QUERY), desc, sizeof(*desc));
        SHUT();
    }
    return hr;
}

static HRESULT WINAPI make_fence(ID3D12Device8 *d, UINT64 v, D3D12_FENCE_FLAGS flags, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateFence(d, v, flags, iid, out);
    if (MADE(out)) {
        OPEN();
        PATCH(*out, real_fence, fence_hooks);
        real_release[K_FENCE] = (void *)real_fence.Release;
        Obj *o = add(*out, K_FENCE);
        own(o, &v, 8);
        o->seen = v;
        SHUT();
    }
    return hr;
}

// Memory

static void add_heap(void *h, const D3D12_HEAP_DESC *desc) {
    OPEN();
    patch_release(h, K_HEAP, release_heap);
    own(add(h, K_HEAP), desc, sizeof(*desc));
    SHUT();
}
static HRESULT WINAPI make_heap(ID3D12Device8 *d, const D3D12_HEAP_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateHeap(d, desc, iid, out);
    if (MADE(out))
        add_heap(*out, desc);
    return hr;
}
static HRESULT WINAPI make_heap1(ID3D12Device8 *d, const D3D12_HEAP_DESC *desc, ID3D12ProtectedResourceSession *s,
                                 REFIID iid, void **out) {
    HRESULT hr = real_device.CreateHeap1(d, desc, s, iid, out);
    if (MADE(out))
        add_heap(*out, desc);
    return hr;
}

static void made_resource(void *r, const void *desc, const D3D12_HEAP_PROPERTIES *props, u32 flags,
                          D3D12_RESOURCE_STATES state, const D3D12_CLEAR_VALUE *clear, ID3D12Heap *memory, u64 offset) {
    OPEN();
    // The newer description only adds a field at the end.
    add_resource(r, desc, props, flags, state, clear, memory, offset);
    SHUT();
}
static HRESULT WINAPI make_committed(ID3D12Device8 *d, const D3D12_HEAP_PROPERTIES *p, D3D12_HEAP_FLAGS f,
                                     const D3D12_RESOURCE_DESC *desc, D3D12_RESOURCE_STATES s,
                                     const D3D12_CLEAR_VALUE *c, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateCommittedResource(d, p, f, desc, s, c, iid, out);
    if (MADE(out))
        made_resource(*out, desc, p, f, s, c, NULL, 0);
    return hr;
}
static HRESULT WINAPI make_committed1(ID3D12Device8 *d, const D3D12_HEAP_PROPERTIES *p, D3D12_HEAP_FLAGS f,
                                      const D3D12_RESOURCE_DESC *desc, D3D12_RESOURCE_STATES s,
                                      const D3D12_CLEAR_VALUE *c, ID3D12ProtectedResourceSession *session, REFIID iid,
                                      void **out) {
    HRESULT hr = real_device.CreateCommittedResource1(d, p, f, desc, s, c, session, iid, out);
    if (MADE(out))
        made_resource(*out, desc, p, f, s, c, NULL, 0);
    return hr;
}
static HRESULT WINAPI make_committed2(ID3D12Device8 *d, const D3D12_HEAP_PROPERTIES *p, D3D12_HEAP_FLAGS f,
                                      const D3D12_RESOURCE_DESC1 *desc, D3D12_RESOURCE_STATES s,
                                      const D3D12_CLEAR_VALUE *c, ID3D12ProtectedResourceSession *session, REFIID iid,
                                      void **out) {
    HRESULT hr = real_device.CreateCommittedResource2(d, p, f, desc, s, c, session, iid, out);
    if (MADE(out))
        made_resource(*out, desc, p, f, s, c, NULL, 0);
    return hr;
}
static HRESULT WINAPI make_placed(ID3D12Device8 *d, ID3D12Heap *h, UINT64 at, const D3D12_RESOURCE_DESC *desc,
                                  D3D12_RESOURCE_STATES s, const D3D12_CLEAR_VALUE *c, REFIID iid, void **out) {
    HRESULT hr = real_device.CreatePlacedResource(d, h, at, desc, s, c, iid, out);
    if (MADE(out))
        made_resource(*out, desc, NULL, 0, s, c, h, at);
    return hr;
}
static HRESULT WINAPI make_placed1(ID3D12Device8 *d, ID3D12Heap *h, UINT64 at, const D3D12_RESOURCE_DESC1 *desc,
                                   D3D12_RESOURCE_STATES s, const D3D12_CLEAR_VALUE *c, REFIID iid, void **out) {
    HRESULT hr = real_device.CreatePlacedResource1(d, h, at, desc, s, c, iid, out);
    if (MADE(out))
        made_resource(*out, desc, NULL, 0, s, c, h, at);
    return hr;
}

// Descriptors

static HRESULT WINAPI make_dheap(ID3D12Device8 *d, const D3D12_DESCRIPTOR_HEAP_DESC *desc, REFIID iid, void **out) {
    HRESULT hr = real_device.CreateDescriptorHeap(d, desc, iid, out);
    if (!MADE(out))
        return hr;
    ID3D12DescriptorHeap *h = *out;
    OPEN();
    patch_release(h, K_DHEAP, release_dheap);
    Obj *o = add(h, K_DHEAP);
    own(o, desc, sizeof(*desc));
    o->dheap = *desc;
    D3D12_CPU_DESCRIPTOR_HANDLE cpu;
    h->lpVtbl->GetCPUDescriptorHandleForHeapStart(h, &cpu);
    o->cpu = cpu.ptr;
    if (desc->Flags & D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE) {
        D3D12_GPU_DESCRIPTOR_HANDLE gpu;
        h->lpVtbl->GetGPUDescriptorHandleForHeapStart(h, &gpu);
        o->gpu = gpu.ptr;
    }
    if (desc->NumDescriptors)
        o->views = VirtualAlloc(NULL, desc->NumDescriptors * sizeof(View), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (dheap_count == sizeof(dheaps) / sizeof(*dheaps) || !o->views) {
        ++unsupported;
        say("frame12: a descriptor heap does not fit\n");
    } else {
        add_dheap(o);
    }
    SHUT();
    return hr;
}

static u32 name_of(const void *p) {
    Obj *o = find(p);
    return o ? o->id : 0;
}

static void view(D3D12_CPU_DESCRIPTOR_HANDLE h, View v) {
    Slot s = slot_of(h.ptr, 0);
    if (!s.heap)
        return;
    objects[s.heap]->views[s.index] = v;
    if (armed)
        *(SlotWrite *)event(D_VIEW, s.heap, sizeof(SlotWrite)) = (SlotWrite){s.index, 0, v};
}

static void WINAPI view_cbv(ID3D12Device8 *d, const D3D12_CONSTANT_BUFFER_VIEW_DESC *desc,
                            D3D12_CPU_DESCRIPTOR_HANDLE h) {
    real_device.CreateConstantBufferView(d, desc, h);
    OPEN();
    View v = {.kind = V_CBV, .has = desc != NULL};
    if (desc) {
        Address a = address_of(desc->BufferLocation);
        memcpy(v.desc, &a, sizeof(a));
        v.desc[4] = desc->SizeInBytes;
        v.res = a.res;
    }
    view(h, v);
    SHUT();
}

#define VIEW(name, method, type, value)                                                                                \
    static void WINAPI name(ID3D12Device8 *d, ID3D12Resource *r, const type *desc, D3D12_CPU_DESCRIPTOR_HANDLE h) {    \
        real_device.method(d, r, desc, h);                                                                             \
        OPEN();                                                                                                        \
        View v = {.kind = value, .has = desc != NULL, .res = name_of(r)};                                              \
        if (desc)                                                                                                      \
            memcpy(v.desc, desc, sizeof(*desc));                                                                       \
        view(h, v);                                                                                                    \
        SHUT();                                                                                                        \
    }
VIEW(view_srv, CreateShaderResourceView, D3D12_SHADER_RESOURCE_VIEW_DESC, V_SRV)
VIEW(view_rtv, CreateRenderTargetView, D3D12_RENDER_TARGET_VIEW_DESC, V_RTV)
VIEW(view_dsv, CreateDepthStencilView, D3D12_DEPTH_STENCIL_VIEW_DESC, V_DSV)

static void WINAPI view_uav(ID3D12Device8 *d, ID3D12Resource *r, ID3D12Resource *counter,
                            const D3D12_UNORDERED_ACCESS_VIEW_DESC *desc, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    real_device.CreateUnorderedAccessView(d, r, counter, desc, h);
    OPEN();
    View v = {.kind = V_UAV, .has = desc != NULL, .res = name_of(r), .counter = name_of(counter)};
    if (desc)
        memcpy(v.desc, desc, sizeof(*desc));
    view(h, v);
    SHUT();
}

static void WINAPI view_sampler(ID3D12Device8 *d, const D3D12_SAMPLER_DESC *desc, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    real_device.CreateSampler(d, desc, h);
    OPEN();
    View v = {.kind = V_SAMPLER, .has = desc != NULL};
    if (desc)
        memcpy(v.desc, desc, sizeof(*desc));
    view(h, v);
    SHUT();
}

static void WINAPI copy_views(ID3D12Device8 *d, UINT nd, const D3D12_CPU_DESCRIPTOR_HANDLE *to, const UINT *nto,
                              UINT ns, const D3D12_CPU_DESCRIPTOR_HANDLE *from, const UINT *nfrom,
                              D3D12_DESCRIPTOR_HEAP_TYPE type) {
    real_device.CopyDescriptors(d, nd, to, nto, ns, from, nfrom, type);
    OPEN();
    if (armed) {
        u32 *w = event(D_COPY, 0, 16 + (nd + ns) * sizeof(Range));
        w[0] = type, w[1] = nd, w[2] = ns;
        Range *r = (Range *)(w + 4);
        for (u32 i = 0; i < nd; ++i)
            r[i] = (Range){slot_of(to[i].ptr, 0), nto ? nto[i] : 1, 0};
        for (u32 i = 0; i < ns; ++i)
            r[nd + i] = (Range){slot_of(from[i].ptr, 0), nfrom ? nfrom[i] : 1, 0};
    }
    // Two walks that advance by what both have left.
    u32 i = 0, k = 0, di = 0, sk = 0;
    while (i < nd && k < ns) {
        u32 a = (nto ? nto[i] : 1) - di, b = (nfrom ? nfrom[k] : 1) - sk, n = a < b ? a : b;
        if (n) {
            Slot x = slot_of(to[i].ptr + (u64)di * steps[type], 0);
            Slot y = slot_of(from[k].ptr + (u64)sk * steps[type], 0);
            if (x.heap && y.heap)
                memmove(objects[x.heap]->views + x.index, objects[y.heap]->views + y.index, n * sizeof(View));
        }
        di += n, sk += n;
        if (n == a)
            ++i, di = 0;
        if (n == b)
            ++k, sk = 0;
    }
    SHUT();
}

static void WINAPI copy_views_simple(ID3D12Device8 *d, UINT n, D3D12_CPU_DESCRIPTOR_HANDLE to,
                                     D3D12_CPU_DESCRIPTOR_HANDLE from, D3D12_DESCRIPTOR_HEAP_TYPE type) {
    real_device.CopyDescriptorsSimple(d, n, to, from, type);
    OPEN();
    Slot x = slot_of(to.ptr, 0), y = slot_of(from.ptr, 0);
    if (armed) {
        u32 *w = event(D_COPY, 0, 16 + 2 * sizeof(Range));
        w[0] = type, w[1] = 1, w[2] = 1;
        Range *r = (Range *)(w + 4);
        r[0] = (Range){x, n, 0};
        r[1] = (Range){y, n, 0};
    }
    if (n && x.heap && y.heap)
        memmove(objects[x.heap]->views + x.index, objects[y.heap]->views + y.index, n * sizeof(View));
    SHUT();
}

static HRESULT WINAPI wait_many(ID3D12Device8 *d, ID3D12Fence *const *f, const UINT64 *v, UINT n,
                                D3D12_MULTIPLE_FENCE_WAIT_FLAGS flags, HANDLE e) {
    if (!(flags & D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY))
        for (u32 i = 0; i < n; ++i)
            saw(f[i], v[i], 1);
    return real_device.SetEventOnMultipleFenceCompletion(d, f, v, n, flags, e);
}

static ULONG WINAPI device_release(ID3D12Device8 *d) {
    // A whole run ends with its device. The last reference is the one to act
    // on, because storing the recording still needs the device.
    if (whole && armed && d->lpVtbl->AddRef(d) == 2) {
        real_device.Release(d);
        OPEN();
        finish();
        SHUT();
    } else if (whole && armed) {
        real_device.Release(d);
    }
    return real_device.Release(d);
}

static const Hook device_hooks[] = {
#define ON(method, call) {SLOT(ID3D12Device8, method), call}
    ON(CreateCommandQueue, make_queue),
    ON(CreateCommandAllocator, make_allocator),
    ON(CreateGraphicsPipelineState, make_graphics),
    ON(CreateComputePipelineState, make_compute),
    ON(CreateCommandList, make_list),
    ON(CreateCommandList1, make_list1),
    ON(CreateDescriptorHeap, make_dheap),
    ON(CreateRootSignature, make_root),
    ON(CreateConstantBufferView, view_cbv),
    ON(CreateShaderResourceView, view_srv),
    ON(CreateUnorderedAccessView, view_uav),
    ON(CreateRenderTargetView, view_rtv),
    ON(CreateDepthStencilView, view_dsv),
    ON(CreateSampler, view_sampler),
    ON(CopyDescriptors, copy_views),
    ON(CopyDescriptorsSimple, copy_views_simple),
    ON(CreateCommittedResource, make_committed),
    ON(CreateCommittedResource1, make_committed1),
    ON(CreateCommittedResource2, make_committed2),
    ON(CreateHeap, make_heap),
    ON(CreateHeap1, make_heap1),
    ON(CreatePlacedResource, make_placed),
    ON(CreatePlacedResource1, make_placed1),
    ON(CreateFence, make_fence),
    ON(CreateQueryHeap, make_query),
    ON(CreateCommandSignature, make_signature),
    ON(CreatePipelineLibrary, make_library),
    ON(CreatePipelineState, make_pipeline),
    ON(SetEventOnMultipleFenceCompletion, wait_many),
    ON(Release, device_release),
#undef ON
};
