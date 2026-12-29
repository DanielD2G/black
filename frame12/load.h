// Everything a recorded frame needs, made again: files, objects and memory.
#pragma once
#include "format.h"

static const int restoring = 1;
static HANDLE heap;
static ID3D12Device8 *device;

// Text

static void say(const char *text) { OutputDebugStringA(text); }

typedef struct {
    char s[400];
    u32 n;
} Line;
static void text(Line *l, const char *s) {
    while (*s && l->n < sizeof(l->s) - 1)
        l->s[l->n++] = *s++;
    l->s[l->n] = 0;
}
static void number(Line *l, u64 v) {
    char d[24], out[24];
    u32 n = 0, k = 0;
    do
        d[n++] = '0' + v % 10;
    while (v /= 10);
    while (n)
        out[k++] = d[--n];
    out[k] = 0;
    text(l, out);
}
// Millionths as thousandths.
static void milli(Line *l, u64 micro) {
    number(l, micro / 1000);
    char f[5] = {'.', '0' + micro / 100 % 10, '0' + micro / 10 % 10, '0' + micro % 10, 0};
    text(l, f);
}
static void say_number(const char *what, u64 v) {
    Line l = {0};
    text(&l, what);
    number(&l, v);
    say(l.s);
}
static __attribute__((noreturn)) void fail(const char *what, u64 v) {
    Line l = {0};
    text(&l, "repeat: ");
    text(&l, what);
    text(&l, " ");
    number(&l, v);
    say(l.s);
    ExitProcess(2);
}

static void *take(size_t n) {
    void *p = n < 1 << 16 ? HeapAlloc(heap, HEAP_ZERO_MEMORY, n ? n : 1)
                          : VirtualAlloc(NULL, n, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!p)
        fail("no memory for", n);
    return p;
}

// Files

