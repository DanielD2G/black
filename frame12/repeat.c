// repeat.exe: repeats a recorded D3D12 frame without the program it came
// from. It runs as a guest of Black, in the folder of the recording, so it
// goes through the same translation of D3D12 as the program. docs/frame12.md
#include "program.h"

typedef u64(WINAPI *Host)(u64 op, u64 a, const void *b, u64 c);
static Host host;

static u64 iteration;
static u32 flight, flights;
static volatile LONG remaining, exact, image_ready;
static HANDLE finished;
static ID3D12Resource *image;
static u8 *pixels;
static u32 expected, unexpected;
static LARGE_INTEGER frequency;

static u64 now(void) {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return (u64)t.QuadPart;
}
static u64 micro(u64 ticks) { return ticks * 1000000 / (u64)frequency.QuadPart; }

static void compare_memory(const Op *o, const u64 *p) {
    idle_all();
    const u8 *a = (const u8 *)p[0], *b = (const u8 *)p[1];
    static u8 *zero;
    static u64 zeros;
    if (!b) {
        if (zeros < p[2])
            zero = take(zeros = p[2]);
        b = zero;
    }
    ++expected;
    if (!memcmp(a, b, p[2]))
        return;
    u64 bad = 0, first = 0;
    for (u64 i = 0; i < p[2]; ++i)
        if (a[i] != b[i] && !bad++)
            first = i;
    ++unexpected;
    Line l = {0};
    text(&l, "repeat: memory differs, object ");
    number(&l, ((Entry *)o->self)->id);
    text(&l, " event ");
    number(&l, o->seq);
    text(&l, " bytes ");
    number(&l, bad);
    text(&l, " of ");
    number(&l, p[2]);
    text(&l, " first at ");
    number(&l, first);
    say(l.s);
}

static void copy_image(ID3D12GraphicsCommandList4 *l, ID3D12Resource *r, u32 before) {
    turn_in(l, r, before, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = r, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION to = {
        .pResource = image, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {head.swap_format, head.swap_width, head.swap_height, 1, head.image_pitch}}};
    l->lpVtbl->CopyTextureRegion(l, &to, 0, 0, 0, &from, NULL);
    turn_in(l, r, D3D12_RESOURCE_STATE_COPY_SOURCE, before);
    image_ready = 1;
}

static __attribute__((noreturn)) void broke(const Op *o, HRESULT hr) {
    Line l = {0};
    text(&l, "repeat: event ");
    number(&l, o->seq);
    text(&l, " operation ");
    number(&l, o->op);
    text(&l, " failed with ");
    number(&l, (u32)hr);
    say(l.s);
    ExitProcess(4);
}

