// Command lists of calls in random order. Two threads record several at a time
// and exchange them half way, while objects come and go. What a call read may
// change at once, and what a list reads arrives only before it runs. Some lists
// run again as they are, others never. The digest of all outputs has to be the
// same whoever does the work, so it can be compared between builds and switches.
#include "pipeline12.h"
#include "cs_branch.h"
#include "cs_extent.h"
#include "cs_main.h"
#include "cs_sample.h"
#include "raw12.h"
#include "sample_ps.h"
#include "sample_vs.h"

#ifndef BLACK_FRAMES
#define BLACK_FRAMES 24
#endif
#ifndef BLACK_SEED
#define BLACK_SEED 1
#endif
#ifndef BLACK_THREADS
#define BLACK_THREADS 2
#endif
// 1: how many samples passed counts as well. BLACK_FEED12=0 has to be set for that.
#ifndef BLACK_COUNTS
#define BLACK_COUNTS 0
#endif
// 1: says the hash of each output, to find the list that differs. BLACK_GUEST_DEBUG=1 shows it.
#ifndef BLACK_TALK
#define BLACK_TALK 0
#endif
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define TARGET D3D12_RESOURCE_STATE_RENDER_TARGET
#define SHADER D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define SOURCE D3D12_RESOURCE_STATE_COPY_SOURCE
#define DEST D3D12_RESOURCE_STATE_COPY_DEST
#define READ (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)
#define WRITE D3D12_RESOURCE_STATE_DEPTH_WRITE
#define COUNT_OF(a) (sizeof(a) / sizeof(*(a)))
#define CHECK(call) if (FAILED(call)) return __LINE__

enum { THREADS = BLACK_THREADS, SLOTS = 2, FRESH = 8, KEPT = 2, LISTS = FRESH + KEPT, STEPS = 70, W = 64, H = 32, PITCH = 256,
       // What each list owns.
       COLOR, OTHER, STACK, MULTI, DEEP, SHELF, SOLID, WORDS, COUNTER, OWN = COUNTER + 1 - COLOR,
       SLICES = 3, LEVELS = 3, DEPTH = 8, BYTES = 4096,
       TARGETS = 3 + SLICES, SOURCES = 16, SAMPLERS = 8, QUERIES = 8, TEMPS = 48, COMMANDS = 48,
       // A slice of upload memory for each recording.
       RECORD = 64, SLICE = 256, RECORDS = 0, CONSTANTS = COMMANDS * RECORD,
       ARGUMENTS = CONSTANTS + COMMANDS * 3 * SLICE, LATE = ARGUMENTS + COMMANDS * 32, REGION = 65536,
       ITEM_BYTES = 4096, SHAPES = 32,
       // Views: those of all, then those of each recording.
       ITEMS = SOURCES, SHARED, LOOSE = 8, OWN_READ = LOOSE, OWN_WRITE = OWN_READ + 2, OWN_RECORDS = OWN_WRITE + 2,
       CLEARS, CLEAR_VIEWS = 32, VIEWS = CLEARS + CLEAR_VIEWS,
       IMAGE_BYTES = PITCH * H, STACK_AT = 2 * IMAGE_BYTES, SHELF_AT = STACK_AT + SLICES * IMAGE_BYTES,
       SOLID_AT = SHELF_AT + 2 * IMAGE_BYTES, SOLID_BYTES = 2 * PITCH * 16 * DEPTH,
       WORDS_AT = SOLID_AT + SOLID_BYTES, COUNTS_AT = WORDS_AT + BYTES, OUTPUT = COUNTS_AT + 512,
       KINDS = 5, FLAT = 4, PIPES = 32, BLOCK = 65536 };
enum { RECORD_TABLE, PARAMETERS, TRANSFORM, TINT, SOURCE_TABLE, SAMPLER_TABLE, PARAMS };

typedef struct { UINT kind, root, samples, depth, blend; ID3D12PipelineState *pso; } Pipe;
typedef struct {
    ID3D12GraphicsCommandList *list;
    ID3D12GraphicsCommandList1 *list1;
    UINT id, slot, seed, commands, clears, open, begun, temps, target, bound, heap, root, compute, fresh;
    int depth, gated;
    D3D12_RESOURCE_STATES state[OWN];
    IUnknown *temp[TEMPS];
} Recording;

static Recording recordings[SLOTS][LISTS];
static UINT bytes_late[SLOTS][LISTS][REGION / 4];
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence, *starter;
static ID3D12CommandAllocator *pools[SLOTS][LISTS], *bundle_pools[SLOTS][LISTS];
static ID3D12GraphicsCommandList *lists[SLOTS][LISTS], *bundles[SLOTS][LISTS];
static ID3D12Resource *own[LISTS][OWN], *source[SOURCES], *upload, *shared, *readback[SLOTS], *gate, *decoy;
static ID3D12DescriptorHeap *heaps[2], *samplers, *hidden, *rtvs, *dsvs;
static ID3D12RootSignature *roots[3];
static ID3D12PipelineState *kernels[2][4];
static ID3D12CommandSignature *signatures[2];
static ID3D12QueryHeap *queries;
static ID3D12Heap *block;
static Pipe pipes[PIPES];
static UINT pipe_count, view_size, rtv_size, dsv_size, sampler_size;
static BYTE *region;
static HANDLE go[THREADS], done[THREADS];
static volatile LONG failed;
// Nothing ends in half of the frames, so that the lists stay whole until they close.
static int quiet;

void *memset(void *to, int value, size_t size) {
    for (volatile BYTE *at = to; size--; ++at)
        *at = value;
    return to;
}

void *memcpy(void *to, const void *from, size_t size) {
    volatile BYTE *at = to;
    for (const BYTE *b = from; size--;)
        *at++ = *b++;
    return to;
}

static UINT roll(UINT *seed, UINT limit) {
    *seed = *seed * 1664525 + 1013904223;
    return (*seed >> 8) % limit;
}

static UINT pick(Recording *r, UINT limit) { return roll(&r->seed, limit); }

static D3D12_RECT part(Recording *r, UINT width, UINT height) {
    const LONG left = pick(r, width), top = pick(r, height);
    return (D3D12_RECT){left, top, left + 1 + pick(r, width - left), top + 1 + pick(r, height - top)};
}

static D3D12_CPU_DESCRIPTOR_HANDLE host(ID3D12DescriptorHeap *heap, UINT size, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += (SIZE_T)i * size;
    return at;
}

static D3D12_GPU_DESCRIPTOR_HANDLE device(ID3D12DescriptorHeap *heap, UINT size, UINT i) {
    D3D12_GPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    at.ptr += (UINT64)i * size;
    return at;
}

static UINT views_of(const Recording *r) { return SHARED + (r->slot * LISTS + r->id) * VIEWS; }

static UINT64 region_of(const Recording *r) { return (UINT64)(r->slot * LISTS + r->id) * REGION; }

// Memory that the program fills only before the list runs.
static void *later(const Recording *r, UINT offset) { return (BYTE *)bytes_late[r->slot][r->id] + offset; }

static HRESULT buffer(ID3D12Resource **out, D3D12_HEAP_TYPE type, UINT64 size, D3D12_RESOURCE_FLAGS flags,
                      D3D12_RESOURCE_STATES state) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT image(ID3D12Resource **out, DXGI_FORMAT format, UINT samples, UINT slices, UINT levels,
                     D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H,
        .DepthOrArraySize = slices, .MipLevels = levels, .Format = format, .SampleDesc = {samples, 0}, .Flags = flags};
    if (format == DXGI_FORMAT_R32_FLOAT)
        info.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D, info.Width = info.Height = 16;
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT descriptors(ID3D12DescriptorHeap **out, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, int visible) {
    const D3D12_DESCRIPTOR_HEAP_DESC info = {.Type = type, .NumDescriptors = count, .Flags = visible};
    return ID3D12Device_CreateDescriptorHeap(dev, &info, &IID_ID3D12DescriptorHeap, (void **)out);
}