static HANDLE open_file(const char *name) {
    return CreateFileA(name, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
}
static void read_at(HANDLE f, u64 at, void *to, u64 n) {
    LARGE_INTEGER p = {.QuadPart = (LONGLONG)at};
    if (!SetFilePointerEx(f, p, NULL, FILE_BEGIN))
        fail("cannot seek to", at);
    for (u8 *q = to; n;) {
        DWORD part = n > 64 << 20 ? 64 << 20 : (DWORD)n, got = 0;
        if (!ReadFile(f, q, part, &got, NULL) || !got)
            fail("cannot read at", at);
        q += got, n -= got, at += got;
    }
}
static u8 *whole_file(const char *name, u64 *bytes) {
    HANDLE f = open_file(name);
    *bytes = 0;
    if (f == INVALID_HANDLE_VALUE)
        return take(16);
    LARGE_INTEGER n;
    if (!GetFileSizeEx(f, &n))
        fail("no size for a file", 0);
    u8 *p = take(n.QuadPart + 16);
    read_at(f, 0, p, n.QuadPart);
    CloseHandle(f);
    *bytes = n.QuadPart;
    return p;
}

// Options come as `name=value` words in repeat.cfg.
static char options[1024];
static u32 option(const char *name, u32 otherwise) {
    size_t n = strlen(name);
    for (const char *p = options; *p; ++p)
        if ((p == options || p[-1] <= ' ') && !memcmp(p, name, n) && p[n] == '=') {
            u32 v = 0;
            for (p += n + 1; *p >= '0' && *p <= '9'; ++p)
                v = v * 10 + *p - '0';
            return v;
        }
    return otherwise;
}

// Objects

enum { FLIGHTS = 3 };
typedef struct {
    u32 kind, id;
    void *ptr;
    const u8 *made;
    // Allocators, one for each iteration in flight
    void *sets[FLIGHTS];
    u32 first_reset; // The frame resets it before its first use.
    // Resources
    const Resource12 *res;
    u32 *states;
    u64 address;
    u8 *mapped;
    u32 written, dead, filled;
    // Descriptor heaps
    u32 type, count, step;
    u64 cpu, gpu;
    View *views;
    u32 *writer, *reader;
    // Fences
    u64 start, last, span;
    // Lists
    u32 *turns;
    u32 turn_count, turn_room, open;
    u32 touched; // The last event that used it.
} Entry;

static Header head;
static u8 *frame, *blobs, *events;
static u64 blob_bytes, event_bytes;
static HANDLE data;
static Entry *entries;
static u32 entry_count;
static Entry *swaps[8];

static void blob(const void **p, size_t n) {
    // Descriptions share blocks, and a block may already hold pointers.
    if ((u8 *)*p >= blobs && (u8 *)*p < blobs + blob_bytes)
        return;
    if ((u64)*p + n > blob_bytes)
        fail("bad position in blobs.bin", (u64)*p);
    *p = blobs + (u64)*p;
}
static Entry *entry_of(u32 id) { return id && id < entry_count && entries[id].kind ? &entries[id] : NULL; }
static void *pointer(u32 id) {
    Entry *e = entry_of(id);
    return e ? e->ptr : NULL;
}
static void object(void **p, Kind kind) {
    Entry *e = entry_of((u32)(u64)*p);
    *p = e && e->kind == (u32)kind ? e->ptr : NULL;
}

static u64 cpu_of(Slot s) {
    Entry *e = entry_of(s.heap);
    return e ? e->cpu + (u64)s.index * e->step : 0;
}
static u64 gpu_of(Slot s) {
    Entry *e = entry_of(s.heap);
    return e ? e->gpu + (u64)s.index * e->step : 0;
}
static u64 va_of(Address a) {
    Entry *e = entry_of(a.res);
    return e ? e->address + a.offset : a.res ? 0 : a.offset;
}

static int cpu_writes(const D3D12_HEAP_PROPERTIES *p) {
    return p->Type == D3D12_HEAP_TYPE_UPLOAD ||
           (p->Type == D3D12_HEAP_TYPE_CUSTOM && p->CPUPageProperty != D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE);
}

static void check(HRESULT hr, const char *what, u32 id) {
    if (SUCCEEDED(hr))
        return;
    Line l = {0};
    text(&l, "repeat: ");
    text(&l, what);
    text(&l, " failed for object ");
    number(&l, id);
    text(&l, " with ");
    number(&l, (u32)hr);
    say(l.s);
    ExitProcess(3);
}
#define DO(method, ...) (device->lpVtbl->method(device, __VA_ARGS__))
#define INTO(type, e) &IID_##type, (void **)&(e)->ptr

// The frame may keep addresses in memory of the GPU, where nothing can turn
// them into others. Black hands addresses out in order, so making the memory
// in the order of the recorded ones, and jumping over the gaps, puts every
// buffer where it was.
static u64 next_address; // Zero until the first memory says where they start.
static u32 moved;
static u64 page_up(u64 v) { return (v + 65535) & ~65535ull; }

static void jump_to(u64 want) {
    while (next_address && next_address < want) {
        u64 room = want - next_address;
        D3D12_HEAP_DESC gap = {.SizeInBytes = room < 256u << 20 ? room : 256u << 20,
                               .Properties = {.Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1},
                               .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
        ID3D12Heap *h;
        if (FAILED(DO(CreateHeap, &gap, &IID_ID3D12Heap, (void **)&h)))
            return;
        h->lpVtbl->Release(h);
        next_address += gap.SizeInBytes;
    }
}

static u64 heap_address(ID3D12Heap *h) {
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 65536, .Height = 1,
                                .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
                                .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *r;
    D3D12_HEAP_DESC d;
    h->lpVtbl->GetDesc(h, &d);
    D3D12_RESOURCE_STATES state = d.Properties.Type == D3D12_HEAP_TYPE_UPLOAD     ? D3D12_RESOURCE_STATE_GENERIC_READ
                                  : d.Properties.Type == D3D12_HEAP_TYPE_READBACK ? D3D12_RESOURCE_STATE_COPY_DEST
                                                                                  : D3D12_RESOURCE_STATE_COMMON;
    if (FAILED(DO(CreatePlacedResource, h, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)&r)))
        return 0;
    u64 at = r->lpVtbl->GetGPUVirtualAddress(r);
    r->lpVtbl->Release(r);
    return at;
}

static void make_heap(Entry *e, u64 address) {
    const D3D12_HEAP_DESC *d = (const void *)e->made;
    int aimed = address && option("addresses", 1);
    if (aimed)
        jump_to(address);
    for (int again = !next_address;; again = 0) {
        check(DO(CreateHeap, d, INTO(ID3D12Heap, e)), "CreateHeap", e->id);
        u64 at = aimed ? heap_address(e->ptr) : 0;
        if (!at)
            return;
        next_address = page_up(at + d->SizeInBytes);
        if (!again || at >= address)
            return;
        ((ID3D12Heap *)e->ptr)->lpVtbl->Release(e->ptr);
        jump_to(address);
    }
}

static void make_resource(Entry *e) {
    const Resource12 *r = e->res;
    int buffer = r->desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
    u32 state = buffer ? r->props.Type == D3D12_HEAP_TYPE_UPLOAD     ? D3D12_RESOURCE_STATE_GENERIC_READ
                         : r->props.Type == D3D12_HEAP_TYPE_READBACK ? D3D12_RESOURCE_STATE_COPY_DEST
                                                                     : D3D12_RESOURCE_STATE_COMMON
                : e->filled ? D3D12_RESOURCE_STATE_COPY_DEST : e->states[0];
    const D3D12_CLEAR_VALUE *clear = r->has_clear ? &r->clear : NULL;
    if (r->heap) {
        check(DO(CreatePlacedResource, pointer(r->heap), r->offset, &r->desc, state, clear, INTO(ID3D12Resource, e)),
              "CreatePlacedResource", e->id);
    } else {
        int aimed = buffer && r->address && option("addresses", 1);
        if (aimed)
            jump_to(r->address);
        for (int again = !next_address;; again = 0) {
            check(DO(CreateCommittedResource, &r->props, r->flags, &r->desc, state, clear, INTO(ID3D12Resource, e)),
                  "CreateCommittedResource", e->id);
            if (!aimed)
                break;
            ID3D12Resource *p = e->ptr;
            u64 at = p->lpVtbl->GetGPUVirtualAddress(p);
            next_address = page_up(at + r->desc.Width);
            if (!again || at >= r->address)
                break;
            p->lpVtbl->Release(p);
            jump_to(r->address);
        }
    }
    ID3D12Resource *p = e->ptr;
    if (!buffer)
        return;
    e->address = p->lpVtbl->GetGPUVirtualAddress(p);
    moved += e->address != r->address;
    if (cpu_writes(&r->props) || r->props.Type == D3D12_HEAP_TYPE_READBACK) {
        D3D12_RANGE none = {0, 0};
        check(p->lpVtbl->Map(p, 0, &none, (void **)&e->mapped), "Map", e->id);
    }
}

static void make_object(Entry *e) {
    const void *d = e->made;
    switch (e->kind) {
    case K_QUEUE:
        check(DO(CreateCommandQueue, d, INTO(ID3D12CommandQueue, e)), "CreateCommandQueue", e->id);
        break;
    case K_ALLOC:
        for (u32 i = 0; i < FLIGHTS; ++i)
            check(DO(CreateCommandAllocator, *(const u32 *)d, &IID_ID3D12CommandAllocator, &e->sets[i]),
                  "CreateCommandAllocator", e->id);
        e->ptr = e->sets[0];
        break;
    case K_LIST: {
        ID3D12CommandAllocator *a;
        u32 type = *(const u32 *)d;
        check(DO(CreateCommandAllocator, type, &IID_ID3D12CommandAllocator, (void **)&a), "CreateCommandAllocator", e->id);
        check(DO(CreateCommandList, 0, type, a, NULL, INTO(ID3D12GraphicsCommandList4, e)), "CreateCommandList", e->id);
        ID3D12GraphicsCommandList4 *l = e->ptr;
        l->lpVtbl->Close(l);
        break;
    }
    case K_DHEAP: {
        const D3D12_DESCRIPTOR_HEAP_DESC *h = d;
        check(DO(CreateDescriptorHeap, h, INTO(ID3D12DescriptorHeap, e)), "CreateDescriptorHeap", e->id);
        ID3D12DescriptorHeap *p = e->ptr;
        D3D12_CPU_DESCRIPTOR_HANDLE cpu;
        p->lpVtbl->GetCPUDescriptorHandleForHeapStart(p, &cpu);
        e->cpu = cpu.ptr;
        if (h->Flags & D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE) {
            D3D12_GPU_DESCRIPTOR_HANDLE gpu;
            p->lpVtbl->GetGPUDescriptorHandleForHeapStart(p, &gpu);
            e->gpu = gpu.ptr;
        }
        e->type = h->Type, e->count = h->NumDescriptors;
        e->step = device->lpVtbl->GetDescriptorHandleIncrementSize(device, h->Type);
        e->views = take(e->count * sizeof(View));
        e->writer = take(e->count * 4);
        e->reader = take(e->count * 4);
        break;
    }
    case K_ROOT: {
        const Block *b = d;
        check(DO(CreateRootSignature, 0, blobs + b->at, b->bytes, INTO(ID3D12RootSignature, e)), "CreateRootSignature",
              e->id);
        break;
    }
    case K_PSO: {
        const Pipeline *p = d;
        void *desc = (void *)(p + 1);
        if (p->kind == P_GRAPHICS) {
            graphics_blobs(desc);
            check(DO(CreateGraphicsPipelineState, desc, INTO(ID3D12PipelineState, e)), "CreateGraphicsPipelineState",
                  e->id);
        } else if (p->kind == P_COMPUTE) {
            compute_blobs(desc);
            check(DO(CreateComputePipelineState, desc, INTO(ID3D12PipelineState, e)), "CreateComputePipelineState",
                  e->id);
        } else {
            stream_blobs(desc, p->bytes);
            D3D12_PIPELINE_STATE_STREAM_DESC s = {p->bytes, desc};
            check(DO(CreatePipelineState, &s, INTO(ID3D12PipelineState, e)), "CreatePipelineState", e->id);
        }
        break;
    }
    case K_SIG: {
        const Signature *s = d;
        D3D12_COMMAND_SIGNATURE_DESC desc = {s->stride, s->count, (const void *)(s + 1), 0};
        check(DO(CreateCommandSignature, &desc, pointer(s->root), INTO(ID3D12CommandSignature, e)),
              "CreateCommandSignature", e->id);
        break;
    }
    case K_QUERY:
        check(DO(CreateQueryHeap, d, INTO(ID3D12QueryHeap, e)), "CreateQueryHeap", e->id);
        break;
    case K_FENCE:
        e->start = e->last = *(const u64 *)d;
        check(DO(CreateFence, e->start, 0, INTO(ID3D12Fence, e)), "CreateFence", e->id);
        break;
    default:
        break;
    }
}

static u64 *sort_key;
// Without a key, zero, an object goes to the end.
static int goes_before(u32 a, u32 b) {
    return sort_key[a] != sort_key[b] ? sort_key[a] - 1 < sort_key[b] - 1 : a < b;
}
static void sort_by_key(u32 *v, u32 n) {
    for (u32 end = n, i = n / 2; end > 1;) {
        u32 x;
        if (i)
            x = v[--i];
        else {
            x = v[--end];
            v[end] = v[0];
        }
        u32 at = i;
        for (u32 k; (k = at * 2 + 1) < end; at = k) {
            if (k + 1 < end && goes_before(v[k], v[k + 1]))
                ++k;
            if (goes_before(v[k], x))
                break;
            v[at] = v[k];
        }
        v[at] = x;
    }
}

static IDXGISwapChain3 *swap;
static ID3D12CommandQueue *main_queue;

static void make_swap(void) {
    if (!head.swap_width)
        return;
    IDXGIFactory2 *f;
    IDXGISwapChain1 *s;
    // Without a screen there is no tearing to allow, and the replay presents in turn.
    const UINT unused = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT | DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING;
    DXGI_SWAP_CHAIN_DESC1 d = {.Width = head.swap_width, .Height = head.swap_height, .Format = head.swap_format,
                               .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
                               .BufferCount = head.swap_count, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD,
                               .Flags = head.swap_flags & ~unused};
    check(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&f), "CreateDXGIFactory2", 0);
    check(f->lpVtbl->CreateSwapChainForHwnd(f, (IUnknown *)main_queue, GetDesktopWindow(), &d, NULL, NULL, &s),
          "CreateSwapChainForHwnd", 0);
    check(s->lpVtbl->QueryInterface(s, &IID_IDXGISwapChain3, (void **)&swap), "IDXGISwapChain3", 0);
}