#define V(slot) ((slot) + iteration * p_fence->span)
static void play(Thread *t, HANDLE event) {
    ID3D12Device8Vtbl *dv = device->lpVtbl;
    u64 start = now(), waiting = 0, executing = 0, presenting = 0;
    for (const Op *o = (const Op *)t->code;; o = (const Op *)((const u8 *)o + o->bytes)) {
        ID3D12GraphicsCommandList4 *l = o->self;
        const u32 *w = (const u32 *)(o + 1);
        const u64 *p = (const u64 *)w;
        void *const *q = (void *const *)w;
        HRESULT hr = 0;
        switch (o->op) {
        case L_CLOSE: hr = l->lpVtbl->Close(l); break;
        case L_RESET: hr = l->lpVtbl->Reset(l, q[0] ? ((Entry *)q[0])->sets[flight] : NULL, q[1]); break;
        case L_CLEAR_STATE: l->lpVtbl->ClearState(l, q[0]); break;
        case L_DRAW: l->lpVtbl->DrawInstanced(l, w[0], w[1], w[2], w[3]); break;
        case L_DRAW_INDEXED: l->lpVtbl->DrawIndexedInstanced(l, w[0], w[1], w[2], (INT)w[3], w[4]); break;
        case L_DISPATCH: l->lpVtbl->Dispatch(l, w[0], w[1], w[2]); break;
        case L_COPY_BUFFER: l->lpVtbl->CopyBufferRegion(l, q[0], p[2], q[1], p[3], p[4]); break;
        case L_COPY_TEXTURE: {
            const D3D12_TEXTURE_COPY_LOCATION *c = (const void *)w;
            const u32 *x = (const u32 *)(c + 2);
            l->lpVtbl->CopyTextureRegion(l, c, x[0], x[1], x[2], c + 1, x[3] ? (const D3D12_BOX *)(x + 4) : NULL);
            break;
        }
        case L_COPY_RESOURCE: l->lpVtbl->CopyResource(l, q[0], q[1]); break;
        case L_RESOLVE: l->lpVtbl->ResolveSubresource(l, q[0], w[4], q[1], w[5], w[6]); break;
        case L_TOPOLOGY: l->lpVtbl->IASetPrimitiveTopology(l, w[0]); break;
        case L_VIEWPORTS: l->lpVtbl->RSSetViewports(l, w[0], (const D3D12_VIEWPORT *)(w + 1)); break;
        case L_SCISSORS: l->lpVtbl->RSSetScissorRects(l, w[0], (const D3D12_RECT *)(w + 1)); break;
        case L_BLEND: l->lpVtbl->OMSetBlendFactor(l, w[0] ? (const FLOAT *)(w + 1) : NULL); break;
        case L_STENCIL: l->lpVtbl->OMSetStencilRef(l, w[0]); break;
        case L_PIPELINE: l->lpVtbl->SetPipelineState(l, q[0]); break;
        case L_BARRIER: l->lpVtbl->ResourceBarrier(l, w[0], (const D3D12_RESOURCE_BARRIER *)(w + 2)); break;
        case L_BUNDLE: l->lpVtbl->ExecuteBundle(l, q[0]); break;
        case L_HEAPS: l->lpVtbl->SetDescriptorHeaps(l, w[0], (ID3D12DescriptorHeap *const *)(q + 1)); break;
        case L_C_ROOT: l->lpVtbl->SetComputeRootSignature(l, q[0]); break;
        case L_G_ROOT: l->lpVtbl->SetGraphicsRootSignature(l, q[0]); break;
#define GPU(v) ((D3D12_GPU_DESCRIPTOR_HANDLE){v})
#define CPU(v) ((D3D12_CPU_DESCRIPTOR_HANDLE){v})
        case L_C_TABLE: l->lpVtbl->SetComputeRootDescriptorTable(l, w[0], GPU(p[1])); break;
        case L_G_TABLE: l->lpVtbl->SetGraphicsRootDescriptorTable(l, w[0], GPU(p[1])); break;
        case L_C_CONST: l->lpVtbl->SetComputeRoot32BitConstant(l, w[0], w[1], w[2]); break;
        case L_G_CONST: l->lpVtbl->SetGraphicsRoot32BitConstant(l, w[0], w[1], w[2]); break;
        case L_C_CONSTS: l->lpVtbl->SetComputeRoot32BitConstants(l, w[0], w[1], w + 3, w[2]); break;
        case L_G_CONSTS: l->lpVtbl->SetGraphicsRoot32BitConstants(l, w[0], w[1], w + 3, w[2]); break;
        case L_C_CBV: l->lpVtbl->SetComputeRootConstantBufferView(l, w[0], p[1]); break;
        case L_G_CBV: l->lpVtbl->SetGraphicsRootConstantBufferView(l, w[0], p[1]); break;
        case L_C_SRV: l->lpVtbl->SetComputeRootShaderResourceView(l, w[0], p[1]); break;
        case L_G_SRV: l->lpVtbl->SetGraphicsRootShaderResourceView(l, w[0], p[1]); break;
        case L_C_UAV: l->lpVtbl->SetComputeRootUnorderedAccessView(l, w[0], p[1]); break;
        case L_G_UAV: l->lpVtbl->SetGraphicsRootUnorderedAccessView(l, w[0], p[1]); break;
        case L_INDEX: l->lpVtbl->IASetIndexBuffer(l, w[0] ? (const D3D12_INDEX_BUFFER_VIEW *)(p + 1) : NULL); break;
        case L_VERTEX:
            l->lpVtbl->IASetVertexBuffers(l, w[0], w[1], w[2] ? (const D3D12_VERTEX_BUFFER_VIEW *)(p + 2) : NULL);
            break;
        case L_TARGETS: {
            const D3D12_CPU_DESCRIPTOR_HANDLE *h = (const void *)(p + 2);
            l->lpVtbl->OMSetRenderTargets(l, w[0], w[3] ? h : NULL, w[1], w[2] ? h + w[3] : NULL);
            break;
        }
        case L_CLEAR_DSV: {
            FLOAT z;
            memcpy(&z, w + 3, 4);
            l->lpVtbl->ClearDepthStencilView(l, CPU(p[0]), w[2], z, (UINT8)w[4], w[5],
                                             w[5] ? (const D3D12_RECT *)(w + 6) : NULL);
            break;
        }
        case L_CLEAR_RTV:
            l->lpVtbl->ClearRenderTargetView(l, CPU(p[0]), (const FLOAT *)(w + 2), w[6],
                                             w[6] ? (const D3D12_RECT *)(w + 7) : NULL);
            break;
        case L_CLEAR_UAV_UINT:
            l->lpVtbl->ClearUnorderedAccessViewUint(l, GPU(p[0]), CPU(p[1]), q[2], w + 7, w[6],
                                                    w[6] ? (const D3D12_RECT *)(w + 11) : NULL);
            break;
        case L_CLEAR_UAV_FLOAT:
            l->lpVtbl->ClearUnorderedAccessViewFloat(l, GPU(p[0]), CPU(p[1]), q[2], (const float *)(w + 7), w[6],
                                                     w[6] ? (const D3D12_RECT *)(w + 11) : NULL);
            break;
        case L_DISCARD: {
            D3D12_DISCARD_REGION r = {w[3], w[3] ? (const D3D12_RECT *)(w + 6) : NULL, w[4], w[5]};
            l->lpVtbl->DiscardResource(l, q[0], w[2] ? &r : NULL);
            break;
        }
        case L_BEGIN_QUERY: l->lpVtbl->BeginQuery(l, q[0], w[2], w[3]); break;
        case L_END_QUERY: l->lpVtbl->EndQuery(l, q[0], w[2], w[3]); break;
        case L_RESOLVE_QUERY: l->lpVtbl->ResolveQueryData(l, q[0], w[6], w[7], w[8], q[1], p[2]); break;
        case L_PREDICATION: l->lpVtbl->SetPredication(l, q[0], p[1], w[4]); break;
        case L_INDIRECT: l->lpVtbl->ExecuteIndirect(l, q[0], w[10], q[1], p[3], q[2], p[4]); break;
        case L_RESOLVE_REGION: {
            const u32 *x = w + 4;
            l->lpVtbl->ResolveSubresourceRegion(l, q[0], x[1], x[2], x[3], q[1], x[5],
                                                x[8] ? (D3D12_RECT *)(x + 9) : NULL, x[6], x[7]);
            break;
        }
        case L_IMMEDIATE: {
            const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER *x = (const void *)(p + 1);
            l->lpVtbl->WriteBufferImmediate(l, w[0], x, (const D3D12_WRITEBUFFERIMMEDIATE_MODE *)(x + w[0]));
            break;
        }
        case L_BEGIN_PASS: {
            const D3D12_RENDER_PASS_RENDER_TARGET_DESC *x = (const void *)(p + 2);
            l->lpVtbl->BeginRenderPass(l, w[0], x, w[1] ? (const void *)(x + w[0]) : NULL, w[2]);
            break;
        }
        case L_END_PASS: l->lpVtbl->EndRenderPass(l); break;
        case Q_EXECUTE: {
            ID3D12CommandQueue *c = o->self;
            u64 from = now();
            if (w[0])
                c->lpVtbl->ExecuteCommandLists(c, w[0], (ID3D12CommandList *const *)(q + 1));
            executing += now() - from;
            break;
        }
        case Q_SIGNAL: case Q_WAIT: {
            ID3D12CommandQueue *c = o->self;
            Entry *p_fence = q[0];
            hr = o->op == Q_SIGNAL ? c->lpVtbl->Signal(c, p_fence->ptr, V(p[1]))
                                   : c->lpVtbl->Wait(c, p_fence->ptr, V(p[1]));
            break;
        }
        case F_SIGNAL: {
            ID3D12Fence *f = o->self;
            Entry *p_fence = q[0];
            hr = f->lpVtbl->Signal(f, V(p[1]));
            break;
        }
        case F_SEEN: {
            ID3D12Fence *f = o->self;
            Entry *p_fence = q[0];
            if (f->lpVtbl->GetCompletedValue(f) >= V(p[1]))
                break;
            u64 from = now();
            f->lpVtbl->SetEventOnCompletion(f, V(p[1]), event);
            WaitForSingleObject(event, INFINITE);
            waiting += now() - from;
            break;
        }
        case Q_PRESENT: {
            u64 from = now();
            if (swap)
                hr = swap->lpVtbl->Present(swap, 0, 0);
            presenting += now() - from;
            break;
        }
        case A_RESET: {
            ID3D12CommandAllocator *a = ((Entry *)o->self)->sets[flight];
            hr = a->lpVtbl->Reset(a);
            break;
        }
        case D_VIEW: apply((const Ready *)(p + 1), CPU(p[0])); break;
        case D_COPY: {
            u32 nd = w[1], ns = w[2];
            const D3D12_CPU_DESCRIPTOR_HANDLE *to = (const void *)(p + 2), *from = to + nd;
            const u32 *nto = (const u32 *)(from + ns), *nfrom = nto + nd;
            if (nd == 1 && ns == 1 && *nto == *nfrom)
                dv->CopyDescriptorsSimple(device, *nto, *to, *from, w[0]);
            else
                dv->CopyDescriptors(device, nd, to, nto, ns, from, nfrom, w[0]);
            break;
        }
        case M_WRITE:
            if (q[1])
                memcpy(q[0], q[1], p[2]);
            else
                memset(q[0], 0, p[2]);
            break;
        case M_EXPECT: compare_memory(o, p); break;
        case X_WAIT: {
            Thread *other = o->self;
            if (other->done >= (LONG)p[0])
                break;
            u64 from = now();
            for (u32 n = 0; other->done < (LONG)p[0]; ++n) {
                if (n < 64)
                    YieldProcessor();
                else
                    Sleep(0);
            }
            waiting += now() - from;
            break;
        }
        case X_IMAGE:
            if (exact && image)
                copy_image(l, q[0], w[2]);
            break;
        case X_HALT:
            t->busy = now() - start - waiting;
            t->waiting = waiting, t->executing = executing, t->presenting = presenting;
            return;
        default: fail("unknown operation", o->op);
        }
        if (FAILED(hr))
            broke(o, hr);
        if (o->post)
            InterlockedExchange(&t->done, (LONG)o->seq);
    }
}