static int fail(int line) {
    InterlockedCompareExchange(&failed, line, 0);
    return 0;
}

// What a recording made for itself ends when the device is done with it.
static void keep(Recording *r, void *object) {
    if (r->temps == TEMPS)
        fail(__LINE__);
    else
        r->temp[r->temps++] = object;
}

static void drop(Recording *r) {
    while (r->temps)
        IUnknown_Release(r->temp[--r->temps]);
}

static D3D12_RESOURCE_STATES idle_state(UINT what) { return what == DEEP ? WRITE : SOURCE; }

static ID3D12Resource *mine(const Recording *r, UINT what) { return own[r->id][what - COLOR]; }

static void need(Recording *r, UINT what, D3D12_RESOURCE_STATES state) {
    D3D12_RESOURCE_STATES *now = &r->state[what - COLOR];
    if (*now != state)
        transition(r->list, mine(r, what), *now, state);
    *now = state;
}

static void ordered(Recording *r, UINT what) {
    const D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV,
        .UAV = {pick(r, 3) ? mine(r, what) : NULL}};
    ID3D12GraphicsCommandList_ResourceBarrier(r->list, 1, &order);
}

// Targets: the two colors, the samples and the slices of the stack.
static UINT holder(UINT target) { return target < 2 ? COLOR + target : target == 2 ? MULTI : STACK; }

static D3D12_CPU_DESCRIPTOR_HANDLE rtv(const Recording *r, UINT target) {
    return host(rtvs, rtv_size, r->id * TARGETS + target);
}

static void aim(Recording *r) {
    r->target = pick(r, TARGETS);
    r->depth = r->target != 2 && pick(r, 2);
    const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(r, r->target), depth = host(dsvs, dsv_size, r->id);
    ID3D12GraphicsCommandList_OMSetRenderTargets(r->list, 1, &color, pick(r, 2), r->depth ? &depth : NULL);
}

static void colors(Recording *r, float *value) {
    for (UINT i = 0; i < 4; ++i)
        value[i] = pick(r, 5) * 0.25f;
}

static void clear_target(Recording *r, UINT target, UINT rects) {
    float value[4];
    D3D12_RECT rect[3];
    colors(r, value);
    for (UINT i = 0; i < rects; ++i)
        rect[i] = part(r, W, H);
    need(r, holder(target), TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(r->list, rtv(r, target), value, rects, rects ? rect : NULL);
    memset(value, 0xa5, sizeof(value));
    memset(rect, 0xa5, sizeof(rect));
}

static void clear_depth(Recording *r, UINT flags, UINT rects) {
    D3D12_RECT rect[2] = {part(r, W, H), part(r, W, H)};
    ID3D12GraphicsCommandList_ClearDepthStencilView(r->list, host(dsvs, dsv_size, r->id), flags, pick(r, 5) * 0.25f,
                                                    pick(r, 4), rects, rects ? rect : NULL);
    memset(rect, 0xa5, sizeof(rect));
}

static void frame_of(Recording *r) {
    static const float depths[3][2] = {{0, 1}, {0.25f, 0.75f}, {0.5f, 1}};
    const UINT d = pick(r, 3);
    const D3D12_VIEWPORT whole = {0, 0, W, H, depths[d][0], depths[d][1]}, some = {8, 4, 40, 20, depths[d][0], depths[d][1]};
    ID3D12GraphicsCommandList_RSSetViewports(r->list, 1, pick(r, 3) ? &whole : &some);
}

static void cut(Recording *r) {
    const D3D12_RECT whole = {0, 0, W, H}, some = part(r, W, H);
    ID3D12GraphicsCommandList_RSSetScissorRects(r->list, 1, pick(r, 3) ? &some : &whole);
}

static void use_heaps(Recording *r) {
    ID3D12DescriptorHeap *both[2] = {heaps[r->heap], samplers};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(r->list, 2, both);
    r->bound = 0;
}

// What the shaders of this command find in memory. Only the program knows it by now.
static void fill(Recording *r, UINT n, int kernel, UINT output) {
    UINT *record = later(r, RECORDS + n * RECORD), *words = later(r, CONSTANTS + n * 3 * SLICE);
    float *transform = (float *)(words + SLICE / 4), *tint = transform + SLICE / 4;
    const UINT seen = pick(r, 3) ? pick(r, SOURCES) : views_of(r) + pick(r, LOOSE);
    memset(record, 0, RECORD);
    if (kernel)
        record[1] = seen, record[5] = pick(r, SAMPLERS), record[9] = output;
    else
        record[0] = seen, record[4] = ITEMS, record[8] = pick(r, SAMPLERS), record[12] = pick(r, 64);
    words[0] = n * RECORD;
    words[1] = pick(r, 64);
    for (UINT i = 0; i < 32; ++i)
        transform[i] = 0.25f + pick(r, 13) * 0.0625f;
    for (UINT i = 0; i < 4; ++i)
        tint[i] = pick(r, 7) * 0.125f;
}

// Root signature 1 has its parameters the other way around, and one of them inline.
static UINT place(UINT root, UINT param) { return root ? PARAMS - 1 - param : param; }

static void arguments(Recording *r, UINT kind, UINT n) {
    ID3D12GraphicsCommandList *list = r->list;
    const UINT root = r->root;
    const UINT64 base = ID3D12Resource_GetGPUVirtualAddress(upload) + region_of(r) + CONSTANTS + n * 3 * SLICE;
    ID3D12DescriptorHeap *heap = heaps[r->heap];
    if (!r->bound || !pick(r, 4)) {
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, place(root, RECORD_TABLE),
            device(heap, view_size, views_of(r) + OWN_RECORDS));
        r->bound = 1;
    }
    if (root) {
        UINT words[4] = {n * RECORD, pick(r, 64), 0, 0};
        ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, place(root, PARAMETERS), 2, words, 0);
        memset(words, 0xa5, sizeof(words));
    } else {
        ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, place(root, PARAMETERS), base);
    }
    if (kind != 3)
        return;
    ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, place(root, TRANSFORM), base + SLICE);
    ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, place(root, TINT), base + 2 * SLICE);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, place(root, SOURCE_TABLE),
        device(heap, view_size, pick(r, 2) ? pick(r, SOURCES) : views_of(r) + pick(r, LOOSE)));
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, place(root, SAMPLER_TABLE),
        device(samplers, sampler_size, pick(r, SAMPLERS)));
}

// Vertices for this list alone, in a buffer that ends with it.
static UINT64 own_vertices(Recording *r) {
    ID3D12Resource *vertices;
    float *to;
    if (FAILED(buffer(&vertices, D3D12_HEAP_TYPE_UPLOAD, 96, 0, D3D12_RESOURCE_STATE_GENERIC_READ)))
        return fail(__LINE__);
    keep(r, vertices);
    if (FAILED(ID3D12Resource_Map(vertices, 0, NULL, (void **)&to)))
        return fail(__LINE__);
    const BYTE *from;
    if (FAILED(ID3D12Resource_Map(shared, 0, NULL, (void **)&from)))
        return fail(__LINE__);
    memcpy(to, from + ITEM_BYTES + 256 + pick(r, SHAPES) * 96, 96);
    return ID3D12Resource_GetGPUVirtualAddress(vertices);
}

