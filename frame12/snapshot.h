// The state that a frame starts from: which descriptors exist, what the
// memory holds and in which state every texture is.
#pragma once

enum { STAGING = 32 << 20, ROW = 256, PLACE = 512 };

static struct {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    List *list;
    ID3D12Fence *fence;
    ID3D12Resource *staging, *image, *proof;
    uint8_t *mapped, *pixels, *ran;
    u64 value, room, used;
    u32 image_pitch, runs;
    volatile LONG image_ready;
} gpu;

static u32 preroll;
static Bytes contents;
static Header head;

static u64 align(u64 v, u64 to) { return (v + to - 1) & ~(to - 1); }

static ID3D12Resource *readback(u64 bytes, uint8_t **mapped) {
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_READBACK, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
                                .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
                                .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *r;
    HRESULT hr = real_device.CreateCommittedResource(device, &props, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                     &IID_ID3D12Resource, (void **)&r);
    if (FAILED(hr) || FAILED(r->lpVtbl->Map(r, 0, NULL, (void **)mapped))) {
        say_number("frame12: no readback memory: ", (u32)hr);
        return NULL;
    }
    return r;
}

static int open_gpu(void) {
    if (gpu.queue)
        return 1;
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(real_device.CreateCommandQueue(device, &desc, &IID_ID3D12CommandQueue, (void **)&gpu.queue)) ||
        FAILED(real_device.CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&gpu.allocator)) ||
        FAILED(real_device.CreateCommandList(device, 0, 0, gpu.allocator, NULL, &IID_ID3D12GraphicsCommandList4,
                                             (void **)&gpu.list)) ||
        FAILED(real_device.CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&gpu.fence))) {
        say("frame12: no queue for the snapshot\n");
        return 0;
    }
    // Objects of these types may come before those of the program.
    PATCH(gpu.queue, real_queue, queue_hooks);
    real_release[K_QUEUE] = (void *)real_queue.Release;
    PATCH(gpu.allocator, real_allocator, allocator_hooks);
    real_release[K_ALLOC] = (void *)real_allocator.Release;
    PATCH(gpu.list, real_list, list_hooks);
    real_release[K_LIST] = (void *)real_list.Release;
    PATCH(gpu.fence, real_fence, fence_hooks);
    real_release[K_FENCE] = (void *)real_fence.Release;
    gpu.room = STAGING;
    gpu.staging = readback(gpu.room, &gpu.mapped);
    gpu.proof = readback(ROW, &gpu.ran);
    return gpu.staging && gpu.proof;
}

// Waits for a queue to run dry.
static int drain(ID3D12CommandQueue *q) {
    if (FAILED(real_queue.Signal(q, gpu.fence, ++gpu.value)))
        return 0;
    for (u32 ms = 0; real_fence.GetCompletedValue(gpu.fence) < gpu.value; ++ms) {
        if (ms == 10000) {
            say("frame12: a queue does not finish\n");
            return 0;
        }
        Sleep(1);
    }
    return 1;
}

static void drain_all(void) {
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i] && objects[i]->kind == K_QUEUE && !objects[i]->dead)
            drain(objects[i]->ptr);
}

static u32 pending; // The first content that is still in the staging buffer.
static void flush_copies(void) {
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)gpu.list};
    // Black leaves out a whole list when it lacks one of its commands, and the staging
    // buffer keeps what it had. The last command tells whether the list ran.
    D3D12_WRITEBUFFERIMMEDIATE_PARAMETER ran = {gpu.proof->lpVtbl->GetGPUVirtualAddress(gpu.proof), ++gpu.runs};
    real_list.WriteBufferImmediate(gpu.list, 1, &ran, NULL);
    HRESULT hr = real_list.Close(gpu.list);
    if (FAILED(hr))
        say_number("frame12: the snapshot list failed: ", (u32)hr);
    real_queue.ExecuteCommandLists(gpu.queue, 1, lists);
    drain(gpu.queue);
    Content *c = (Content *)contents.p;
    if (*(volatile u32 *)gpu.ran != gpu.runs) {
        say("frame12: a snapshot list did not run, so the frame starts from wrong contents\n");
        head.skipped += contents.n / sizeof(*c) - pending;
    }
    for (u32 n = contents.n / sizeof(*c); pending < n; ++pending)
        c[pending].data = store(gpu.mapped + c[pending].data, c[pending].bytes);
    gpu.used = 0;
    real_allocator.Reset(gpu.allocator);
    real_list.Reset(gpu.list, gpu.allocator, NULL);
}