static DWORD WINAPI worker(void *arg) {
    Thread *t = arg;
    HANDLE event = CreateEventA(NULL, FALSE, FALSE, NULL);
    for (;;) {
        WaitForSingleObject(t->go, INFINITE);
        play(t, event);
        if (!InterlockedDecrement(&remaining))
            SetEvent(finished);
    }
    return 0;
}

// Marks around a repetition, for the time of the GPU.
static struct {
    ID3D12CommandAllocator *allocators[FLIGHTS];
    ID3D12GraphicsCommandList4 *before[FLIGHTS], *after[FLIGHTS];
    ID3D12QueryHeap *queries;
    ID3D12Resource *results;
    u64 *ticks, frequency;
    ID3D12Fence *fence;
} marks;

static void open_marks(void) {
    D3D12_QUERY_HEAP_DESC d = {.Type = D3D12_QUERY_HEAP_TYPE_TIMESTAMP, .Count = 2 * FLIGHTS};
    check(DO(CreateQueryHeap, &d, &IID_ID3D12QueryHeap, (void **)&marks.queries), "CreateQueryHeap", 0);
    check(DO(CreateFence, 0, 0, &IID_ID3D12Fence, (void **)&marks.fence), "CreateFence", 0);
    marks.results = cpu_buffer(D3D12_HEAP_TYPE_READBACK, 2 * FLIGHTS * 8, (u8 **)&marks.ticks);
    main_queue->lpVtbl->GetTimestampFrequency(main_queue, &marks.frequency);
    for (u32 i = 0; i < FLIGHTS; ++i) {
        check(DO(CreateCommandAllocator, 0, &IID_ID3D12CommandAllocator, (void **)&marks.allocators[i]),
              "CreateCommandAllocator", 0);
        for (u32 k = 0; k < 2; ++k) {
            ID3D12GraphicsCommandList4 **l = k ? &marks.after[i] : &marks.before[i];
            check(DO(CreateCommandList, 0, 0, marks.allocators[i], NULL, &IID_ID3D12GraphicsCommandList4, (void **)l),
                  "CreateCommandList", 0);
            (*l)->lpVtbl->Close(*l);
        }
    }
}