static void geometry_of(Recording *r, UINT kind) {
    const UINT64 base = ID3D12Resource_GetGPUVirtualAddress(shared) + ITEM_BYTES;
    const D3D12_INDEX_BUFFER_VIEW indices = {base + 72, 6, DXGI_FORMAT_R16_UINT};
    D3D12_VERTEX_BUFFER_VIEW vertices = {base, 72, 24};
    if (kind == FLAT)
        vertices = (D3D12_VERTEX_BUFFER_VIEW){base + 256 + pick(r, SHAPES) * 96, 96, 32};
    if (kind == FLAT && !pick(r, 6) && r->temps < TEMPS / 2)
        vertices.BufferLocation = own_vertices(r);
    ID3D12GraphicsCommandList_IASetVertexBuffers(r->list, 0, 1, &vertices);
    ID3D12GraphicsCommandList_IASetIndexBuffer(r->list, &indices);
    memset(&vertices, 0xa5, sizeof(vertices));
}

static const Pipe *fitting(Recording *r) {
    const UINT samples = r->target == 2 ? 4 : 1;
    UINT i = pick(r, pipe_count);
    while (pipes[i].samples != samples || pipes[i].depth != (UINT)r->depth)
        i = (i + 1) % pipe_count;
    return &pipes[i];
}

static void draw(Recording *r, int indirect) {
    ID3D12GraphicsCommandList *list = r->list;
    if (r->commands == COMMANDS)
        return;
    const Pipe *pipe = fitting(r);
    const UINT n = r->commands++;
    need(r, holder(r->target), TARGET);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipe->pso);
    if (r->root != pipe->root || !pick(r, 8)) {
        r->root = pipe->root;
        r->bound = 0;
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, roots[r->root]);
    }
    geometry_of(r, pipe->kind);
    fill(r, n, 0, 0);
    if (pipe->kind != FLAT)
        arguments(r, pipe->kind, n);
    const int indexed = pipe->kind == 3 || pick(r, 2);
    if (!indirect) {
        if (indexed)
            ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 3, 1, 0, 0, 0);
        else
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
        return;
    }
    UINT *command = later(r, ARGUMENTS + n * 32);
    memset(command, 0, 32);
    command[0] = 3;
    command[1] = pick(r, 4) != 0;
    command[7] = pick(r, 4) != 0;
    const UINT64 at = region_of(r) + ARGUMENTS + n * 32;
    ID3D12GraphicsCommandList_ExecuteIndirect(list, signatures[indexed], 1, upload, at,
                                              pick(r, 2) ? upload : NULL, at + 28);
}

static void dispatch(Recording *r) {
    ID3D12GraphicsCommandList *list = r->list;
    if (r->commands == COMMANDS)
        return;
    const UINT n = r->commands++, to = pick(r, 2), root = pick(r, 2);
    need(r, COLOR + to, SHADER);
    fill(r, n, 1, views_of(r) + OWN_WRITE + to);
    ID3D12GraphicsCommandList_SetPipelineState(list, kernels[root][pick(r, 4)]);
    if (r->compute != root + 1) {
        ID3D12GraphicsCommandList_SetComputeRootSignature(list, roots[root]);
        r->compute = root + 1;
    }
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, place(root, RECORD_TABLE),
        device(heaps[r->heap], view_size, views_of(r) + OWN_RECORDS));
    if (root) {
        for (UINT i = 0; i < 2; ++i)
            ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, place(root, PARAMETERS), i ? pick(r, 64) : n * RECORD, i);
    } else {
        ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, place(root, PARAMETERS),
            ID3D12Resource_GetGPUVirtualAddress(upload) + region_of(r) + CONSTANTS + n * 3 * SLICE);
    }
    ID3D12GraphicsCommandList_Dispatch(list, 1 + pick(r, 4), 1 + pick(r, 4), 1);
    ordered(r, COLOR + to);
}