static u64 reserve(u64 bytes) {
    gpu.used = align(gpu.used, PLACE);
    if (gpu.used + bytes > gpu.room)
        flush_copies();
    if (bytes > gpu.room) {
        uint8_t *mapped;
        ID3D12Resource *r = readback(bytes, &mapped);
        if (!r)
            return ~0ull;
        real_resource.Release(gpu.staging);
        gpu.staging = r, gpu.mapped = mapped, gpu.room = bytes;
    }
    u64 at = gpu.used;
    gpu.used += bytes;
    return at;
}

static void turn(Obj *o, u32 sub, u32 before, u32 after) {
    if (before == after || (before & D3D12_RESOURCE_STATE_COPY_SOURCE && after == D3D12_RESOURCE_STATE_COPY_SOURCE) ||
        (after & D3D12_RESOURCE_STATE_COPY_SOURCE && before == D3D12_RESOURCE_STATE_COPY_SOURCE))
        return;
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                                .Transition = {o->ptr, sub, before, after}};
    real_list.ResourceBarrier(gpu.list, 1, &b);
}

static void save_buffer(Obj *o, u64 from, u64 to) {
    enum { PIECE = 4 << 20 };
    turn(o, 0, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
    for (; from < to; from += PIECE) {
        u64 n = to - from < PIECE ? to - from : PIECE, at = reserve(n);
        real_list.CopyBufferRegion(gpu.list, gpu.staging, at, o->ptr, from, n);
        Content c = {.res = o->id, .offset = from, .bytes = n, .data = at};
        put(&contents, &c, sizeof(c));
    }
    turn(o, 0, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
}

static void turn_texture(Obj *o, int back) {
    enum { SOURCE = D3D12_RESOURCE_STATE_COPY_SOURCE };
    u32 same = 1;
    for (u32 i = 1; i < o->res.subs; ++i)
        same &= o->states[i] == o->states[0];
    for (u32 i = 0; i < (same ? 1 : o->res.subs); ++i)
        turn(o, same ? ~0u : i, back ? SOURCE : o->states[i], back ? o->states[i] : SOURCE);
}

static void save_texture(Obj *o) {
    for (u32 i = 0; i < o->res.subs; ++i) {
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT placed;
        UINT rows;
        UINT64 row, bytes = 0;
        real_device.GetCopyableFootprints(device, &o->res.desc, i, 1, 0, &placed, &rows, &row, &bytes);
        if (!bytes || bytes == ~0ull) {
            ++head.skipped;
            return;
        }
        u64 at = reserve(bytes);
        if (at == ~0ull)
            return;
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = o->ptr, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                            .SubresourceIndex = i};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = gpu.staging,
                                          .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                          .PlacedFootprint = placed};
        to.PlacedFootprint.Offset = at;
        if (!i)
            turn_texture(o, 0);
        real_list.CopyTextureRegion(gpu.list, &to, 0, 0, 0, &from, NULL);
        if (i + 1 == o->res.subs)
            turn_texture(o, 1);
        Content c = {.res = o->id, .sub = i, .bytes = bytes, .data = at, .placed = placed};
        put(&contents, &c, sizeof(c));
    }
}

static int is_texture(const Obj *o) {
    return o && o->kind == K_RES && !o->dead && o->res.desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER;
}

// Several textures may name the same memory. Only the last one that was
// activated holds something.
static int by_place(const void *a, const void *b) {
    const Obj *x = *(Obj *const *)a, *y = *(Obj *const *)b;
    if (x->res.heap != y->res.heap)
        return x->res.heap < y->res.heap ? -1 : 1;
    return x->res.offset < y->res.offset ? -1 : x->res.offset > y->res.offset;
}

static void sort(Obj **v, u32 n) { // Heap sort: no runtime library here.
    for (u32 end = n, i = n / 2; end > 1;) {
        Obj *x;
        if (i)
            x = v[--i];
        else {
            x = v[--end];
            v[end] = v[0];
        }
        u32 at = i;
        for (u32 k; (k = at * 2 + 1) < end; at = k) {
            if (k + 1 < end && by_place(&v[k], &v[k + 1]) < 0)
                ++k;
            if (by_place(&x, &v[k]) >= 0)
                break;
            v[at] = v[k];
        }
        v[at] = x;
    }
}