// Leave texture states and descriptors as the frame expects them. Submitted
// lists still read their descriptors, so those wait until the GPU is done.
static void rewind_states(ID3D12GraphicsCommandList4 *l) {
    for (u32 i = 1; i < entry_count; ++i) {
        Entry *e = &entries[i];
        if (e->res && e->turns)
            turn_all(l, e->ptr, e->turns, e->states, e->res->subs);
    }
}

// The descriptors that the frame leaves different, as it found them. They have
// heaps of their own, one for each type, so that they go back in a few copies.
static struct {
    Entry *heap;
    u32 index, count;
    u64 from;
} *kept;
static u32 kept_count;

static void keep_views(void) {
    u32 room[D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES] = {0}, used[D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES] = {0};
    u64 start[D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES] = {0};
#define CHANGES(t) ((t)->first.kind && memcmp(&(t)->first, &(t)->heap->views[(t)->index], sizeof(View)))
    for (u32 i = 0; i < touched_count; ++i)
        room[touched[i].heap->type] += CHANGES(&touched[i]);
    for (u32 i = 0; i < D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES; ++i)
        if (room[i]) {
            D3D12_DESCRIPTOR_HEAP_DESC d = {.Type = i, .NumDescriptors = room[i]};
            ID3D12DescriptorHeap *h;
            D3D12_CPU_DESCRIPTOR_HANDLE cpu;
            check(DO(CreateDescriptorHeap, &d, &IID_ID3D12DescriptorHeap, (void **)&h), "CreateDescriptorHeap", 0);
            h->lpVtbl->GetCPUDescriptorHandleForHeapStart(h, &cpu);
            start[i] = cpu.ptr;
        }
    kept = take((touched_count + 1) * sizeof(*kept));
    for (u32 i = 0; i < touched_count; ++i) {
        const Touched *t = &touched[i];
        if (!CHANGES(t))
            continue;
        Entry *h = t->heap;
        u64 at = start[h->type] + (u64)used[h->type]++ * h->step;
        Ready r = ready(&t->first);
        apply(&r, CPU(at));
        u32 last = kept_count - 1;
        if (kept_count && kept[last].heap == h && kept[last].index + kept[last].count == t->index)
            ++kept[last].count;
        else
            kept[kept_count].heap = h, kept[kept_count].index = t->index, kept[kept_count].count = 1,
            kept[kept_count++].from = at;
    }
}
static void rewind_views(void) {
    for (u32 i = 0; i < kept_count; ++i) {
        const Entry *h = kept[i].heap;
        device->lpVtbl->CopyDescriptorsSimple(device, kept[i].count, CPU(h->cpu + (u64)kept[i].index * h->step),
                                              CPU(kept[i].from), h->type);
    }
}