static void resolve(Recording *r) {
    const UINT to = pick(r, 2 + SLICES), what = to < 2 ? COLOR + to : STACK, slice = to < 2 ? 0 : to - 2;
    need(r, MULTI, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    need(r, what, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    if (!pick(r, 3)) {
        ID3D12GraphicsCommandList_ResolveSubresource(r->list, mine(r, what), slice, mine(r, MULTI), 0, RGBA);
        return;
    }
    D3D12_RECT from = part(r, W, H);
    const int whole = !pick(r, 4);
    if (whole)
        from = (D3D12_RECT){0, 0, W, H};
    const UINT x = pick(r, W + 1 - (from.right - from.left)), y = pick(r, H + 1 - (from.bottom - from.top));
    ID3D12GraphicsCommandList1_ResolveSubresourceRegion(r->list1, mine(r, what), slice, x, y, mine(r, MULTI), 0,
                                                        whole ? NULL : &from, RGBA, D3D12_RESOLVE_MODE_AVERAGE);
    memset(&from, 0xa5, sizeof(from));
}

static void clear_unordered(Recording *r) {
    static const BYTE things[] = {COLOR - COLOR, OTHER - COLOR, STACK - COLOR, SHELF - COLOR, SOLID - COLOR, WORDS - COLOR};
    if (r->clears == CLEAR_VIEWS)
        return;
    const UINT what = COLOR + things[pick(r, COUNT_OF(things))], n = views_of(r) + CLEARS + r->clears++;
    D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = RGBA, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
    ID3D12Resource *counter = NULL;
    UINT width = W, height = H, rects = pick(r, 2) ? pick(r, 4) : 0, value[4];
    int integer = pick(r, 2);
    if (what == STACK) {
        const UINT first = pick(r, SLICES);
        view.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
        view.Texture2DArray = (D3D12_TEX2D_ARRAY_UAV){0, first, pick(r, 4) ? 1 + pick(r, SLICES - first) : ~0u, 0};
    }
    if (what == SHELF) {
        view.Texture2D.MipSlice = pick(r, LEVELS);
        // Black takes rectangles of images that can be targets.
        rects = 0;
    }
    if (what == SOLID) {
        const UINT mip = pick(r, 2), first = pick(r, DEPTH >> mip);
        view.Format = DXGI_FORMAT_R32_FLOAT;
        view.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D;
        view.Texture3D = (D3D12_TEX3D_UAV){mip, first, 1 + pick(r, (DEPTH >> mip) - first)};
        width = height = 16 >> mip;
        integer = 0;
    }
    for (UINT i = 0; i < 4; ++i)
        value[i] = integer ? pick(r, 256) : 0;
    if (!integer)
        colors(r, (float *)value);
    if (what == WORDS) {
        const UINT form = pick(r, 5), first = pick(r, 100) * 4, count = 2 + pick(r, 200) * 2;
        view.ViewDimension = D3D12_UAV_DIMENSION_BUFFER;
        view.Buffer = (D3D12_BUFFER_UAV){.FirstElement = first, .NumElements = count};
        view.Format = form == 0 ? DXGI_FORMAT_R32_UINT : form == 1 ? DXGI_FORMAT_R16_UINT : form == 2 ? RGBA : 0;
        if (form == 3)
            view.Format = DXGI_FORMAT_R32_TYPELESS, view.Buffer.Flags = D3D12_BUFFER_UAV_FLAG_RAW;
        if (form == 4)
            view.Buffer.StructureByteStride = 4, counter = pick(r, 2) ? mine(r, COUNTER) : NULL;
        width = count, height = 1;
        integer = 1;
    }
    // Rows of a buffer begin and end at whole words.
    D3D12_RECT rect[3];
    for (UINT i = 0; i < 3; ++i) {
        rect[i] = part(r, width, height);
        if (what == WORDS)
            rect[i].left &= ~1, rect[i].right = (rect[i].right + 1) & ~1, rect[i].top = 0, rect[i].bottom = 1;
    }
    const D3D12_CPU_DESCRIPTOR_HANDLE at = host(hidden, view_size, r->slot * LISTS + r->id);
    ID3D12Device_CreateUnorderedAccessView(dev, mine(r, what), counter, &view, at);
    ID3D12Device_CreateUnorderedAccessView(dev, mine(r, what), counter, &view, host(heaps[r->heap], view_size, n));
    need(r, what, SHADER);
    const D3D12_GPU_DESCRIPTOR_HANDLE shown = device(heaps[r->heap], view_size, n);
    if (integer)
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(r->list, shown, at, mine(r, what), value, rects, rect);
    else
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(r->list, shown, at, mine(r, what), (float *)value, rects, rect);
    ID3D12Device_CreateUnorderedAccessView(dev, decoy, NULL, NULL, at);
    memset(value, 0xa5, sizeof(value));
    memset(rect, 0xa5, sizeof(rect));
    ordered(r, what);
}

static D3D12_QUERY_TYPE type_of(UINT q) { return q & 1 ? D3D12_QUERY_TYPE_BINARY_OCCLUSION : D3D12_QUERY_TYPE_OCCLUSION; }

static void end_queries(Recording *r, int all) {
    while (r->open) {
        UINT q = pick(r, QUERIES);
        while (!(r->open >> q & 1))
            q = (q + 1) % QUERIES;
        ID3D12GraphicsCommandList_EndQuery(r->list, queries, type_of(q), r->id * QUERIES + q);
        r->open &= ~(1u << q);
        if (!all)
            return;
    }
}

static void begin_query(Recording *r) {
    const UINT q = pick(r, QUERIES);
    if (r->open >> q & 1)
        return;
    ID3D12GraphicsCommandList_BeginQuery(r->list, queries, type_of(q), r->id * QUERIES + q);
    r->open |= 1u << q;
    r->begun |= 1u << q;
}

// What a discard leaves is undefined, so a clear follows. No gate may skip that.
static void discard(Recording *r) {
    if (r->gated)
        return;
    const UINT target = pick(r, TARGETS + 1);
    const D3D12_RECT some = part(r, W, H);
    const D3D12_DISCARD_REGION area = {1, &some, 0, 1};
    if (target == TARGETS) {
        ID3D12GraphicsCommandList_DiscardResource(r->list, mine(r, DEEP), NULL);
        clear_depth(r, D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, 0);
        return;
    }
    const UINT what = holder(target);
    need(r, what, TARGET);
    ID3D12GraphicsCommandList_DiscardResource(r->list, mine(r, what), pick(r, 3) ? NULL : &area);
    for (UINT i = what == STACK ? 3 : target; i < TARGETS && holder(i) == what; ++i)
        clear_target(r, i, 0);
}

static void copies(Recording *r) {
    const UINT way = pick(r, 4);
    const D3D12_RECT from = part(r, W >> (way == 2), H >> (way == 2));
    const UINT x = pick(r, W + 1 - (from.right - from.left)), y = pick(r, H + 1 - (from.bottom - from.top));
    const D3D12_BOX box = {from.left, from.top, 0, from.right, from.bottom, 1};
    const UINT a = way == 0 ? COLOR : way == 1 ? STACK : way == 2 ? SHELF : WORDS, b = way == 3 ? COUNTER : OTHER;
    need(r, a, SOURCE);
    need(r, b, DEST);
    if (way == 3) {
        ID3D12GraphicsCommandList_CopyBufferRegion(r->list, mine(r, b), 64 * pick(r, 32), mine(r, a), 4 * pick(r, 256), 4 + 4 * pick(r, 256));
        return;
    }
    const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = mine(r, b)},
        source_of = {.pResource = mine(r, a), .SubresourceIndex = way == 1 ? pick(r, SLICES) : way == 2 ? 1 : 0};
    ID3D12GraphicsCommandList_CopyTextureRegion(r->list, &to, x, y, 0, &source_of, &box);
}

// A bundle takes over the state of its caller, and leaves its own.
static void bundle(Recording *r) {
    ID3D12GraphicsCommandList *list = bundles[r->slot][r->id];
    const UINT samples = r->target == 2 ? 4 : 1;
    const Pipe *pipe = fitting(r);
    if (r->fresh || pipe->kind != FLAT || pipe->samples != samples)
        return;
    r->fresh = 1;
    if (FAILED(ID3D12CommandAllocator_Reset(bundle_pools[r->slot][r->id])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, bundle_pools[r->slot][r->id], pipe->pso))) {
        fail(__LINE__);
        return;
    }
    const UINT64 base = ID3D12Resource_GetGPUVirtualAddress(shared) + ITEM_BYTES;
    const D3D12_VERTEX_BUFFER_VIEW vertices = {base + 256, SHAPES * 96, 32};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, roots[2]);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices);
    for (UINT i = 0; i < 3; ++i)
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 3 * pick(r, SHAPES), 0);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        fail(__LINE__);
    need(r, holder(r->target), TARGET);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(r->list, roots[2]);
    ID3D12GraphicsCommandList_ExecuteBundle(r->list, list);
    r->root = 2;
    r->bound = 0;
}

static void gated(Recording *r) {
    r->gated = !r->gated;
    ID3D12GraphicsCommandList_SetPredication(r->list, r->gated ? gate : NULL, r->gated ? 8 * pick(r, 2) : 0,
                                             D3D12_PREDICATION_OP_EQUAL_ZERO);
}

// An image or a heap of descriptors that only a few calls of this list know.
static void passing(Recording *r) {
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *it;
    float value[4];
    colors(r, value);
    if (r->temps >= TEMPS / 2)
        return;
    if (FAILED(descriptors(&heap, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, 0))) {
        fail(__LINE__);
        return;
    }
    const D3D12_CPU_DESCRIPTOR_HANDLE at = host(heap, rtv_size, 0);
    if (pick(r, 2)) {
        need(r, OTHER, TARGET);
        ID3D12Device_CreateRenderTargetView(dev, mine(r, OTHER), NULL, at);
        ID3D12GraphicsCommandList_ClearRenderTargetView(r->list, at, value, 0, NULL);
    } else if (FAILED(image(&it, RGBA, 1, 2, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, TARGET))) {
        fail(__LINE__);
    } else {
        const D3D12_RENDER_TARGET_VIEW_DESC slice = {.Format = RGBA, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = 1, .ArraySize = 1}};
        const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = mine(r, OTHER)}, from = {.pResource = it, .SubresourceIndex = 1};
        const D3D12_RECT rect = part(r, W, H);
        const D3D12_BOX box = {rect.left, rect.top, 0, rect.right, rect.bottom, 1};
        keep(r, it);
        ID3D12Device_CreateRenderTargetView(dev, it, &slice, at);
        ID3D12GraphicsCommandList_ClearRenderTargetView(r->list, at, value, 0, NULL);
        need(r, OTHER, DEST);
        transition(r->list, it, TARGET, SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(r->list, &to, rect.left, rect.top, 0, &from, &box);
        transition(r->list, it, SOURCE, TARGET);
    }
    // The list has what the view said.
    ID3D12DescriptorHeap_Release(heap);
}