static void find_stale(void) {
    Obj **v = take((object_count + 1) * sizeof(*v));
    u32 n = 0;
    for (u32 i = 1; i <= object_count; ++i) {
        Obj *o = objects[i];
        if (!is_texture(o) || !o->res.heap)
            continue;
        o->res.stale = 0;
        if (!o->size) {
            D3D12_RESOURCE_ALLOCATION_INFO info;
            real_device.GetResourceAllocationInfo(device, &info, 0, 1, &o->res.desc);
            o->size = info.SizeInBytes;
        }
        v[n++] = o;
    }
    sort(v, n);
    for (u32 i = 0; i < n; ++i)
        for (u32 k = i + 1; k < n && v[k]->res.heap == v[i]->res.heap && v[k]->res.offset < v[i]->res.offset + v[i]->size;
             ++k)
            (v[i]->activated < v[k]->activated ? v[i] : v[k])->res.stale = 1;
    give(v);
}

static void save_contents(void) {
    find_stale();
    // Buffers go by address, so memory that several share is stored once.
    u64 done = 0;
    for (u32 i = 0; i < buffer_count; ++i) {
        Obj *o = buffers[i];
        u64 from = o->res.address, to = from + o->res.desc.Width;
        if (cpu_visible(&o->res.props))
            continue;
        if (from < done)
            from = done;
        if (from >= to)
            continue;
        save_buffer(o, from - o->res.address, to - o->res.address);
        done = to;
    }
    for (u32 i = 1; i <= object_count; ++i) {
        Obj *o = objects[i];
        if (!is_texture(o) || o->res.swap || o->res.stale)
            continue;
        if (o->res.desc.SampleDesc.Count > 1 || cpu_visible(&o->res.props))
            ++head.skipped;
        else
            save_texture(o);
    }
    flush_copies();
    while (upload_count)
        drop_shadow(&uploads[--upload_count]);
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i] && !objects[i]->dead && objects[i]->kind == K_RES)
            add_upload(objects[i]);
    for (u32 i = 0; i < upload_count; ++i) {
        enum { PIECE = 1 << 20 };
        Upload *u = &uploads[i];
        for (u64 at = 0; at < u->bytes; at += PIECE) {
            u64 n = u->bytes - at < PIECE ? u->bytes - at : PIECE;
            learn(u, at, n, 0);
            Content c = {.res = u->o->id, .offset = at, .bytes = n,
                         .data = store((u->shadow ? u->shadow : u->p) + at, n)};
            put(&contents, &c, sizeof(c));
        }
    }
}

static void save_slots(void) {
    head.slots = 0;
    head.slots_at = ~0ull;
    Bytes out = {0};
    for (u32 i = 0; i < dheap_count; ++i)
        for (u32 k = 0; k < dheaps[i]->dheap.NumDescriptors; ++k) {
            HeapSlot s = {dheaps[i]->id, k, dheaps[i]->views[k]};
            // A descriptor of something that is gone cannot be used.
            if (!s.view.kind || (s.view.res && !objects[s.view.res]))
                continue;
            if (s.view.counter && !objects[s.view.counter])
                s.view.counter = 0;
            put(&out, &s, sizeof(s));
            ++head.slots;
            if (out.n > 8 << 20) {
                u64 at = host(1, F_FRAME, out.p, out.n);
                head.slots_at = head.slots_at == ~0ull ? at : head.slots_at;
                out.n = 0;
            }
        }
    if (out.n) {
        u64 at = host(1, F_FRAME, out.p, out.n);
        head.slots_at = head.slots_at == ~0ull ? at : head.slots_at;
    }
    give(out.p);
}

// The caller holds the lock in the three steps.
static void arm(void) {
    memset(&head, 0, sizeof(head));
    contents.n = 0;
    events.n = 0;
    event_bytes = written = 0;
    pending = sequence = thread_count = lost = unsupported = unknown = 0;
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i])
            objects[i]->used = objects[i]->reset = 0;
    save_slots();
    preroll = 2;
    armed = 1;
    say("frame12: recording lists\n");
}