static void load_objects(void) {
    const u8 *p = frame + head.objects_at;
    u32 top = 0;
    for (u32 i = 0; i < head.objects; ++i, p += ((const Object *)p)->bytes)
        if (((const Object *)p)->id > top)
            top = ((const Object *)p)->id;
    entry_count = top + 1;
    entries = take(entry_count * sizeof(*entries));
    sort_key = take(entry_count * 8);
    u32 *order = take(entry_count * 4), n = 0;
    p = frame + head.objects_at;
    for (u32 i = 0; i < head.objects; ++i, p += ((const Object *)p)->bytes) {
        const Object *o = (const Object *)p;
        Entry *e = &entries[o->id];
        e->kind = o->kind, e->id = o->id, e->dead = o->dead;
        e->made = (const u8 *)(o + 1);
        if (e->kind == K_RES) {
            e->res = (const Resource12 *)e->made;
            e->states = (u32 *)(e->res + 1);
        }
        if (e->kind == K_QUEUE && !main_queue && !((const D3D12_COMMAND_QUEUE_DESC *)e->made)->Type) {
            make_object(e);
            main_queue = e->ptr;
        }
    }
    const Content *c = (const Content *)(frame + head.contents_at);
    for (u32 i = 0; i < head.contents; ++i)
        if (entry_of(c[i].res))
            entries[c[i].res].filled = 1;
    if (!main_queue) {
        D3D12_COMMAND_QUEUE_DESC d = {0};
        check(DO(CreateCommandQueue, &d, &IID_ID3D12CommandQueue, (void **)&main_queue), "CreateCommandQueue", 0);
    }
    make_swap();
    // Memory goes first, in the order of its addresses. What has none may take
    // some, so it waits for the rest.
    for (u32 i = 1; i < entry_count; ++i) {
        const Resource12 *r = entries[i].res;
        if (r && r->address && r->heap)
            sort_key[r->heap] = r->address - r->offset;
        if (r && !r->heap)
            sort_key[i] = r->address;
    }
    for (u32 i = 1; i < entry_count; ++i)
        if (entries[i].kind == K_HEAP || (entries[i].res && !entries[i].res->heap && !entries[i].res->swap))
            order[n++] = i;
    sort_by_key(order, n);
    for (u32 i = 0; i < n; ++i) {
        Entry *e = &entries[order[i]];
        if (e->kind == K_HEAP)
            make_heap(e, sort_key[e->id]);
        else
            make_resource(e);
    }
    for (u32 i = 1; i < entry_count; ++i) {
        Entry *e = &entries[i];
        if (e->res && e->res->heap) {
            make_resource(e);
        } else if (e->res && e->res->swap) {
            u32 k = e->res->swap - 1;
            if (swap && k < 8 && SUCCEEDED(swap->lpVtbl->GetBuffer(swap, k, INTO(ID3D12Resource, e))) && !e->dead)
                swaps[k] = e;
        } else if (e->kind && !e->res && e->kind != K_HEAP && !e->ptr) {
            make_object(e);
        }
    }
}

