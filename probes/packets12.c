// What command lists hold beside draws: resolves, occlusion queries, discards,
// clears of unordered views and blend factors. What a call gets by pointer is
// overwritten once it returns, and some lists take other calls in between. A
// buffer and an image end while lists are recorded. All pixels and counts follow
// from the rectangles, so this program knows them.
#include "pipeline12.h"

#ifndef BLACK_FRAMES
#define BLACK_FRAMES 12
#endif
// With two, each of them records half of the lists of a frame at the same time.
#ifndef BLACK_THREADS
#define BLACK_THREADS 1
#endif
enum { RESOLVE, QUERY, DISCARD, CLEAR, BLEND, KINDS, LISTS = 2 * KINDS, SLOTS = 2, KNOWN = 12,
       W = 64, H = 64, PITCH = 256, IMAGE = PITCH * H, WORDS = 64, PART = IMAGE + 512,
       COLORS = 16, DRAWS = 40, QUERIES = 12, EXACT = QUERIES / 2, ALIVE = SLOTS + 1,
       BUSY = KINDS - 1, IDLE = KINDS + DISCARD };
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define TARGET D3D12_RESOURCE_STATE_RENDER_TARGET
#define UAV D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define SOURCE D3D12_RESOURCE_STATE_COPY_SOURCE
#define DEST D3D12_RESOURCE_STATE_COPY_DEST

typedef UINT Pixels[H][W];
static struct { Pixels out; UINT64 count[QUERIES]; UINT word[WORDS]; } expected[SLOTS][LISTS];
// What a thread knows of the list that it records. A draw replaces the bits of `factor`.
typedef struct { UINT seed, factor, open, begun; Pixels other; } Scratch;
static Scratch scratch[BLACK_THREADS];
// Each frame has its own vertices, in another order, and its own target for one list.
static struct { ID3D12Resource *vertices, *target; float (*vertex)[8]; } fresh[ALIVE];
static float shape[COLORS][3][8];
static ID3D12Resource *vertices;
static UINT turn;
static DWORD owner;
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12PipelineState *flat, *samples, *blended;
static ID3D12DescriptorHeap *targets, *views[2], *single;
static ID3D12QueryHeap *queries;
static ID3D12CommandAllocator *pools[SLOTS][LISTS];
static ID3D12GraphicsCommandList *lists[LISTS];
static ID3D12GraphicsCommandList1 *lists1[LISTS];
static ID3D12Resource *out[LISTS], *work[LISTS], *words[LISTS], *readback[SLOTS], *decoy;
static HANDLE go, done;
static int known, recorded;

void *memset(void *to, int value, size_t size) {
    for (volatile BYTE *at = to; size--; ++at)
        *at = value;
    return to;
}

static Scratch *mine(void) {
    return &scratch[BLACK_THREADS > 1 && GetCurrentThreadId() != owner];
}

static UINT pick(UINT limit) {
    UINT *seed = &mine()->seed;
    *seed = *seed * 1664525 + 1013904223;
    return (*seed >> 8) % limit;
}

static D3D12_RECT part(void) {
    const LONG left = pick(W), top = pick(H);
    return (D3D12_RECT){left, top, left + 1 + pick(W - left), top + 1 + pick(H - top)};
}

static UINT packed(UINT color) {
    return (color & 1) * 0xff | (color >> 1 & 1) * 0xff00 | (color >> 2 & 1) * 0xff0000 | (color >> 3) * 0xff000000;
}

static UINT area(D3D12_RECT r) { return (r.right - r.left) * (r.bottom - r.top); }

static void fill(Pixels to, D3D12_RECT r, UINT color) {
    const UINT factor = mine()->factor;
    for (LONG y = r.top; known && y < r.bottom; ++y)
        for (LONG x = r.left; x < r.right; ++x)
            to[y][x] = (to[y][x] & ~factor) | (packed(color) & factor);
}

// Leaves the rest of `to` as it is.
static void move(Pixels to, UINT x, UINT y, Pixels from, D3D12_RECT r) {
    for (LONG row = r.top; known && row < r.bottom; ++row)
        for (LONG col = r.left; col < r.right; ++col)
            to[y + row - r.top][x + col - r.left] = from[row][col];
}