// The frame started on a certain buffer of the swap chain. Its views and its
// pointers move to the buffer that is next now.
static struct {
    Entry *heap;
    u32 index;
} *output_views;
static u32 output_view_count;
static ID3D12Resource *outputs[8];

static void find_outputs(void) {
    if (!swap)
        return;
    for (u32 pass = 0; pass < 2; ++pass) {
        u32 n = 0;
        for (u32 i = 1; i < entry_count; ++i)
            for (u32 k = 0; entries[i].kind == K_DHEAP && k < entries[i].count; ++k) {
                const View *v = &entries[i].views[k];
                Entry *r = v->kind == V_CBV ? NULL : entry_of(v->res);
                if (!r || !r->res->swap)
                    continue;
                if (pass)
                    output_views[n].heap = &entries[i], output_views[n].index = k;
                ++n;
            }
        if (!pass)
            output_views = take((n + 1) * sizeof(*output_views)), output_view_count = n;
    }
    for (u32 i = 0; i < 8; ++i)
        if (swaps[i])
            outputs[i] = swaps[i]->ptr;
}

static void turn_outputs(void) {
    if (!swap)
        return;
    u32 n = head.swap_count, shift = swap->lpVtbl->GetCurrentBackBufferIndex(swap) + n - head.swap_index;
    static u32 last = ~0u;
    if (shift % n == last)
        return;
    last = shift % n;
    for (u32 i = 0; i < fix_count; ++i)
        *fixes[i].at = outputs[(fixes[i].index + shift) % n];
    for (u32 i = 0; i < output_view_count; ++i) {
        Entry *h = output_views[i].heap;
        const View *v = &h->views[output_views[i].index];
        Ready r = ready(v);
        r.res = outputs[(entry_of(v->res)->res->swap - 1 + shift) % n];
        apply(&r, CPU(h->cpu + (u64)output_views[i].index * h->step));
    }
}