// Objects that no list knows, of every kind. Some of them take the place of others.
static void churn(UINT *seed) {
    IUnknown *it = NULL;
    ID3D12Resource *two[2] = {0};
    const D3D12_QUERY_HEAP_DESC counts = {D3D12_QUERY_HEAP_TYPE_OCCLUSION, 4, 0};
    const D3D12_RESOURCE_DESC bytes = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BLOCK, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    HRESULT hr = S_OK;
    switch (roll(seed, 8)) {
    case 0: hr = descriptors((ID3D12DescriptorHeap **)&it, roll(seed, 4), 4, 0); break;
    case 1: hr = buffer((ID3D12Resource **)&it, D3D12_HEAP_TYPE_UPLOAD, 96, 0, D3D12_RESOURCE_STATE_GENERIC_READ); break;
    case 2: hr = buffer((ID3D12Resource **)&it, D3D12_HEAP_TYPE_DEFAULT, BLOCK, 0, D3D12_RESOURCE_STATE_COMMON); break;
    case 3: hr = image((ID3D12Resource **)&it, RGBA, 1, 1 + roll(seed, 3), 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, TARGET); break;
    case 4: hr = ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&it); break;
    case 5: hr = ID3D12Device_CreateQueryHeap(dev, &counts, &IID_ID3D12QueryHeap, (void **)&it); break;
    case 6:
        // Two buffers in one place.
        for (UINT i = 0; i < 2 && SUCCEEDED(hr); ++i)
            hr = ID3D12Device_CreatePlacedResource(dev, block, 0, &bytes, D3D12_RESOURCE_STATE_COMMON, NULL,
                                                   &IID_ID3D12Resource, (void **)&two[i]);
        for (UINT i = 0; i < 2 && two[i]; ++i)
            ID3D12Resource_Release(two[i]);
        break;
    default:
        hr = ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&it);
        ID3D12GraphicsCommandList *list;
        if (FAILED(hr) || FAILED(hr = ID3D12Device_CreateCommandList(dev, 0, 0, (ID3D12CommandAllocator *)it, NULL,
                                                                    &IID_ID3D12GraphicsCommandList, (void **)&list)))
            break;
        const D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
        for (UINT i = roll(seed, 40); i; --i)
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &order);
        if (roll(seed, 2))
            hr = ID3D12GraphicsCommandList_Close(list);
        ID3D12GraphicsCommandList_Release(list);
    }
    if (it)
        IUnknown_Release(it);
    if (FAILED(hr))
        fail(__LINE__);
}

static void step(Recording *r) {
    float factor[4];
    switch (pick(r, 26)) {
    case 0: case 1: case 2: case 3: case 4: case 5: draw(r, 0); break;
    case 6: draw(r, 1); break;
    case 7: aim(r); break;
    case 8: clear_target(r, pick(r, TARGETS), pick(r, 2) ? 1 + pick(r, 3) : 0); break;
    case 9: clear_depth(r, 1 + pick(r, 3), pick(r, 3)); break;
    case 10: case 11: resolve(r); break;
    case 12: case 13: clear_unordered(r); break;
    case 14: case 15: begin_query(r); break;
    case 16: end_queries(r, 0); break;
    case 17: discard(r); break;
    case 18:
        colors(r, factor);
        ID3D12GraphicsCommandList_OMSetBlendFactor(r->list, pick(r, 4) ? factor : NULL);
        memset(factor, 0xa5, sizeof(factor));
        break;
    case 19: ID3D12GraphicsCommandList_OMSetStencilRef(r->list, pick(r, 4)); break;
    case 20: copies(r); break;
    case 21: frame_of(r); cut(r); break;
    case 22: dispatch(r); break;
    case 23:
        if (pick(r, 2))
            bundle(r);
        else if (pick(r, 2))
            gated(r);
        else
            ID3D12GraphicsCommandList1_SetViewInstanceMask(r->list1, 1);
        break;
    case 24:
        if (pick(r, 2)) {
            r->heap = !r->heap;
            use_heaps(r);
        } else if (!quiet) {
            passing(r);
        }
        break;
    default:
        if (!quiet)
            churn(&r->seed);
    }
}

static int begin(Recording *r) {
    ID3D12CommandAllocator *pool = pools[r->slot][r->id];
    static const BYTE garbage = 0xa5;
    for (UINT i = 0; i < OWN; ++i)
        r->state[i] = idle_state(COLOR + i);
    r->commands = r->clears = r->open = r->begun = r->bound = r->compute = r->fresh = 0;
    r->gated = 0;
    r->root = 2;
    r->heap = pick(r, 2);
    memset(region + region_of(r), garbage, LATE);
    // Until the list runs, these say something else.
    for (UINT i = 0; i < 2 * LOOSE; ++i)
        ID3D12Device_CreateShaderResourceView(dev, decoy, NULL, host(heaps[i & 1], view_size, views_of(r) + i / 2));
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(r->list, pool, pipes[0].pso)))
        return fail(__LINE__);
    use_heaps(r);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(r->list, roots[2]);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(r->list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    frame_of(r);
    cut(r);
    aim(r);
    return 1;
}

static void copy_out(Recording *r, UINT what, UINT index, UINT64 at, DXGI_FORMAT format, UINT width, UINT height, UINT depth) {
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = mine(r, what), .SubresourceIndex = index},
        to = {.pResource = readback[r->slot], .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
              .PlacedFootprint = {(UINT64)r->id * OUTPUT + at, {format, width, height, depth, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(r->list, &to, 0, 0, 0, &from, NULL);
}

static int finish(Recording *r) {
    end_queries(r, 1);
    if (r->gated)
        gated(r);
    // The samples only show once they are resolved.
    need(r, MULTI, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    need(r, STACK, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(r->list, mine(r, STACK), 0, mine(r, MULTI), 0, RGBA);
    for (UINT i = 0; i < OWN; ++i)
        need(r, COLOR + i, idle_state(COLOR + i));
    for (UINT i = 0; i < 2; ++i)
        copy_out(r, COLOR + i, 0, i * IMAGE_BYTES, RGBA, W, H, 1);
    for (UINT i = 0; i < SLICES; ++i)
        copy_out(r, STACK, i, STACK_AT + i * IMAGE_BYTES, RGBA, W, H, 1);
    for (UINT mip = 0; mip < LEVELS; ++mip)
        copy_out(r, SHELF, mip, SHELF_AT + (mip ? (mip + 1) * IMAGE_BYTES / 2 : 0), RGBA, W >> mip, H >> mip, 1);
    for (UINT i = 0; i < 2; ++i)
        copy_out(r, SOLID, i, SOLID_AT + i * PITCH * 16 * DEPTH, DXGI_FORMAT_R32_FLOAT, 16 >> i, 16 >> i, DEPTH >> i);
    const UINT64 at = (UINT64)r->id * OUTPUT;
    ID3D12GraphicsCommandList_CopyBufferRegion(r->list, readback[r->slot], at + WORDS_AT, mine(r, WORDS), 0, BYTES);
    ID3D12GraphicsCommandList_CopyBufferRegion(r->list, readback[r->slot], at + COUNTS_AT + 256, mine(r, COUNTER), 0, 256);
    for (UINT q = 0; q < QUERIES; ++q)
        if (r->begun >> q & 1)
            ID3D12GraphicsCommandList_ResolveQueryData(r->list, queries, type_of(q), r->id * QUERIES + q, 1,
                                                       readback[r->slot], at + COUNTS_AT + q * 8);
    return SUCCEEDED(ID3D12GraphicsCommandList_Close(r->list)) || fail(__LINE__);
}

// Whether the list of this frame is one that already ran and only runs again.
static BYTE again[LISTS];

// A thread goes on with one list or another. At half time the other one takes them.
static void record(UINT thread, UINT frame, UINT half) {
    UINT left[LISTS] = {0}, busy = 0, seed = BLACK_SEED * 7919 + (frame * 2 + half) * THREADS + thread;
    for (UINT l = (thread + half) % THREADS; l < LISTS; l += THREADS) {
        Recording *r = &recordings[frame % SLOTS][l];
        if (again[l])
            continue;
        if (!half && !begin(r))
            return;
        left[l] = STEPS / 2;
        ++busy;
    }
    while (busy && !failed) {
        UINT l = roll(&seed, LISTS);
        while (!left[l])
            l = (l + 1) % LISTS;
        Recording *r = &recordings[frame % SLOTS][l];
        step(r);
        if (--left[l])
            continue;
        --busy;
        if (half) {
            finish(r);
        } else if (!quiet && !pick(r, 6)) {
            // Nobody wants this one. All that it knows can end, and it begins anew.
            end_queries(r, 1);
            if (FAILED(ID3D12GraphicsCommandList_Close(r->list)))
                fail(__LINE__);
            drop(r);
            if (pick(r, 2))
                churn(&r->seed);
            begin(r);
        }
    }
}

static DWORD WINAPI helper(void *which) {
    const UINT thread = (UINT)(size_t)which;
    for (UINT i = 0; i < 2 * BLACK_FRAMES; ++i) {
        WaitForSingleObject(go[thread], INFINITE);
        record(thread, i / 2, i & 1);
        SetEvent(done[thread]);
    }
    return 0;
}

static int signature(UINT root) {
    static const D3D12_DESCRIPTOR_RANGE records = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
    static const D3D12_DESCRIPTOR_RANGE view = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 1, 0};
    static const D3D12_DESCRIPTOR_RANGE state = {D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, 1, 0, 1, 0};
    const D3D12_ROOT_PARAMETER all[PARAMS] = {
        [RECORD_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &records}},
        [PARAMETERS] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {14, 0}},
        [TRANSFORM] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 1}},
        [TINT] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 0}},
        [SOURCE_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &view}},
        [SAMPLER_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &state}}};
    D3D12_ROOT_PARAMETER params[PARAMS];
    for (UINT i = 0; i < PARAMS; ++i)
        params[place(root, i)] = all[i];
    if (root)
        params[place(root, PARAMETERS)] = (D3D12_ROOT_PARAMETER){
            .ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 4}};
    const D3D12_ROOT_SIGNATURE_DESC info = {.NumParameters = PARAMS, .pParameters = params,
        .Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT |
                 D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
                 D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED};
    ID3DBlob *blob;
    return SUCCEEDED(D3D12SerializeRootSignature(root == 2 ? &root_desc : &info, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) &&
           SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                      &IID_ID3D12RootSignature, (void **)&roots[root]));
}