static HRESULT resource(ID3D12Resource **res, D3D12_HEAP_TYPE type, UINT bytes, UINT count, D3D12_RESOURCE_FLAGS flags,
                        D3D12_RESOURCE_STATES state) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    if (!bytes)
        info = (D3D12_RESOURCE_DESC){.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H,
            .DepthOrArraySize = 1, .MipLevels = 1, .Format = RGBA, .SampleDesc = {count, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, state, NULL, &IID_ID3D12Resource, (void **)res);
}

static HRESULT descriptors(ID3D12DescriptorHeap **heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, int visible) {
    const D3D12_DESCRIPTOR_HEAP_DESC info = {.Type = type, .NumDescriptors = count, .Flags = visible};
    return ID3D12Device_CreateDescriptorHeap(dev, &info, &IID_ID3D12DescriptorHeap, (void **)heap);
}

static D3D12_CPU_DESCRIPTOR_HANDLE host(ID3D12DescriptorHeap *heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, type);
    return at;
}

static void view(UINT l, int buffer, D3D12_CPU_DESCRIPTOR_HANDLE at) {
    const D3D12_UNORDERED_ACCESS_VIEW_DESC info = {
        .Format = DXGI_FORMAT_R32_UINT, .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer = {.NumElements = WORDS}};
    ID3D12Device_CreateUnorderedAccessView(dev, buffer ? words[l] : out[l], NULL, buffer ? &info : NULL, at);
}

static void aim(UINT l, UINT index) {
    const D3D12_CPU_DESCRIPTOR_HANDLE at = host(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, index);
    ID3D12GraphicsCommandList_OMSetRenderTargets(lists[l], 1, &at, FALSE, NULL);
}

static void clear(UINT l, UINT index, Pixels to) {
    const UINT color = pick(COLORS);
    const float value[] = {color & 1, color >> 1 & 1, color >> 2 & 1, color >> 3};
    ID3D12GraphicsCommandList_ClearRenderTargetView(lists[l], host(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, index), value, 0, NULL);
    fill(to, (D3D12_RECT){0, 0, W, H}, color);
}

static UINT paint(UINT l, Pixels to) {
    const D3D12_RECT where = part();
    const UINT color = pick(COLORS);
    ID3D12GraphicsCommandList_RSSetScissorRects(lists[l], 1, &where);
    ID3D12GraphicsCommandList_DrawInstanced(lists[l], 3, 1, 3 * ((color + turn) % COLORS), 0);
    fill(to, where, color);
    return area(where);
}

// The dispatcher takes the first half of the list, for its own sake or for that of an object that ends.
static void interrupt(UINT l, UINT frame) {
    if (frame % 3 == 1)
        ID3D12GraphicsCommandList1_SetViewInstanceMask(lists1[l], 1);
    ID3D12DescriptorHeap *heap;
    if (frame % 3 == 2 && SUCCEEDED(descriptors(&heap, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, 0)))
        ID3D12DescriptorHeap_Release(heap);
}

// Makes what a frame needs. What an earlier one had ends, now that the GPU is done with it.
static int renew(UINT frame) {
    const UINT i = frame % ALIVE;
    if (fresh[i].vertices) {
        memset(fresh[i].vertex, 0xa5, sizeof(shape));
        ID3D12Resource_Release(fresh[i].vertices);
        ID3D12Resource_Release(fresh[i].target);
    }
    if (FAILED(resource(&fresh[i].vertices, D3D12_HEAP_TYPE_UPLOAD, sizeof(shape), 1, 0, D3D12_RESOURCE_STATE_GENERIC_READ)) ||
        FAILED(resource(&fresh[i].target, D3D12_HEAP_TYPE_DEFAULT, 0, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, TARGET)) ||
        FAILED(ID3D12Resource_Map(fresh[i].vertices, 0, NULL, (void **)&fresh[i].vertex)))
        return 0;
    for (UINT n = 0; n < COLORS * 3; ++n)
        for (UINT j = 0; j < 8; ++j)
            fresh[i].vertex[(n + frame % COLORS * 3) % (COLORS * 3)][j] = shape[n / 3][n % 3][j];
    return 1;
}