// A queue of our own work: contents, states and marks.

static struct {
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList4 *list;
    ID3D12Fence *fence;
    HANDLE event;
    u64 value;
    ID3D12Resource *staging;
    u8 *mapped;
    u64 room, used;
} own;

static ID3D12Resource *cpu_buffer(D3D12_HEAP_TYPE type, u64 bytes, u8 **mapped) {
    D3D12_HEAP_PROPERTIES props = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
                                .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
                                .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *r;
    check(DO(CreateCommittedResource, &props, 0, &desc,
             type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST, NULL,
             &IID_ID3D12Resource, (void **)&r), "CreateCommittedResource", 0);
    check(r->lpVtbl->Map(r, 0, NULL, (void **)mapped), "Map", 0);
    return r;
}

static void idle(ID3D12CommandQueue *q) {
    check(q->lpVtbl->Signal(q, own.fence, ++own.value), "Signal", 0);
    if (own.fence->lpVtbl->GetCompletedValue(own.fence) < own.value) {
        own.fence->lpVtbl->SetEventOnCompletion(own.fence, own.value, own.event);
        WaitForSingleObject(own.event, INFINITE);
    }
}
static void idle_all(void) {
    for (u32 i = 1; i < entry_count; ++i)
        if (entries[i].kind == K_QUEUE)
            idle(entries[i].ptr);
    idle(main_queue);
}