static int pipeline(UINT kind, UINT root, UINT samples, UINT depth, UINT blend) {
    static const D3D12_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
    const D3D12_SHADER_BYTECODE shaders[KINDS][2] = {
        {{raw_vertex, sizeof(raw_vertex)}, {raw_varying, sizeof(raw_varying)}},
        {{raw_vs, sizeof(raw_vs)}, {raw_heap, sizeof(raw_heap)}},
        {{raw_vs, sizeof(raw_vs)}, {raw_fold, sizeof(raw_fold)}},
        {{sample_vs66, sizeof(sample_vs66)}, {sample_ps66, sizeof(sample_ps66)}},
        {{vs12, sizeof(vs12)}, {ps12, sizeof(ps12)}}};
    static const D3D12_DEPTH_STENCILOP_DESC count = {D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_INCR, D3D12_STENCIL_OP_REPLACE,
                                                     D3D12_COMPARISON_FUNC_LESS_EQUAL};
    D3D12_GRAPHICS_PIPELINE_STATE_DESC it = desc;
    D3D12_RENDER_TARGET_BLEND_DESC *mix = &it.BlendState.RenderTarget[0];
    it.pRootSignature = roots[root];
    it.VS = shaders[kind][0];
    it.PS = shaders[kind][1];
    it.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    it.SampleDesc.Count = samples;
    if (kind != FLAT)
        it.InputLayout = (D3D12_INPUT_LAYOUT_DESC){kind == 3 ? elements : NULL, kind == 3 ? 2 : 0};
    mix->BlendEnable = blend != 0;
    if (blend == 1) {
        mix->SrcBlend = mix->SrcBlendAlpha = D3D12_BLEND_BLEND_FACTOR;
        mix->DestBlend = mix->DestBlendAlpha = D3D12_BLEND_INV_BLEND_FACTOR;
    } else if (blend == 2) {
        mix->DestBlend = mix->DestBlendAlpha = D3D12_BLEND_ONE;
    }
    if (depth) {
        it.DSVFormat = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
        it.DepthStencilState = (D3D12_DEPTH_STENCIL_DESC){TRUE, D3D12_DEPTH_WRITE_MASK_ALL,
            blend ? D3D12_COMPARISON_FUNC_LESS_EQUAL : D3D12_COMPARISON_FUNC_GREATER_EQUAL, blend != 2, 0xff, 0xff, count, count};
    }
    Pipe *pipe = &pipes[pipe_count++];
    *pipe = (Pipe){.kind = kind, .root = root, .samples = samples, .depth = depth, .blend = blend};
    return SUCCEEDED(ID3D12Device_CreateGraphicsPipelineState(dev, &it, &IID_ID3D12PipelineState, (void **)&pipe->pso));
}

static int pipelines(void) {
    const D3D12_SHADER_BYTECODE code[4] = {{cs_main66, sizeof(cs_main66)}, {cs_sample66, sizeof(cs_sample66)},
        {cs_branch66, sizeof(cs_branch66)}, {cs_extent66, sizeof(cs_extent66)}};
    for (UINT i = 0; i < 8; ++i) {
        const D3D12_COMPUTE_PIPELINE_STATE_DESC kernel = {.pRootSignature = roots[i / 4], .CS = code[i % 4]};
        CHECK(ID3D12Device_CreateComputePipelineState(dev, &kernel, &IID_ID3D12PipelineState, (void **)&kernels[i / 4][i % 4]));
    }
    for (UINT i = 0; i < 9; ++i)
        if (!pipeline(FLAT, 2, i / 3 == 2 ? 4 : 1, i / 3 == 1, i % 3))
            return __LINE__;
    for (UINT i = 0; i < 16; ++i)
        if (!pipeline(i % 4, i / 4 % 2, 1, i / 8, i % 3))
            return __LINE__;
    for (UINT i = 0; i < 4; ++i)
        if (!pipeline(i, i % 2, 4, 0, i % 3))
            return __LINE__;
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_INDIRECT_ARGUMENT_DESC draws = {.Type = i ? D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED : D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
        const D3D12_COMMAND_SIGNATURE_DESC info = {32, 1, &draws, 0};
        CHECK(ID3D12Device_CreateCommandSignature(dev, &info, NULL, &IID_ID3D12CommandSignature, (void **)&signatures[i]));
    }
    return 0;
}