static void resolves(UINT l, UINT i, Pixels to) {
    if (i % 10 != 9)
        return;
    transition(lists[l], work[l], TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    D3D12_RECT from = {0, 0, W, H};
    if (i == 9) {
        ID3D12GraphicsCommandList_ResolveSubresource(lists[l], out[l], 0, work[l], 0, RGBA);
        move(to, 0, 0, mine()->other, from);
    } else {
        from = part();
        const UINT x = pick(W + 1 - (from.right - from.left)), y = pick(H + 1 - (from.bottom - from.top));
        move(to, x, y, mine()->other, from);
        ID3D12GraphicsCommandList1_ResolveSubresourceRegion(lists1[l], out[l], 0, x, y, work[l], 0, &from, RGBA,
                                                            D3D12_RESOLVE_MODE_AVERAGE);
        memset(&from, 0xa5, sizeof(from));
    }
    transition(lists[l], work[l], D3D12_RESOURCE_STATE_RESOLVE_SOURCE, TARGET);
}

static D3D12_QUERY_TYPE type_of(UINT query) {
    return query < EXACT ? D3D12_QUERY_TYPE_OCCLUSION : D3D12_QUERY_TYPE_BINARY_OCCLUSION;
}

// Up to five queries are open at once, and they end in any order.
static void count(UINT l, UINT i, UINT pixels, UINT64 *counts) {
    Scratch *s = mine();
    if (!i)
        s->open = s->begun = 0;
    for (UINT q = 0; q < QUERIES; ++q)
        counts[q] = i ? counts[q] + (s->open >> q & 1) * pixels : 0;
    for (UINT end = i % 4 == 3 || i == DRAWS - 1; end && s->open; end = i == DRAWS - 1) {
        UINT q = pick(QUERIES);
        while (!(s->open >> q & 1))
            q = (q + 1) % QUERIES;
        ID3D12GraphicsCommandList_EndQuery(lists[l], queries, type_of(q), l / KINDS * QUERIES + q);
        s->open &= ~(1u << q);
    }
    if (i % 3 == 0 && s->begun < QUERIES) {
        // Both kinds take turns.
        const UINT q = s->begun / 2 + (s->begun & 1) * EXACT;
        ID3D12GraphicsCommandList_BeginQuery(lists[l], queries, type_of(q), l / KINDS * QUERIES + q);
        s->open |= 1u << q;
        ++s->begun;
    }
}

static void discards(UINT l, UINT i, Pixels to) {
    if (i == 0) {
        ID3D12GraphicsCommandList_DiscardResource(lists[l], work[l], NULL);
        clear(l, l + LISTS, mine()->other);
        aim(l, l + LISTS);
    }
    if (i != DRAWS / 2)
        return;
    D3D12_RECT from = part();
    const UINT x = pick(W + 1 - (from.right - from.left)), y = pick(H + 1 - (from.bottom - from.top));
    const D3D12_BOX box = {from.left, from.top, 0, from.right, from.bottom, 1};
    const D3D12_TEXTURE_COPY_LOCATION a = {.pResource = out[l]}, b = {.pResource = work[l]};
    move(to, x, y, mine()->other, from);
    transition(lists[l], work[l], TARGET, SOURCE);
    transition(lists[l], out[l], TARGET, DEST);
    ID3D12GraphicsCommandList_CopyTextureRegion(lists[l], &a, x, y, 0, &b, &box);
    transition(lists[l], out[l], DEST, TARGET);
    transition(lists[l], work[l], SOURCE, TARGET);
    D3D12_DISCARD_REGION region = {1, &from, 0, 1};
    ID3D12GraphicsCommandList_DiscardResource(lists[l], work[l], &region);
    memset(&region, 0xa5, sizeof(region));
    ID3D12GraphicsCommandList_DiscardResource(lists[l], work[l], NULL);
    aim(l, l);
}

static void clears(UINT l, UINT i, Pixels to, UINT *word) {
    if (i % 4 != 3)
        return;
    const D3D12_CPU_DESCRIPTOR_HANDLE at = host(single, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, mine() - scratch);
    ID3D12DescriptorHeap **heap = &views[i / 4 % 2];
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(*heap);
    const int buffer = i % 12 == 11;
    const UINT color = pick(COLORS), bits = pick(1 << 24), rects = i % 24 < 12 ? 0 : 1 + pick(3);
    gpu.ptr += (l / KINDS * 2 + buffer) *
               ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(lists[l], 1, heap);
    view(l, buffer, at);
    D3D12_RECT rect[3] = {{0, 0, W, H}};
    for (UINT r = 0; r < (rects ? rects : 1); ++r) {
        if (rects)
            rect[r] = part();
        if (buffer)
            rect[r].top = 0, rect[r].bottom = 1;
        else
            fill(to, rect[r], color);
        for (LONG n = rect[r].left; buffer && n < rect[r].right; ++n)
            word[n] = bits;
    }
    UINT value[4] = {color & 1, color >> 1 & 1, color >> 2 & 1, color >> 3};
    if (i % 24 == 3) {
        float one[4] = {value[0], value[1], value[2], value[3]};
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(lists[l], gpu, at, out[l], one, 0, NULL);
        memset(one, 0xa5, sizeof(one));
    } else {
        for (UINT n = 0; n < 4; ++n)
            value[n] = buffer ? bits : value[n] * 255;
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(lists[l], gpu, at, buffer ? words[l] : out[l], value,
                                                               rects, rect);
    }
    memset(value, 0xa5, sizeof(value));
    memset(rect, 0xa5, sizeof(rect));
    ID3D12Device_CreateUnorderedAccessView(dev, decoy, NULL, NULL, at);
    const D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
    ID3D12GraphicsCommandList_ResourceBarrier(lists[l], 1, &order);
}

// The first draws find the factor of a new list.
static void blends(UINT l, UINT i) {
    if (i % 3 != 2)
        return;
    const UINT color = pick(COLORS);
    float value[4] = {color & 1, color >> 1 & 1, color >> 2 & 1, color >> 3};
    ID3D12GraphicsCommandList_OMSetBlendFactor(lists[l], i % 9 == 8 ? NULL : value);
    memset(value, 0xa5, sizeof(value));
    mine()->factor = i % 9 == 8 ? ~0u : packed(color);
}

static int record(UINT l, UINT frame) {
    ID3D12GraphicsCommandList *list = lists[l];
    const UINT slot = frame % SLOTS, kind = l % KINDS;
    const D3D12_RESOURCE_STATES state = kind == RESOLVE ? D3D12_RESOURCE_STATE_RESOLVE_DEST : kind == CLEAR ? UAV : TARGET;
    const D3D12_VERTEX_BUFFER_VIEW geometry = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(shape), 32};
    const D3D12_VIEWPORT viewport = {0, 0, W, H, 0, 1};
    UINT(*result)[W] = expected[slot][l].out, (*other)[W] = mine()->other;
    if (FAILED(ID3D12CommandAllocator_Reset(pools[slot][l])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pools[slot][l], kind == RESOLVE ? samples : kind == BLEND ? blended : flat)))
        return 0;
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &geometry);
    transition(list, out[l], SOURCE, state);
    const int direct = kind == QUERY || kind == BLEND;
    if (direct || kind == DISCARD)
        clear(l, l, result);
    else
        clear(l, l + LISTS, other);
    aim(l, direct ? l : l + LISTS);
    for (UINT i = 0; i < DRAWS; ++i) {
        if (kind == DISCARD)
            discards(l, i, result);
        if (kind == BLEND)
            blends(l, i);
        const UINT pixels = paint(l, direct || (kind == DISCARD && i >= DRAWS / 2) ? result : other);
        if (kind == RESOLVE)
            resolves(l, i, result);
        if (kind == QUERY)
            count(l, i, pixels, expected[slot][l].count);
        if (kind == CLEAR)
            clears(l, i, result, expected[slot][l].word);
        if (known && i == DRAWS / 2 + 1)
            interrupt(l, frame);
        if (l == BUSY && i == DRAWS / 2 && !renew(frame + 1))
            return 0;
    }
    mine()->factor = ~0u;
    const UINT first = l / KINDS * QUERIES, rest = l * PART + IMAGE;
    if (kind == QUERY) {
        ID3D12GraphicsCommandList_ResolveQueryData(list, queries, type_of(0), first, EXACT, readback[slot], rest);
        ID3D12GraphicsCommandList_ResolveQueryData(list, queries, type_of(EXACT), first + EXACT, QUERIES - EXACT,
                                                   readback[slot], rest + EXACT * 8);
    }
    if (kind == CLEAR) {
        transition(list, words[l], UAV, SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, readback[slot], rest, words[l], 0, WORDS * 4);
        transition(list, words[l], SOURCE, UAV);
    }
    transition(list, out[l], state, SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = out[l]};
    const D3D12_TEXTURE_COPY_LOCATION bytes = {.pResource = readback[slot],
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, .PlacedFootprint = {l * PART, {RGBA, W, H, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &bytes, 0, 0, 0, &from, NULL);
    return SUCCEEDED(ID3D12GraphicsCommandList_Close(list));
}

// Lists name what this frame has from here on.
static void use(UINT frame) {
    vertices = fresh[frame % ALIVE].vertices;
    turn = frame % COLORS;
    work[IDLE] = fresh[frame % ALIVE].target;
    ID3D12Device_CreateRenderTargetView(dev, work[IDLE], NULL, host(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, IDLE + LISTS));
}

// Records what nobody executes, and still names what ends in this frame. With
// an empty queue that is not put off.
static int idle(UINT frame) {
    if (frame % 4 == 3 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame, NULL)))
        return 0;
    use(frame - SLOTS);
    return record(IDLE, frame);
}

