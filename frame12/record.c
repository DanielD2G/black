// frame12.dll: records one D3D12 frame of the program that runs in Black.
// It wraps the COM tables of the device, follows every object from its
// creation and, when it is told to, stores what a frame needs and every call
// that the frame makes. repeat.c plays it back. docs/frame12.md
#include "lists.h"

static ID3D12Device8Vtbl real_device;
static ID3D12CommandQueueVtbl real_queue;
static ID3D12CommandAllocatorVtbl real_allocator;
static ID3D12FenceVtbl real_fence;
static ID3D12ResourceVtbl real_resource;
static ID3D12PipelineLibrary1Vtbl real_library;
static IDXGIFactory2Vtbl real_factory;
static IDXGISwapChain4Vtbl real_swap;
static ULONG(WINAPI *real_release[K_COUNT])(IUnknown *);

static ID3D12Device8 *device;
static DXGI_SWAP_CHAIN_DESC1 swap_desc;
static u64 clock_now;

typedef struct {
    u32 slot;
    void *call;
} Hook;

// Points the entries of a COM table at this library. Objects of a type share
// their table most of the time, so this usually finds the work done.
static void patch(void *object, void *real, size_t bytes, const Hook *hooks, u32 n) {
    void **table = *(void ***)object;
    if (table[hooks[0].slot] == hooks[0].call)
        return;
    DWORD old;
    VirtualProtect(table, bytes, PAGE_READWRITE, &old);
    memcpy(real, table, bytes);
    for (u32 i = 0; i < n; ++i)
        table[hooks[i].slot] = hooks[i].call;
}
#define SLOT(type, method) (offsetof(type##Vtbl, method) / sizeof(void *))
#define PATCH(object, real, hooks) patch(object, &(real), sizeof(real), hooks, sizeof(hooks) / sizeof(*(hooks)))

// The address may be given to another object as soon as the last reference is
// gone, so the two steps are one for every other thread.
static void finish(void);
static void write_frame(void);
static ULONG released(void *p, Kind kind) {
    EnterCriticalSection(&lock);
    ULONG left = real_release[kind]((IUnknown *)p);
    Obj *o = left ? NULL : find(p);
    if (o && o->kind == kind && !o->res.swap) {
        if (kind == K_RES)
            drop_buffer(o);
        drop(o);
    }
    LeaveCriticalSection(&lock);
    return left;
}
#define RELEASE(name, kind)                                                                                            \
    static ULONG WINAPI name(IUnknown *p) { return released(p, kind); }
RELEASE(release_queue, K_QUEUE)
RELEASE(release_allocator, K_ALLOC)
RELEASE(release_list, K_LIST)
RELEASE(release_heap, K_HEAP)
RELEASE(release_dheap, K_DHEAP)
RELEASE(release_root, K_ROOT)
RELEASE(release_pso, K_PSO)
RELEASE(release_sig, K_SIG)
RELEASE(release_query, K_QUERY)
RELEASE(release_fence, K_FENCE)

// For the types where only the release matters.
static void patch_release(void *object, Kind kind, void *hook) {
    void **table = *(void ***)object;
    if (table[2] == hook)
        return;
    DWORD old;
    VirtualProtect(table, 24, PAGE_READWRITE, &old);
    real_release[kind] = (ULONG(WINAPI *)(IUnknown *))table[2];
    table[2] = hook;
}

#define OPEN() EnterCriticalSection(&lock)
#define SHUT() LeaveCriticalSection(&lock)
#define MADE(out) (SUCCEEDED(hr) && (out) && *(out))

// Resources

static int written_by_cpu(const D3D12_HEAP_PROPERTIES *p) {
    return p->Type == D3D12_HEAP_TYPE_UPLOAD ||
           (p->Type == D3D12_HEAP_TYPE_CUSTOM && p->CPUPageProperty != D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE);
}
static int cpu_visible(const D3D12_HEAP_PROPERTIES *p) {
    return p->Type == D3D12_HEAP_TYPE_READBACK || written_by_cpu(p);
}

// The memory the program writes directly, with what the recording knows of it.
// A copy tells what changed. When there is no room for it, a digest does.
enum { BIG = 1 << 16, SMALL = 1 << 12 };
typedef struct {
    Obj *o;
    uint8_t *p, *shadow;
    u64 *digests; // By small block
    u64 bytes;
} Upload;
static Upload *uploads;
static u32 upload_count, upload_room;

static void learn(Upload *u, u64 at, u64 n, int blank) {
    static uint8_t zeros[SMALL];
    if (u->shadow)
        memcpy(u->shadow + at, u->p + at, n);
    else
        for (u64 k = 0; k < n; k += SMALL)
            u->digests[(at + k) / SMALL] = digest(blank ? zeros : u->p + at + k, n - k < SMALL ? n - k : SMALL);
}