typedef struct {
    u64 wall, busy, waiting, executing, presenting, rewind, gpu, whole;
} Times;

static void begin(ID3D12GraphicsCommandList4 *l, u32 i) {
    (void)i;
    check(l->lpVtbl->Reset(l, marks.allocators[flight], NULL), "list Reset", 0);
}
static void run(ID3D12GraphicsCommandList4 *l) {
    ID3D12CommandList *all[] = {(ID3D12CommandList *)l};
    check(l->lpVtbl->Close(l), "Close", 0);
    main_queue->lpVtbl->ExecuteCommandLists(main_queue, 1, all);
}

static void wait_for(u64 v) {
    if (marks.fence->lpVtbl->GetCompletedValue(marks.fence) >= v)
        return;
    marks.fence->lpVtbl->SetEventOnCompletion(marks.fence, v, own.event);
    WaitForSingleObject(own.event, INFINITE);
}

static u64 gpu_time(u32 set) {
    u64 a = marks.ticks[set * 2], b = marks.ticks[set * 2 + 1];
    return b > a && marks.frequency ? (b - a) * 1000000 / marks.frequency : 0;
}

static Times repeat(int fill_first) {
    Times t = {0};
    u64 whole = now();
    flight = iteration % flights;
    if (iteration >= flights)
        wait_for(iteration + 1 - flights);
    if (iteration >= flights)
        t.gpu = gpu_time(flight);
    if (fill_first)
        fill(0);
    turn_outputs();
    check(marks.allocators[flight]->lpVtbl->Reset(marks.allocators[flight]), "allocator Reset", 0);
    begin(marks.before[flight], 0);
    marks.before[flight]->lpVtbl->EndQuery(marks.before[flight], marks.queries, D3D12_QUERY_TYPE_TIMESTAMP, flight * 2);
    run(marks.before[flight]);
    remaining = 0;
    for (u32 i = 0; i < head.threads; ++i) {
        threads[i].done = 0;
        remaining += threads[i].used;
    }
    u64 start = now();
    for (u32 i = 1; i < entry_count; ++i)
        if (entries[i].kind == K_ALLOC && entries[i].touched && !entries[i].first_reset) {
            ID3D12CommandAllocator *a = entries[i].sets[flight];
            check(a->lpVtbl->Reset(a), "allocator Reset", i);
        }
    for (u32 i = 0; i < head.threads; ++i)
        if (threads[i].used)
            SetEvent(threads[i].go);
    WaitForSingleObject(finished, INFINITE);
    t.wall = now() - start;
    for (u32 i = 0; i < head.threads; ++i) {
        t.busy += threads[i].busy, t.waiting += threads[i].waiting;
        t.executing += threads[i].executing, t.presenting += threads[i].presenting;
    }
    ID3D12GraphicsCommandList4 *l = marks.after[flight];
    begin(l, 1);
    l->lpVtbl->EndQuery(l, marks.queries, D3D12_QUERY_TYPE_TIMESTAMP, flight * 2 + 1);
    l->lpVtbl->ResolveQueryData(l, marks.queries, D3D12_QUERY_TYPE_TIMESTAMP, flight * 2, 2, marks.results, flight * 16);
    u64 from = now();
    rewind_states(l);
    run(l);
    t.rewind = now() - from;
    ++iteration;
    main_queue->lpVtbl->Signal(main_queue, marks.fence, iteration);
    if (flights == 1) {
        wait_for(iteration);
        t.gpu = gpu_time(flight);
        from = now();
        rewind_views();
        t.rewind += now() - from;
    }
    t.whole = now() - whole;
    return t;
}