static int share(UINT thread, UINT frame) {
    for (UINT l = thread; l < LISTS; l += BLACK_THREADS)
        if (!record(l, frame))
            return 0;
    return 1;
}

static DWORD WINAPI second(void *unused) {
    (void)unused;
    for (UINT frame = 0; frame < BLACK_FRAMES; ++frame) {
        WaitForSingleObject(go, INFINITE);
        recorded = share(1, frame);
        SetEvent(done);
    }
    return 0;
}

static int setup(void) {
    static const float corners[3][2] = {{-1, 1}, {3, 1}, {-1, -3}};
    // The shader scales and shifts red and green. These become zero and one.
    static const float levels[4][2] = {{-1.0f / 6, 7.0f / 6}, {-0.5f, 1.5f}, {0, 1}, {0, 1}};
    const D3D12_QUERY_HEAP_DESC counts = {D3D12_QUERY_HEAP_TYPE_OCCLUSION, LISTS / KINDS * QUERIES, 0};
    const D3D12_COMMAND_QUEUE_DESC direct = {0};
    ID3DBlob *blob;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 1;
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&flat)))
        return 2;
    D3D12_RENDER_TARGET_BLEND_DESC *blend = &desc.BlendState.RenderTarget[0], opaque = *blend;
    blend->BlendEnable = TRUE;
    blend->SrcBlend = blend->SrcBlendAlpha = D3D12_BLEND_BLEND_FACTOR;
    blend->DestBlend = blend->DestBlendAlpha = D3D12_BLEND_INV_BLEND_FACTOR;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&blended)))
        return 2;
    *blend = opaque;
    desc.SampleDesc.Count = 4;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&samples)) ||
        FAILED(ID3D12Device_CreateQueryHeap(dev, &counts, &IID_ID3D12QueryHeap, (void **)&queries)) ||
        FAILED(descriptors(&targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2 * LISTS, 0)) ||
        FAILED(descriptors(&views[0], D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, LISTS / KINDS * 2, 1)) ||
        FAILED(descriptors(&views[1], D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, LISTS / KINDS * 2, 1)) ||
        FAILED(descriptors(&single, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, BLACK_THREADS, 0)) ||
        FAILED(resource(&decoy, D3D12_HEAP_TYPE_DEFAULT, 0, 1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, UAV)))
        return 3;
    for (UINT i = 0; i < COLORS * 3; ++i) {
        float *vertex = shape[i / 3][i % 3];
        vertex[0] = corners[i % 3][0], vertex[1] = corners[i % 3][1], vertex[3] = 1;
        for (UINT j = 0; j < 4; ++j)
            vertex[4 + j] = levels[j][i / 3 >> j & 1];
    }
    for (UINT i = 0; i < SLOTS; ++i)
        if (FAILED(resource(&readback[i], D3D12_HEAP_TYPE_READBACK, LISTS * PART, 1, 0, DEST)))
            return 4;
    for (UINT l = 0; l < LISTS; ++l) {
        const int clears = l % KINDS == CLEAR;
        const D3D12_RESOURCE_FLAGS flags = clears ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
                                                  : D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        if (FAILED(resource(&out[l], D3D12_HEAP_TYPE_DEFAULT, 0, 1, flags, SOURCE)) ||
            FAILED(resource(&work[l], D3D12_HEAP_TYPE_DEFAULT, 0, l % KINDS == RESOLVE ? 4 : 1,
                            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, TARGET)))
            return 5;
        if (!clears)
            ID3D12Device_CreateRenderTargetView(dev, out[l], NULL, host(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, l));
        ID3D12Device_CreateRenderTargetView(dev, work[l], NULL, host(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, l + LISTS));
        if (clears && FAILED(resource(&words[l], D3D12_HEAP_TYPE_DEFAULT, WORDS * 4, 1, flags, UAV)))
            return 5;
        for (UINT i = 0; clears && i < 4; ++i)
            view(l, i & 1, host(views[i / 2], D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, l / KINDS * 2 + (i & 1)));
        for (UINT i = 0; i < SLOTS; ++i)
            if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pools[i][l])))
                return 6;
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pools[0][l], NULL, &IID_ID3D12GraphicsCommandList,
                                                  (void **)&lists[l])) ||
            FAILED(ID3D12GraphicsCommandList_QueryInterface(lists[l], &IID_ID3D12GraphicsCommandList1, (void **)&lists1[l])) ||
            FAILED(ID3D12GraphicsCommandList_Close(lists[l])))
            return 6;
    }
    if (!renew(0))
        return 11;
    owner = GetCurrentThreadId();
    for (UINT i = 0; i < BLACK_THREADS; ++i)
        scratch[i].seed = i + 1, scratch[i].factor = ~0u;
    if (BLACK_THREADS == 1)
        return 0;
    go = CreateEventA(NULL, FALSE, FALSE, NULL);
    done = CreateEventA(NULL, FALSE, FALSE, NULL);
    return CreateThread(NULL, 0, second, NULL, 0, NULL) ? 0 : 10;
}