static void open_own(void) {
    check(DO(CreateCommandAllocator, 0, &IID_ID3D12CommandAllocator, (void **)&own.allocator), "CreateCommandAllocator", 0);
    check(DO(CreateCommandList, 0, 0, own.allocator, NULL, &IID_ID3D12GraphicsCommandList4, (void **)&own.list),
          "CreateCommandList", 0);
    check(DO(CreateFence, 0, 0, &IID_ID3D12Fence, (void **)&own.fence), "CreateFence", 0);
    own.event = CreateEventA(NULL, FALSE, FALSE, NULL);
}

static void run_own(void) {
    ID3D12CommandList *l[] = {(ID3D12CommandList *)own.list};
    check(own.list->lpVtbl->Close(own.list), "Close", 0);
    main_queue->lpVtbl->ExecuteCommandLists(main_queue, 1, l);
    idle(main_queue);
    check(own.allocator->lpVtbl->Reset(own.allocator), "allocator Reset", 0);
    check(own.list->lpVtbl->Reset(own.list, own.allocator, NULL), "list Reset", 0);
    own.used = 0;
}

static u64 reserve(u64 bytes) {
    own.used = (own.used + 511) & ~511ull;
    if (own.used + bytes > own.room) {
        if (own.used)
            run_own();
        if (bytes > own.room) {
            if (own.staging)
                own.staging->lpVtbl->Release(own.staging);
            own.room = bytes > 64 << 20 ? bytes : 64 << 20;
            own.staging = cpu_buffer(D3D12_HEAP_TYPE_UPLOAD, own.room, &own.mapped);
        }
    }
    u64 at = own.used;
    own.used += bytes;
    return at;
}