// Compares the image of a repetition with the one of the program.
static u32 compare_image(void) {
    u64 bytes = (u64)head.image_pitch * head.swap_height;
    static u8 *wanted;
    if (!wanted) {
        wanted = take(bytes);
        read_at(data, head.image - 1, wanted, bytes);
    }
    u64 different = 0, sum = 0;
    u32 most = 0;
    for (u32 y = 0; y < head.swap_height; ++y) {
        const u8 *a = pixels + (u64)y * head.image_pitch, *b = wanted + (u64)y * head.image_pitch;
        if (!memcmp(a, b, head.swap_width * 4))
            continue;
        for (u32 x = 0; x < head.swap_width; ++x) {
            u32 d = 0;
            for (u32 k = 0; k < 4; ++k) {
                u32 v = a[x * 4 + k] > b[x * 4 + k] ? a[x * 4 + k] - b[x * 4 + k] : b[x * 4 + k] - a[x * 4 + k];
                d = v > d ? v : d;
            }
            different += d != 0, sum += d;
            most = d > most ? d : most;
        }
    }
    u64 all = (u64)head.swap_width * head.swap_height;
    Line l = {0};
    text(&l, "repeat: image ");
    text(&l, different ? "differs" : "matches");
    text(&l, " pixels=");
    number(&l, different);
    text(&l, " of ");
    number(&l, all);
    text(&l, " most=");
    number(&l, most);
    text(&l, " mean_thousandths=");
    number(&l, sum * 1000 / all);
    say(l.s);
    if (host)
        host(1, 5, pixels, bytes), host(3, 0, NULL, 0);
    return different != 0;
}

static u64 median(u64 *v, u32 n) {
    for (u32 i = 1; i < n; ++i) {
        u64 x = v[i];
        u32 k = i;
        for (; k && v[k - 1] > x; --k)
            v[k] = v[k - 1];
        v[k] = x;
    }
    return n ? v[n / 2] : 0;
}

static void report(const Times *all, u32 n) {
    static const char *const names[] = {"wall", "busy", "wait", "execute", "present", "rewind", "gpu", "whole"};
    u64 *v = take(n * 8 + 8);
    Line l = {0};
    text(&l, "repeat: median_ms");
    for (u32 k = 0; k < 8; ++k) {
        for (u32 i = 0; i < n; ++i)
            v[i] = ((const u64 *)&all[i])[k];
        u64 m = median(v, n);
        text(&l, " ");
        text(&l, names[k]);
        text(&l, "=");
        milli(&l, k == 6 ? m : micro(m));
    }
    say(l.s);
}