// Zero, or the first list and part that differ.
static UINT wrong(UINT slot) {
    BYTE *bytes;
    if (FAILED(ID3D12Resource_Map(readback[slot], 0, NULL, (void **)&bytes)))
        return 0xff;
    for (UINT l = 0; l < LISTS; ++l, bytes += PART) {
        const UINT *pixels = (const UINT *)bytes, *want = expected[slot][l].out[0];
        const UINT64 *counts = (const UINT64 *)(bytes + IMAGE);
        for (UINT i = 0; i < W * H; ++i)
            if (pixels[i] != want[i])
                return l << 4 | 1;
        for (UINT q = 0; l % KINDS == QUERY && q < QUERIES; ++q)
            if (counts[q] != (q < EXACT ? expected[slot][l].count[q] : expected[slot][l].count[q] != 0))
                return l << 4 | 2;
        for (UINT i = 0; l % KINDS == CLEAR && i < WORDS; ++i)
            if (((const UINT *)counts)[i] != expected[slot][l].word[i])
                return l << 4 | 3;
    }
    ID3D12Resource_Unmap(readback[slot], 0, NULL);
    return 0;
}

uint64_t entry(void) {
    const int cause = setup();
    if (cause)
        return cause;
    for (UINT frame = 0; frame < BLACK_FRAMES + SLOTS; ++frame) {
        if (frame >= SLOTS) {
            if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 1 - SLOTS, NULL)))
                return 7;
            const UINT part = frame + KNOWN >= BLACK_FRAMES + SLOTS ? wrong(frame % SLOTS) : 0;
            if (part)
                return 0xbad00000 | (frame - SLOTS) % 256 << 8 | part;
        }
        if (frame >= BLACK_FRAMES)
            continue;
        known = frame + KNOWN >= BLACK_FRAMES;
        if (frame >= SLOTS && !idle(frame))
            return 12;
        use(frame);
        if (BLACK_THREADS > 1)
            SetEvent(go);
        const int fine = share(0, frame);
        if ((BLACK_THREADS > 1 && (WaitForSingleObject(done, INFINITE) || !recorded)) || !fine)
            return 8;
        ID3D12CommandQueue_ExecuteCommandLists(queue, LISTS, (ID3D12CommandList **)lists);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)))
            return 9;
    }
    return 0x9ac7e712;
}