static void turn_sub(ID3D12GraphicsCommandList4 *l, ID3D12Resource *r, u32 sub, u32 before, u32 after) {
    if (before == after)
        return;
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Transition = {r, sub, before, after}};
    l->lpVtbl->ResourceBarrier(l, 1, &b);
}
static void turn(ID3D12Resource *r, u32 sub, u32 before, u32 after) { turn_sub(own.list, r, sub, before, after); }
// One barrier for the whole texture when every part does the same.
static void turn_all(ID3D12GraphicsCommandList4 *l, ID3D12Resource *r, const u32 *before, const u32 *after, u32 n) {
    u32 same = 1;
    for (u32 i = 1; i < n; ++i)
        same &= before[i] == before[0] && after[i] == after[0];
    for (u32 i = 0; i < (same ? 1 : n); ++i)
        turn_sub(l, r, same ? ~0u : i, before[i], after[i]);
}
static u32 *all_as(u32 state, u32 n) {
    static u32 *v, room;
    if (n > room)
        v = take((room = n) * 4);
    for (u32 i = 0; i < n; ++i)
        v[i] = state;
    return v;
}
static void turn_in(ID3D12GraphicsCommandList4 *l, ID3D12Resource *r, u32 before, u32 after) {
    turn_sub(l, r, 0, before, after);
}