static int differs(const Upload *u, u64 at, u64 n) {
    if (u->shadow)
        return memcmp(u->p + at, u->shadow + at, n) != 0;
    for (u64 k = 0; k < n; k += SMALL)
        if (u->digests[(at + k) / SMALL] != digest(u->p + at + k, n - k < SMALL ? n - k : SMALL))
            return 1;
    return 0;
}

static void drop_shadow(Upload *u) {
    if (u->shadow)
        VirtualFree(u->shadow, 0, MEM_RELEASE);
    give(u->digests);
}

static void add_upload(Obj *o) {
    ID3D12Resource *r = o->ptr;
    if (!written_by_cpu(&o->res.props) || o->res.desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER)
        return;
    if (!o->mapped) {
        D3D12_RANGE none = {0, 0};
        void *p = NULL;
        if (FAILED(real_resource.Map(r, 0, &none, &p)) || !p)
            return;
        o->mapped = p;
    }
    u64 bytes = o->res.desc.Width;
    for (u32 i = 0; i < upload_count; ++i)
        if (o->mapped >= uploads[i].p && o->mapped + bytes <= uploads[i].p + uploads[i].bytes)
            return;
    if (upload_count == upload_room) {
        u32 room = upload_room ? upload_room * 2 : 256;
        Upload *all = take(room * sizeof(*all));
        if (uploads)
            memcpy(all, uploads, upload_count * sizeof(*all));
        give(uploads);
        uploads = all;
        upload_room = room;
    }
    uint8_t *shadow = VirtualAlloc(NULL, bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    u64 *digests = shadow ? NULL : take((bytes / SMALL + 1) * 8);
    Upload *u = &uploads[upload_count++];
    *u = (Upload){o, o->mapped, shadow, digests, bytes};
    // Memory that appears during the frame starts blank.
    for (u64 at = 0; digests && at < bytes; at += SMALL)
        learn(u, at, bytes - at < SMALL ? bytes - at : SMALL, 1);
}

static void drop_upload(Obj *o) {
    for (u32 i = 0; i < upload_count; ++i)
        if (uploads[i].o == o) {
            drop_shadow(&uploads[i]);
            uploads[i] = uploads[--upload_count];
            // Another buffer may still use a part of that memory.
            for (u32 id = 1; id <= object_count; ++id) {
                Obj *other = objects[id];
                if (other && other != o && !other->dead && other->kind == K_RES && other->mapped)
                    add_upload(other);
            }
            return;
        }
}

static int blank(const uint8_t *p, u64 n) { return !p[0] && (n < 2 || !memcmp(p, p + 1, n - 1)); }

static u64 store(const void *p, u64 n) { return blank(p, n) ? ~0ull : host(1, F_DATA, p, n); }

// Stores what the program wrote since the last look, in blocks of 4 KB.
static u64 written;
static void scan_uploads(void) {
    for (u32 i = 0; i < upload_count; ++i) {
        Upload *u = &uploads[i];
        for (u64 at = 0; at < u->bytes; at += BIG) {
            u64 big = u->bytes - at < BIG ? u->bytes - at : BIG;
            if (!differs(u, at, big))
                continue;
            u64 from = 0, to = 0;
            for (u64 k = 0; k <= big; k += SMALL) {
                u64 small = k >= big ? 0 : big - k < SMALL ? big - k : SMALL;
                int changed = small && differs(u, at + k, small);
                if (changed) {
                    if (from == to)
                        from = k;
                    to = k + small;
                }
                if (from != to && (!changed || k + SMALL >= big)) {
                    learn(u, at + from, to - from, 0);
                    Chunk *c = event(M_WRITE, u->o->id, sizeof(Chunk));
                    *c = (Chunk){at + from, to - from, store((u->shadow ? u->shadow : u->p) + at + from, to - from)};
                    written += to - from;
                    from = to = 0;
                }
            }
        }
    }
}

static HRESULT WINAPI resource_map(ID3D12Resource *r, UINT sub, const D3D12_RANGE *range, void **out) {
    HRESULT hr = real_resource.Map(r, sub, range, out);
    if (FAILED(hr) || !out || !*out)
        return hr;
    OPEN();
    Obj *o = find(r);
    if (o && o->res.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER) {
        o->mapped = *out;
        if (whole && armed && o->res.props.Type == D3D12_HEAP_TYPE_READBACK) {
            u64 from = range ? range->Begin : 0, to = range ? range->End : o->res.desc.Width;
            if (to > from && to <= o->res.desc.Width && to - from <= 64 << 20) {
                Chunk c = {from, to - from, store(o->mapped + from, to - from)};
                *(Chunk *)event(M_EXPECT, o->id, sizeof(c)) = c;
                o->used = 1;
                write_frame();
            }
        }
    }
    SHUT();
    return hr;
}

static HRESULT WINAPI resource_write(ID3D12Resource *r, UINT sub, const D3D12_BOX *box, const void *p, UINT row,
                                     UINT slice) {
    refuse("WriteToSubresource");
    return real_resource.WriteToSubresource(r, sub, box, p, row, slice);
}

static void drop_resource(Obj *o) {
    drop_upload(o);
    drop_buffer(o);
    drop(o);
}

static ULONG WINAPI resource_release(ID3D12Resource *r) {
    OPEN();
    ULONG left = real_resource.Release(r);
    Obj *o = left ? NULL : find(r);
    if (o && !o->res.swap)
        drop_resource(o);
    SHUT();
    return left;
}

static const Hook resource_hooks[] = {
    {SLOT(ID3D12Resource, Map), resource_map},
    {SLOT(ID3D12Resource, Release), resource_release},
    {SLOT(ID3D12Resource, WriteToSubresource), resource_write},
};

static Obj *add_resource(ID3D12Resource *r, const D3D12_RESOURCE_DESC *desc, const D3D12_HEAP_PROPERTIES *props,
                         u32 flags, D3D12_RESOURCE_STATES state, const D3D12_CLEAR_VALUE *clear, ID3D12Heap *memory,
                         u64 offset) {
    PATCH(r, real_resource, resource_hooks);
    Obj *old = find(r);
    if (old)
        drop_resource(old);
    Obj *o = add(r, K_RES);
    o->res.desc = *desc;
    if (props)
        o->res.props = *props;
    o->res.flags = flags;
    o->res.subs = subresources(desc);
    if (clear)
        o->res.has_clear = 1, o->res.clear = *clear;
    Obj *h = find(memory);
    if (h) {
        o->res.heap = h->id;
        o->res.offset = offset;
        o->res.props = ((D3D12_HEAP_DESC *)h->made.p)->Properties;
        o->res.flags = ((D3D12_HEAP_DESC *)h->made.p)->Flags;
    }
    o->states = take(o->res.subs * 4);
    o->start = take(o->res.subs * 4);
    for (u32 i = 0; i < o->res.subs; ++i)
        o->states[i] = o->start[i] = state;
    o->activated = ++clock_now;
    if (desc->Dimension == D3D12_RESOURCE_DIMENSION_BUFFER) {
        o->size = desc->Width;
        o->res.address = real_resource.GetGPUVirtualAddress(r);
        add_buffer(o);
        if (armed == 2)
            add_upload(o);
    }
    return o;
}

// Queues

static void apply_barriers(Obj *list) {
    const Barrier *b = (const Barrier *)list->barriers.p;
    for (size_t n = list->barriers.n / sizeof(*b); n--; ++b) {
        u32 kind = b->kind & 0xff;
        Obj *o = b->res && b->res <= object_count ? objects[b->res] : NULL;
        if (kind == D3D12_RESOURCE_BARRIER_TYPE_ALIASING) {
            o = b->second ? objects[b->second] : NULL;
            if (o)
                o->activated = ++clock_now;
        } else if (o && o->states && o->res.desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER) {
            for (u32 i = 0; i < o->res.subs; ++i)
                if (b->sub == ~0u || b->sub == i)
                    o->states[i] = b->after;
        }
    }
}

static void WINAPI queue_execute(ID3D12CommandQueue *q, UINT n, ID3D12CommandList *const *lists) {
    OPEN();
    if (armed) {
        if (armed == 2)
            scan_uploads();
        u32 *w = event(Q_EXECUTE, idof(q), 4 + n * 4);
        w[0] = n;
        for (u32 i = 0; i < n; ++i) {
            Obj *o = find(lists[i]);
            w[i + 1] = idof(lists[i]);
            if (armed == 2 && o && !o->reset)
                ++lost;
        }
    }
    real_queue.ExecuteCommandLists(q, n, lists);
    for (u32 i = 0; i < n; ++i) {
        Obj *o = find(lists[i]);
        if (o)
            apply_barriers(o);
    }
    SHUT();
}

static HRESULT WINAPI queue_signal(ID3D12CommandQueue *q, ID3D12Fence *f, UINT64 v) {
    OPEN();
    if (armed)
        *(Point *)event(Q_SIGNAL, idof(q), sizeof(Point)) = (Point){idof(f), 0, v};
    HRESULT hr = real_queue.Signal(q, f, v);
    SHUT();
    return hr;
}

static HRESULT WINAPI queue_wait(ID3D12CommandQueue *q, ID3D12Fence *f, UINT64 v) {
    OPEN();
    if (armed)
        *(Point *)event(Q_WAIT, idof(q), sizeof(Point)) = (Point){idof(f), 0, v};
    HRESULT hr = real_queue.Wait(q, f, v);
    SHUT();
    return hr;
}

static void WINAPI queue_update_tiles(ID3D12CommandQueue *q, ID3D12Resource *r, UINT n,
                                      const D3D12_TILED_RESOURCE_COORDINATE *at, const D3D12_TILE_REGION_SIZE *size,
                                      ID3D12Heap *h, UINT ranges, const D3D12_TILE_RANGE_FLAGS *f, const UINT *start,
                                      const UINT *count, D3D12_TILE_MAPPING_FLAGS flags) {
    refuse("UpdateTileMappings");
    real_queue.UpdateTileMappings(q, r, n, at, size, h, ranges, f, start, count, flags);
}

static const Hook queue_hooks[] = {
    {SLOT(ID3D12CommandQueue, ExecuteCommandLists), queue_execute},
    {SLOT(ID3D12CommandQueue, Signal), queue_signal},
    {SLOT(ID3D12CommandQueue, Wait), queue_wait},
    {SLOT(ID3D12CommandQueue, UpdateTileMappings), queue_update_tiles},
    {SLOT(ID3D12CommandQueue, Release), release_queue},
};

static HRESULT WINAPI allocator_reset(ID3D12CommandAllocator *a) {
    HRESULT hr = real_allocator.Reset(a);
    if (armed && SUCCEEDED(hr)) {
        OPEN();
        event(A_RESET, idof(a), 0);
        SHUT();
    }
    return hr;
}

static const Hook allocator_hooks[] = {
    {SLOT(ID3D12CommandAllocator, Reset), allocator_reset},
    {SLOT(ID3D12CommandAllocator, Release), release_allocator},
};

// Fences. What the program learned from a fence is what it waited for.

static void saw(ID3D12Fence *f, u64 v, int always) {
    if (!armed)
        return;
    OPEN();
    Obj *o = find(f);
    if (o && (always || o->seen != v)) {
        *(u64 *)event(F_SEEN, idof(f), 8) = v;
        if (!always)
            o->seen = v;
    }
    SHUT();
}

static UINT64 WINAPI fence_value(ID3D12Fence *f) {
    u64 v = real_fence.GetCompletedValue(f);
    saw(f, v, 0);
    return v;
}

static HRESULT WINAPI fence_event(ID3D12Fence *f, UINT64 v, HANDLE e) {
    saw(f, v, 1);
    return real_fence.SetEventOnCompletion(f, v, e);
}

static HRESULT WINAPI fence_signal(ID3D12Fence *f, UINT64 v) {
    OPEN();
    if (armed)
        *(u64 *)event(F_SIGNAL, idof(f), 8) = v;
    HRESULT hr = real_fence.Signal(f, v);
    SHUT();
    return hr;
}

static const Hook fence_hooks[] = {
    {SLOT(ID3D12Fence, GetCompletedValue), fence_value},
    {SLOT(ID3D12Fence, SetEventOnCompletion), fence_event},
    {SLOT(ID3D12Fence, Signal), fence_signal},
    {SLOT(ID3D12Fence, Release), release_fence},
};

#include "device.h"
#include "snapshot.h"
#include "swap.h"

// Exported as D3D12CreateDevice (record.def).
HRESULT WINAPI wrapped_create(IUnknown *adapter, D3D_FEATURE_LEVEL level, REFIID iid, void **out) {
    HRESULT hr = D3D12CreateDevice(adapter, level, iid, out);
    if (!MADE(out))
        return hr;
    OPEN();
    device = *out;
    PATCH(device, real_device, device_hooks);
    for (u32 i = 0; i < 4; ++i)
        steps[i] = real_device.GetDescriptorHandleIncrementSize(device, i);
    static int once;
    if (!once++) {
        IDXGIFactory2 *factory;
        if (SUCCEEDED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory))) {
            PATCH(factory, real_factory, factory_hooks);
            real_factory.Release(factory);
        }
        say("frame12: following the device\n");
        if (host(2, 0, NULL, 0) == ~0ull) {
            whole = 1;
            arm();
            boundary();
        }
    }
    SHUT();
    return hr;
}

BOOL WINAPI entry(HINSTANCE self, DWORD why, void *reserved) {
    (void)self, (void)reserved;
    if (why != DLL_PROCESS_ATTACH)
        return TRUE;
    InitializeCriticalSection(&lock);
    heap = GetProcessHeap();
    host = (Host)(void *)GetProcAddress(GetModuleHandleA("kernel32.dll"), "BlackFrame12");
    return host != NULL;
}