static int own_things(UINT l) {
    const D3D12_RESOURCE_FLAGS target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, both = target | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    ID3D12Resource **it = own[l] - COLOR;
    CHECK(image(&it[COLOR], RGBA, 1, 1, 1, both, SOURCE));
    CHECK(image(&it[OTHER], RGBA, 1, 1, 1, both, SOURCE));
    CHECK(image(&it[STACK], RGBA, 1, SLICES, 1, both, SOURCE));
    CHECK(image(&it[MULTI], DXGI_FORMAT_R8G8B8A8_TYPELESS, 4, 1, 1, target, D3D12_RESOURCE_STATE_RESOLVE_SOURCE));
    CHECK(image(&it[DEEP], DXGI_FORMAT_D32_FLOAT_S8X24_UINT, 1, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, WRITE));
    CHECK(image(&it[SHELF], DXGI_FORMAT_R8G8B8A8_TYPELESS, 1, 1, LEVELS, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SOURCE));
    CHECK(image(&it[SOLID], DXGI_FORMAT_R32_FLOAT, 1, DEPTH, 2, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SOURCE));
    CHECK(buffer(&it[WORDS], D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SOURCE));
    CHECK(buffer(&it[COUNTER], D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SOURCE));
    for (UINT i = 0; i < TARGETS; ++i) {
        const D3D12_RENDER_TARGET_VIEW_DESC slice = {.Format = RGBA, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = i - 3, .ArraySize = 1}};
        const D3D12_RENDER_TARGET_VIEW_DESC samples = {.Format = RGBA, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DMS};
        ID3D12Device_CreateRenderTargetView(dev, it[holder(i)], i > 2 ? &slice : i == 2 ? &samples : NULL, host(rtvs, rtv_size, l * TARGETS + i));
    }
    ID3D12Device_CreateDepthStencilView(dev, it[DEEP], NULL, host(dsvs, dsv_size, l));
    for (UINT slot = 0; slot < SLOTS; ++slot) {
        Recording *r = &recordings[slot][l];
        r->id = l;
        r->slot = slot;
        // The first ones begin anew while the device still runs them.
        r->list = lists[l < FRESH ? 0 : slot][l];
        CHECK(ID3D12GraphicsCommandList_QueryInterface(r->list, &IID_ID3D12GraphicsCommandList1, (void **)&r->list1));
        const D3D12_SHADER_RESOURCE_VIEW_DESC records = {.Format = DXGI_FORMAT_R32_TYPELESS, .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {.FirstElement = region_of(r) / 4, .NumElements = COMMANDS * RECORD / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
        for (UINT h = 0; h < 2; ++h) {
            const UINT at = views_of(r);
            for (UINT i = 0; i < 2; ++i) {
                ID3D12Device_CreateShaderResourceView(dev, it[COLOR + i], NULL, host(heaps[h], view_size, at + OWN_READ + i));
                ID3D12Device_CreateUnorderedAccessView(dev, it[COLOR + i], NULL, NULL, host(heaps[h], view_size, at + OWN_WRITE + i));
            }
            ID3D12Device_CreateShaderResourceView(dev, upload, &records, host(heaps[h], view_size, at + OWN_RECORDS));
        }
    }
    return 0;
}

static int resources(void) {
    const UINT bytes = SOURCES * IMAGE_BYTES;
    ID3D12Resource *input;
    CHECK(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, SLOTS * LISTS * REGION, 0, D3D12_RESOURCE_STATE_GENERIC_READ));
    CHECK(buffer(&shared, D3D12_HEAP_TYPE_UPLOAD, ITEM_BYTES + 256 + SHAPES * 96, 0, D3D12_RESOURCE_STATE_GENERIC_READ));
    CHECK(buffer(&input, D3D12_HEAP_TYPE_UPLOAD, bytes, 0, D3D12_RESOURCE_STATE_GENERIC_READ));
    CHECK(buffer(&gate, D3D12_HEAP_TYPE_DEFAULT, 256, 0, DEST));
    CHECK(image(&decoy, RGBA, 1, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SHADER));
    CHECK(descriptors(&heaps[0], D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, SHARED + SLOTS * LISTS * VIEWS, 1));
    CHECK(descriptors(&heaps[1], D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, SHARED + SLOTS * LISTS * VIEWS, 1));
    CHECK(descriptors(&samplers, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLERS, 1));
    CHECK(descriptors(&hidden, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, SLOTS * LISTS, 0));
    CHECK(descriptors(&rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, LISTS * TARGETS, 0));
    CHECK(descriptors(&dsvs, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, LISTS, 0));
    for (UINT i = 0; i < SLOTS; ++i)
        CHECK(buffer(&readback[i], D3D12_HEAP_TYPE_READBACK, LISTS * OUTPUT, 0, DEST));
    const D3D12_RANGE nothing = {0, 0};
    UINT *words;
    BYTE *all;
    CHECK(ID3D12Resource_Map(upload, 0, &nothing, (void **)&region));
    CHECK(ID3D12Resource_Map(input, 0, &nothing, (void **)&words));
    CHECK(ID3D12Resource_Map(shared, 0, &nothing, (void **)&all));
    for (UINT i = 0; i < bytes / 4; ++i)
        words[i] = 0xff000000u | (i * 2654435761u >> 8);
    float *item = (float *)all;
    for (UINT i = 0; i < ITEM_BYTES / 4; ++i)
        item[i] = i % 4 == 3 ? 0.0f : (i % 97) / 97.0f;
    static const float corners[3][6] = {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}};
    for (UINT i = 0; i < 18; ++i)
        item[ITEM_BYTES / 4 + i] = corners[i / 6][i % 6];
    USHORT *index = (USHORT *)(all + ITEM_BYTES + 72);
    for (UINT i = 0; i < 3; ++i)
        index[i] = i;
    UINT seed = BLACK_SEED;
    float *shape = (float *)(all + ITEM_BYTES + 256);
    for (UINT i = 0; i < SHAPES * 3; ++i, shape += 8) {
        shape[0] = corners[i % 3][0], shape[1] = corners[i % 3][1], shape[2] = (i / 3 % 5) * 0.25f, shape[3] = 1;
        for (UINT j = 4; j < 8; ++j)
            shape[j] = roll(&seed, 5) * 0.25f;
    }

    view_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    rtv_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    dsv_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_DSV);
    sampler_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    ID3D12GraphicsCommandList *list = lists[0][0];
    CHECK(ID3D12GraphicsCommandList_Reset(list, pools[0][0], NULL));
    // Half of the gate is open.
    ID3D12GraphicsCommandList_CopyBufferRegion(list, gate, 0, shared, 16, 8);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, gate, 8, shared, ITEM_BYTES + 80, 8);
    transition(list, gate, DEST, D3D12_RESOURCE_STATE_PREDICATION);
    for (UINT i = 0; i < SOURCES; ++i) {
        CHECK(image(&source[i], RGBA, 1, 1, 1, 0, DEST));
        const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = source[i]},
            from = {.pResource = input, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    .PlacedFootprint = {(UINT64)i * IMAGE_BYTES, {RGBA, W, H, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        transition(list, source[i], DEST, READ);
        for (UINT h = 0; h < 2; ++h)
            ID3D12Device_CreateShaderResourceView(dev, source[i], NULL, host(heaps[h], view_size, i));
    }
    const D3D12_SHADER_RESOURCE_VIEW_DESC items = {.ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.NumElements = ITEM_BYTES / 16, .StructureByteStride = 16}};
    for (UINT h = 0; h < 2; ++h)
        ID3D12Device_CreateShaderResourceView(dev, shared, &items, host(heaps[h], view_size, ITEMS));
    for (UINT i = 0; i < SAMPLERS; ++i) {
        const D3D12_TEXTURE_ADDRESS_MODE mode = i & 1 ? D3D12_TEXTURE_ADDRESS_MODE_WRAP : D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        const D3D12_SAMPLER_DESC info = {.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, .AddressU = mode, .AddressV = mode,
            .AddressW = mode, .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = (float)(1 + i / 2)};
        ID3D12Device_CreateSampler(dev, &info, host(samplers, sampler_size, i));
    }
    for (UINT l = 0; l < LISTS; ++l) {
        const int line = own_things(l);
        if (line)
            return line;
    }
    // Nothing is undefined from here on.
    const float zero[4] = {0};
    for (UINT l = 0; l < LISTS; ++l) {
        Recording r = recordings[0][l];
        r.list = list;
        for (UINT i = 0; i < OWN; ++i)
            r.state[i] = i + COLOR == MULTI ? D3D12_RESOURCE_STATE_RESOLVE_SOURCE : idle_state(COLOR + i);
        for (UINT i = 0; i < TARGETS; ++i) {
            need(&r, holder(i), TARGET);
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv(&r, i), zero, 0, NULL);
        }
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, host(dsvs, dsv_size, l), 3, 1, 0, 0, NULL);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heaps[0]);
        for (UINT mip = 0; mip < LEVELS + 2; ++mip) {
            const UINT what = mip < LEVELS ? SHELF : SOLID, n = views_of(&r) + CLEARS + mip;
            D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = RGBA, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D,
                .Texture2D = {mip, 0}};
            if (what == SOLID)
                view = (D3D12_UNORDERED_ACCESS_VIEW_DESC){.Format = DXGI_FORMAT_R32_FLOAT,
                    .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D, .Texture3D = {mip - LEVELS, 0, DEPTH >> (mip - LEVELS)}};
            const D3D12_CPU_DESCRIPTOR_HANDLE at = host(hidden, view_size, 0);
            ID3D12Device_CreateUnorderedAccessView(dev, mine(&r, what), NULL, &view, at);
            ID3D12Device_CreateUnorderedAccessView(dev, mine(&r, what), NULL, &view, host(heaps[0], view_size, n));
            need(&r, what, SHADER);
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, device(heaps[0], view_size, n), at, mine(&r, what), zero, 0, NULL);
        }
        for (UINT i = 0; i < 2; ++i) {
            need(&r, WORDS + i, DEST);
            ID3D12GraphicsCommandList_CopyBufferRegion(list, mine(&r, WORDS + i), 0, input, 0, BYTES);
        }
        for (UINT i = 0; i < OWN; ++i)
            need(&r, COLOR + i, idle_state(COLOR + i));
    }
    CHECK(ID3D12GraphicsCommandList_Close(list));
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
    CHECK(ID3D12CommandQueue_Signal(queue, fence, 1));
    CHECK(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL));
    return 0;
}