uint64_t entry(void) {
    QueryPerformanceFrequency(&frequency);
    u64 start = now();
    heap = GetProcessHeap();
    host = (Host)(void *)GetProcAddress(GetModuleHandleA("kernel32.dll"), "BlackFrame12");
    load_files();
    serial = option("serial", 0);
    flights = option("flights", 1);
    if (!flights || flights > FLIGHTS || head.whole)
        flights = 1;
    u32 checks = head.whole ? 1 : option("exact", 2), loops = head.whole ? 0 : option("loops", 60);
    check(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device), "D3D12CreateDevice", 0);
    load_objects();
    open_own();
    open_marks();
    fill(1);
    build();
    mark_contents();
    keep_views();
    find_outputs();
    if (head.image)
        image = cpu_buffer(D3D12_HEAP_TYPE_READBACK, (u64)head.image_pitch * head.swap_height, &pixels);
    finished = CreateEventA(NULL, FALSE, FALSE, NULL);
    for (u32 i = 0; i < head.threads; ++i)
        if (threads[i].used) {
            threads[i].go = CreateEventA(NULL, FALSE, FALSE, NULL);
            CreateThread(NULL, 0, worker, &threads[i], 0, NULL);
        }
    say_number("repeat: objects ", head.objects);
    say_number("repeat: events ", program_events);
    say_number("repeat: threads ", head.threads);
    say_number("repeat: waits between threads ", waits);
    say_number("repeat: lists that were not recorded ", missing);
    say_number("repeat: calls that were not recorded ", head.unsupported);
    say_number("repeat: resources without contents ", head.skipped);
    say_number("repeat: buffers at another address ", moved);
    if (moved && head.needs_addresses)
        say("repeat: warning: the frame uses addresses that the GPU reads, and they moved");
    say_number("repeat: megabytes loaded ", filled_bytes >> 20);
    say_number("repeat: load_ms ", micro(now() - start) / 1000);
    u32 failed = 0;
    if (flights > 1 && kept_count)
        say_number("repeat: warning: with one frame in flight, these ranges of descriptors would go back ", kept_count);
    exact = 1;
    u32 wanted = flights;
    flights = 1;
    for (u32 i = 0; i < checks; ++i) {
        image_ready = 0;
        repeat(i > 0);
        idle_all();
        if (image && image_ready)
            failed |= compare_image();
        else if (!head.whole)
            say("repeat: no image to compare"), failed = 1;
    }
    if (head.whole) {
        say_number("repeat: memory checks ", expected);
        say_number("repeat: memory checks that differ ", unexpected);
        return unexpected || missing ? 1 : expected ? 0 : 5;
    }
    exact = 0;
    if (loops) {
        // Iterations keep counting, so the fences keep growing.
        flights = wanted;
        for (u32 i = 0; i < flights * 2; ++i)
            repeat(0);
        Times *all = take(loops * sizeof(*all));
        u64 from = now();
        for (u32 i = 0; i < loops; ++i)
            all[i] = repeat(0);
        u64 took = micro(now() - from);
        report(all, loops);
        Line l = {0};
        text(&l, "repeat: loops=");
        number(&l, loops);
        text(&l, " flights=");
        number(&l, flights);
        text(&l, " frame_ms=");
        milli(&l, took / loops);
        say(l.s);
        for (u32 i = 0; i < head.threads; ++i)
            if (threads[i].used) {
                Line x = {0};
                text(&x, "repeat: thread ");
                number(&x, i);
                text(&x, " busy_ms=");
                milli(&x, micro(threads[i].busy));
                text(&x, " wait_ms=");
                milli(&x, micro(threads[i].waiting));
                say(x.s);
            }
        idle_all();
        rewind_views();
        // The repetitions must not have left anything different behind.
        flights = 1;
        exact = 1, image_ready = 0;
        repeat(1);
        idle_all();
        if (image && image_ready)
            failed |= compare_image();
    }
    return failed;
}