// Fills the memory as it was. After the first time, only what the frame
// writes is filled again.
static u64 filled_bytes;
static u8 *again; // By content
static void mark_contents(void) {
    const Content *c = (const Content *)(frame + head.contents_at);
    again = take(head.contents + 1);
    for (u32 i = 0; i < head.contents; ++i) {
        const Entry *e = entry_of(c[i].res);
        again[i] = e && e->res && (e->written || e->res->desc.Flags & 7);
    }
    // Buffers may name the same memory.
    for (u32 k = 1; k < entry_count; ++k) {
        const Entry *w = &entries[k];
        if (!w->res || !w->res->address || !(w->written || w->res->desc.Flags & 7))
            continue;
        u64 from = w->res->address, to = from + w->res->desc.Width;
        for (u32 i = 0; i < head.contents; ++i) {
            const Entry *e = entry_of(c[i].res);
            u64 at = e && e->res ? e->res->address : 0;
            if (at && at + c[i].offset < to && at + c[i].offset + c[i].bytes > from)
                again[i] = 1;
        }
    }
}
static void fill(int first) {
    const Content *c = (const Content *)(frame + head.contents_at);
    Entry *last = NULL;
    for (u32 i = 0; i < head.contents; ++i, ++c) {
        Entry *e = entry_of(c->res);
        if (!e || !e->ptr || (!first && !again[i]))
            continue;
        if (cpu_writes(&e->res->props)) {
            if (c->data == ~0ull)
                memset(e->mapped + c->offset, 0, c->bytes);
            else
                read_at(data, c->data, e->mapped + c->offset, c->bytes);
            continue;
        }
        int buffer = e->res->desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
        u64 at = reserve(c->bytes);
        filled_bytes += c->bytes;
        if (c->data == ~0ull)
            memset(own.mapped + at, 0, c->bytes);
        else
            read_at(data, c->data, own.mapped + at, c->bytes);
        if (buffer) {
            if (last != e)
                turn(e->ptr, 0, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
            own.list->lpVtbl->CopyBufferRegion(own.list, e->ptr, c->offset, own.staging, at, c->bytes);
            last = e;
            // Buffers go back to common when a list ends.
            if (i + 1 == head.contents || c[1].res != c->res || (!first && !again[i + 1]))
                turn(e->ptr, 0, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON);
            else if (own.used + c[1].bytes + 512 > own.room)
                last = NULL, turn(e->ptr, 0, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON);
        } else {
            if (!first && !c->sub)
                turn_all(own.list, e->ptr, e->states, all_as(D3D12_RESOURCE_STATE_COPY_DEST, e->res->subs), e->res->subs);
            D3D12_TEXTURE_COPY_LOCATION to = {.pResource = e->ptr, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                              .SubresourceIndex = c->sub};
            D3D12_TEXTURE_COPY_LOCATION from = {.pResource = own.staging,
                                                .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                                .PlacedFootprint = c->placed};
            from.PlacedFootprint.Offset = at;
            own.list->lpVtbl->CopyTextureRegion(own.list, &to, 0, 0, 0, &from, NULL);
            if (c->sub + 1 == e->res->subs)
                turn_all(own.list, e->ptr, all_as(D3D12_RESOURCE_STATE_COPY_DEST, e->res->subs), e->states, e->res->subs);
        }
    }
    if (first)
        for (u32 i = 1; i < entry_count; ++i) {
            Entry *e = &entries[i];
            if (!e->res || !e->ptr || e->res->swap || e->res->desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER ||
                e->filled)
                continue;
            for (u32 k = 1; k < e->res->subs; ++k)
                turn(e->ptr, k, e->states[0], e->states[k]);
        }
    run_own();
}

// Views

typedef struct {
    u32 kind, has;
    ID3D12Resource *res, *counter;
    u32 desc[14];
} Ready;

static Ready ready(const View *v) {
    Ready r = {.kind = v->kind, .has = v->has, .res = pointer(v->res), .counter = pointer(v->counter)};
    memcpy(r.desc, v->desc, sizeof(v->desc));
    if (v->kind == V_CBV) {
        D3D12_CONSTANT_BUFFER_VIEW_DESC d = {va_of(*(const Address *)v->desc), v->desc[4]};
        memcpy(r.desc, &d, sizeof(d));
    }
    // Without its resource the view reads as nothing.
    if (v->res && !r.res && v->kind != V_CBV)
        r.kind = V_EMPTY;
    return r;
}

static void apply(const Ready *v, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    const void *d = v->has ? v->desc : NULL;
    ID3D12Device8Vtbl *t = device->lpVtbl;
    switch (v->kind) {
    case V_CBV: t->CreateConstantBufferView(device, d, h); break;
    case V_SRV: t->CreateShaderResourceView(device, v->res, d, h); break;
    case V_UAV: t->CreateUnorderedAccessView(device, v->res, v->counter, d, h); break;
    case V_RTV: t->CreateRenderTargetView(device, v->res, d, h); break;
    case V_DSV: t->CreateDepthStencilView(device, v->res, d, h); break;
    case V_SAMPLER: t->CreateSampler(device, d, h); break;
    default: break;
    }
}

static void load_files(void) {
    u64 n;
    char *cfg = (char *)whole_file("repeat.cfg", &n);
    memcpy(options, cfg, n < sizeof(options) - 1 ? n : sizeof(options) - 1);
    frame = whole_file("frame.bin", &n);
    if (n < sizeof(head))
        fail("frame.bin has no recording", n);
    memcpy(&head, frame + n - sizeof(head), sizeof(head));
    if (head.magic != MAGIC || head.version != VERSION)
        fail("frame.bin is not complete, or from another version", head.version);
    blobs = whole_file("blobs.bin", &blob_bytes);
    events = whole_file("events.bin", &event_bytes);
    if (event_bytes < head.events_bytes)
        fail("events.bin is short", event_bytes);
    data = open_file("data.bin");
    if (data == INVALID_HANDLE_VALUE && head.contents)
        fail("no data.bin", 0);
}