static int setup(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {0};
    const D3D12_QUERY_HEAP_DESC counts = {D3D12_QUERY_HEAP_TYPE_OCCLUSION, LISTS * QUERIES, 0};
    const D3D12_HEAP_DESC place = {BLOCK, {.Type = D3D12_HEAP_TYPE_DEFAULT}, 0, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    CHECK(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev));
    CHECK(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue));
    CHECK(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence));
    CHECK(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&starter));
    CHECK(ID3D12Device_CreateQueryHeap(dev, &counts, &IID_ID3D12QueryHeap, (void **)&queries));
    CHECK(ID3D12Device_CreateHeap(dev, &place, &IID_ID3D12Heap, (void **)&block));
    for (UINT i = 0; i < 3; ++i)
        if (!signature(i))
            return __LINE__;
    for (UINT i = 0; i < SLOTS * LISTS; ++i) {
        const UINT slot = i / LISTS, l = i % LISTS;
        for (UINT kind = 0; kind < 2; ++kind) {
            ID3D12CommandAllocator **pool = kind ? &bundle_pools[slot][l] : &pools[slot][l];
            ID3D12GraphicsCommandList **list = kind ? &bundles[slot][l] : &lists[slot][l];
            CHECK(ID3D12Device_CreateCommandAllocator(dev, kind, &IID_ID3D12CommandAllocator, (void **)pool));
            CHECK(ID3D12Device_CreateCommandList(dev, 0, kind, *pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)list));
            CHECK(ID3D12GraphicsCommandList_Close(*list));
        }
    }
    int line = pipelines();
    if (!line)
        line = resources();
    for (UINT i = 1; i < THREADS; ++i) {
        go[i] = CreateEventA(NULL, FALSE, FALSE, NULL);
        done[i] = CreateEventA(NULL, FALSE, FALSE, NULL);
        if (!line && !CreateThread(NULL, 0, helper, (void *)(size_t)i, 0, NULL))
            line = __LINE__;
    }
    return line;
}

// All that the lists read arrives now. One that runs again finds something else.
static void arrive(Recording *r, UINT *seed) {
    for (UINT n = 0; n < r->commands; ++n) {
        float *tint = later(r, CONSTANTS + n * 3 * SLICE + 2 * SLICE);
        tint[n % 4] = roll(seed, 7) * 0.125f;
    }
    memcpy(region + region_of(r), bytes_late[r->slot][r->id], LATE);
    for (UINT i = 0; i < LOOSE; ++i) {
        const UINT s = roll(seed, SOURCES);
        for (UINT h = 0; h < 2; ++h)
            ID3D12Device_CreateShaderResourceView(dev, source[s], NULL, host(heaps[h], view_size, views_of(r) + i));
    }
}

static int run(UINT frame, UINT *seed) {
    ID3D12CommandList *order[LISTS];
    const UINT slot = frame % SLOTS;
    for (UINT l = 0; l < LISTS; ++l) {
        arrive(&recordings[slot][l], seed);
        const UINT at = roll(seed, l + 1);
        order[l] = order[at];
        order[at] = (ID3D12CommandList *)recordings[slot][l].list;
    }
    const int waits = !roll(seed, 8);
    if (waits)
        CHECK(ID3D12CommandQueue_Wait(queue, starter, frame + 1));
    for (UINT i = 0, n; i < LISTS; i += n) {
        n = 1 + roll(seed, LISTS - i);
        ID3D12CommandQueue_ExecuteCommandLists(queue, n, order + i);
        // Once more, with what it left.
        if (!roll(seed, 4))
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, order + i);
    }
    CHECK(ID3D12CommandQueue_Signal(queue, fence, frame + 2));
    if (waits)
        CHECK(ID3D12Fence_Signal(starter, frame + 1));
    return 0;
}

static void say(UINT frame, UINT l, UINT block, UINT hash) {
    char line[40];
    const UINT words[4] = {frame, l, block, hash};
    UINT n = 0;
    for (UINT i = 0; i < 4; ++i, line[n++] = i == 4 ? 0 : ' ')
        for (int j = i == 3 ? 28 : 8; j >= 0; j -= 4)
            line[n++] = "0123456789abcdef"[words[i] >> j & 15];
    if (BLACK_TALK)
        OutputDebugStringA(line);
}

static UINT digest(UINT frame, UINT hash) {
    const UINT slot = frame % SLOTS, *words;
    if (FAILED(ID3D12Resource_Map(readback[slot], 0, NULL, (void **)&words)))
        return 0;
    for (UINT l = 0; l < LISTS; ++l, words += OUTPUT / 4) {
        for (UINT i = 0, block = 2166136261u; i < OUTPUT / 4; ++i) {
            const UINT at = i - COUNTS_AT / 4;
            // MoltenVK counts more or less when submissions split elsewhere.
            const int counts = at >= QUERIES * 2 || (BLACK_COUNTS && recordings[slot][l].begun >> at / 2 & 1);
            const UINT word = counts ? words[i] : 0;
            hash = (hash ^ word) * 16777619u;
            block = (block ^ word) * 16777619u;
            if (i % 1024 == 1023 || i == OUTPUT / 4 - 1)
                say(frame, l, i / 1024, block), block = 2166136261u;
        }
    }
    ID3D12Resource_Unmap(readback[slot], 0, NULL);
    return hash;
}

uint64_t entry(void) {
    const int line = setup();
    if (line)
        return 0xe0000000u | line;
    UINT hash = 2166136261u, seed = BLACK_SEED * 31 + 7;
    for (UINT frame = 0; frame < BLACK_FRAMES + SLOTS; ++frame) {
        const UINT slot = frame % SLOTS;
        if (frame >= SLOTS) {
            if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 2 - SLOTS, NULL)))
                return 0xe1000000u | frame;
            hash = digest(frame - SLOTS, hash);
        }
        if (frame >= BLACK_FRAMES)
            continue;
        for (UINT l = 0; l < LISTS; ++l) {
            Recording *r = &recordings[slot][l];
            again[l] = l >= FRESH && frame >= SLOTS && roll(&seed, 3) != 0;
            if (again[l])
                continue;
            drop(r);
            r->seed = BLACK_SEED * 65537 + frame * 256 + l;
        }
        quiet = roll(&seed, 2);
        for (UINT half = 0; half < 2; ++half) {
            for (UINT i = 1; i < THREADS; ++i)
                SetEvent(go[i]);
            record(0, frame, half);
            for (UINT i = 1; i < THREADS; ++i)
                WaitForSingleObject(done[i], INFINITE);
        }
        const int cause = failed ? failed : run(frame, &seed);
        if (cause)
            return 0xe2000000u | cause;
    }
    return 0x12000000u | hash >> 8;
}