static void boundary(void) {
    if (!open_gpu()) {
        ++unsupported;
        return;
    }
    drain_all();
    save_contents();
    for (u32 i = 1; i <= object_count; ++i) {
        Obj *o = objects[i];
        if (!o || o->dead)
            continue;
        if (o->kind == K_RES)
            memcpy(o->start, o->states, o->res.subs * 4);
        if (o->kind == K_FENCE)
            *(u64 *)o->made.p = o->seen = real_fence.GetCompletedValue(o->ptr);
    }
    event(X_BOUNDARY, 0, 0);
    armed = 2;
    say_number("frame12: the frame starts, contents ", contents.n / sizeof(Content));
}

// Writes what the recording is so far. The last header counts, so a run that
// may stop at any time can do this more than once.
static void write_frame(void) {
    flush_events();
    if (gpu.image && gpu.image_ready) {
        head.image = 1 + host(1, F_DATA, gpu.pixels, (u64)gpu.image_pitch * swap_desc.Height);
        head.image_pitch = gpu.image_pitch;
    }
    // Pipelines and signatures take their root signature with them.
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i] && objects[i]->used && objects[i]->root)
            objects[objects[i]->root]->used = 1;
    Bytes out = {0};
    head.objects = 0;
    for (u32 i = 1; i <= object_count; ++i) {
        Obj *o = objects[i];
        if (!o)
            continue;
        if (!o->used && o->kind != K_RES && o->kind != K_HEAP && o->kind != K_DHEAP)
            continue;
        u32 more = o->kind == K_RES ? sizeof(Resource12) + o->res.subs * 4 : o->made.n;
        Object *w = grow(&out, align(sizeof(Object) + more, 8));
        memset(w, 0, align(sizeof(Object) + more, 8));
        *w = (Object){o->kind, o->id, align(sizeof(Object) + more, 8), o->dead};
        if (o->kind == K_RES) {
            memcpy(w + 1, &o->res, sizeof(Resource12));
            memcpy((uint8_t *)(w + 1) + sizeof(Resource12), o->start, o->res.subs * 4);
        } else {
            memcpy(w + 1, o->made.p, o->made.n);
        }
        if (o->kind == K_SIG) {
            const Signature *s = (const Signature *)o->made.p;
            const D3D12_INDIRECT_ARGUMENT_DESC *a = (const void *)(s + 1);
            for (u32 k = 0; k < s->count; ++k)
                if (a[k].Type == 3 || a[k].Type == 4 || a[k].Type >= 6)
                    head.needs_addresses = 1;
        }
        ++head.objects;
    }
    head.objects_at = host(1, F_FRAME, out.p, out.n);
    head.contents = contents.n / sizeof(Content);
    if (contents.n)
        head.contents_at = host(1, F_FRAME, contents.p, contents.n);
    give(out.p);
    head.magic = MAGIC, head.version = VERSION;
    head.threads = thread_count, head.whole = whole;
    head.events_bytes = event_bytes;
    head.lost = lost, head.unsupported = unsupported + unknown;
    head.swap_width = swap_desc.Width, head.swap_height = swap_desc.Height;
    head.swap_format = swap_desc.Format, head.swap_count = swap_desc.BufferCount, head.swap_flags = swap_desc.Flags;
    host(1, F_FRAME, &head, sizeof(head));
}

static void finish(void) {
    if (armed != 2)
        return;
    event(X_END, 0, 0);
    drain_all();
    write_frame();
    say_number("frame12: objects ", head.objects);
    say_number("frame12: descriptors ", head.slots);
    say_number("frame12: events ", sequence);
    say_number("frame12: event bytes ", event_bytes);
    say_number("frame12: threads ", thread_count);
    say_number("frame12: bytes written by the program ", written);
    say_number("frame12: resources without contents ", head.skipped);
    say_number("frame12: lists without their start ", lost);
    say_number("frame12: calls not recorded ", head.unsupported);
    say(head.image ? "frame12: complete, with its image\n" : "frame12: complete\n");
    host(3, 0, NULL, 0);
    armed = 0;
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i] && objects[i]->dead && objects[i]->kind != K_ROOT)
            discard(objects[i]);
}
