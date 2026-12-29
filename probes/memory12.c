#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D12_HEAP_DESC) == 48 && offsetof(D3D12_HEAP_DESC, Alignment) == 32 &&
               offsetof(ID3D12HeapVtbl, GetDesc) == 8 * 8 &&
               offsetof(ID3D12DeviceVtbl, CreateHeap) == 28 * 8 &&
               offsetof(ID3D12DeviceVtbl, CreatePlacedResource) == 29 * 8 &&
               offsetof(ID3D12ResourceVtbl, GetHeapProperties) == 14 * 8 &&
               offsetof(ID3D12GraphicsCommandListVtbl, CopyBufferRegion) == 15 * 8 &&
               offsetof(ID3D12GraphicsCommandListVtbl, CopyResource) == 17 * 8, "D3D12 buffer ABI");

enum { ALIGNMENT = 65536, BUFFER_BYTES = 16384, DATA = 4096, PASSES = 3 };
enum { UPLOAD_BYTES = 8 << 20, LAST_WORD = UPLOAD_BYTES - 4 };

static const D3D12_HEAP_DESC local = {
    .SizeInBytes = 2 * ALIGNMENT,
    .Properties = {.Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1},
    .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
    .Width = BUFFER_BYTES,
    .Height = 1,
    .DepthOrArraySize = 1,
    .MipLevels = 1,
    .SampleDesc = {1, 0},
    .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};

static inline HRESULT place(ID3D12Device *dev, ID3D12Heap *heap, uint64_t offset,
                            D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    return ID3D12Device_CreatePlacedResource(dev, heap, offset, &buffer, state, NULL,
                                             &IID_ID3D12Resource, (void **)out);
}

static inline void barrier(ID3D12GraphicsCommandList *list, ID3D12Resource *resource) {
    D3D12_RESOURCE_BARRIER transition = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                       D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &transition);
}

static inline uint32_t pattern(uint32_t x, uint32_t pass) {
    return (x * 0x9e3779b1u) ^ (0xa1691au + 187 * pass);
}

uint64_t entry(void) {
#ifdef HIGH_UPLOAD
    if (!VirtualAlloc(NULL, 100ull << 30, MEM_RESERVE, PAGE_NOACCESS))
        return 90;
#endif
    ID3D12Device *dev;
    ID3D12Heap *heap, *up, *down;
    ID3D12Resource *a, *b, *c, *upload, *readback;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    ID3D12Resource *common_up, *common_down;
    D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC large = buffer;
    large.Width = UPLOAD_BYTES;
    if (ID3D12Device_CreateCommittedResource(dev, &host, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED, &large,
                                             D3D12_RESOURCE_STATE_COMMON, NULL, &IID_ID3D12Resource,
                                             (void **)&common_up) != S_OK || !common_up)
        return 25;
    host.Type = D3D12_HEAP_TYPE_READBACK;
    if (ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_COMMON,
                                             NULL, &IID_ID3D12Resource, (void **)&common_down) != S_OK ||
        !common_down)
        return 26;
    // A buffer may refuse shader views, and an upload buffer may name only
    // the reads it needs.
    ID3D12Resource *staging;
    D3D12_RESOURCE_DESC opaque = buffer;
    opaque.Flags = D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &opaque, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&staging)) ||
        ID3D12Resource_GetDesc(staging).Flags != opaque.Flags || ID3D12Resource_Release(staging))
        return 27;
    host.Type = D3D12_HEAP_TYPE_UPLOAD;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer,
                                                    D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER, NULL,
                                                    &IID_ID3D12Resource, (void **)&staging)) ||
        ID3D12Resource_Release(staging))
        return 28;
    D3D12_HEAP_DESC d = local;
    if (ID3D12Device_CreateHeap(dev, &local, &IID_ID3D12Heap, NULL) != S_FALSE)
        return 2;
    d.SizeInBytes = 0;
    heap = (ID3D12Heap *)(uintptr_t)1;
    if (ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&heap) != E_INVALIDARG || heap)
        return 3;
    d = local;
    d.Alignment = 4096;
    if (SUCCEEDED(ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&heap)) || heap)
        return 4;
    d = local;
    d.Flags = D3D12_HEAP_FLAG_DENY_BUFFERS;
    a = (ID3D12Resource *)(uintptr_t)1;
    if (FAILED(ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&heap)) || !heap ||
        SUCCEEDED(place(dev, heap, 0, D3D12_RESOURCE_STATE_COMMON, &a)) || a ||
        ID3D12Heap_Release(heap))
        return 5;
    d.Flags |= D3D12_HEAP_FLAG_DENY_RT_DS_TEXTURES | D3D12_HEAP_FLAG_DENY_NON_RT_DS_TEXTURES;
    if (SUCCEEDED(ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&heap)) || heap ||
        ID3D12Device_CreateHeap(dev, &local, &IID_ID3D12Fence, (void **)&heap) != E_NOINTERFACE || heap)
        return 5;
    if (FAILED(ID3D12Device_CreateHeap(dev, &local, &IID_ID3D12Heap, (void **)&heap)))
        return 6;
    d = ID3D12Heap_GetDesc(heap);
    ID3D12Pageable *page;
    ID3D12Device *owner;
    ULONG baseline = ID3D12Device_AddRef(dev);
    if (baseline < 3 || ID3D12Device_Release(dev) != baseline - 1)
        return 23;
    if (d.SizeInBytes != local.SizeInBytes || d.Alignment != ALIGNMENT || d.Flags != local.Flags ||
        d.Properties.Type != D3D12_HEAP_TYPE_DEFAULT ||
        FAILED(ID3D12Heap_QueryInterface(heap, &IID_ID3D12Pageable, (void **)&page)) ||
        (void *)page != (void *)heap || ID3D12Pageable_Release(page) != 1 ||
        FAILED(ID3D12Heap_GetDevice(heap, &IID_ID3D12Device, (void **)&owner)) || owner != dev ||
        ID3D12Device_Release(owner) != baseline - 1 || FAILED(ID3D12Heap_SetName(heap, L"Scratch buffers")))
        return 7;
    d = local;
    d.Properties.Type = D3D12_HEAP_TYPE_UPLOAD;
    if (FAILED(ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&up)))
        return 8;
    d.Properties.Type = D3D12_HEAP_TYPE_READBACK;
    if (FAILED(ID3D12Device_CreateHeap(dev, &d, &IID_ID3D12Heap, (void **)&down)))
        return 9;
    a = (ID3D12Resource *)(uintptr_t)1;
    if (SUCCEEDED(place(dev, heap, 1, 0, &a)) || a ||
        SUCCEEDED(place(dev, heap, UINT64_MAX - 65535, 0, &a)) || a ||
        SUCCEEDED(place(dev, heap, d.SizeInBytes, 0, &a)) || a ||
        SUCCEEDED(place(dev, heap, 0, D3D12_RESOURCE_STATE_RENDER_TARGET, &a)) || a ||
        SUCCEEDED(place(dev, up, 0, D3D12_RESOURCE_STATE_COPY_DEST, &a)) || a ||
        SUCCEEDED(place(dev, down, 0, D3D12_RESOURCE_STATE_GENERIC_READ, &a)) || a ||
        place(dev, up, 0, D3D12_RESOURCE_STATE_COMMON, NULL) != S_FALSE ||
        place(dev, down, 0, D3D12_RESOURCE_STATE_COMMON, NULL) != S_FALSE ||
        place(dev, heap, 0, D3D12_RESOURCE_STATE_COPY_DEST, NULL) != S_FALSE)
        return 10;
    D3D12_RESOURCE_DESC invalid = buffer;
    invalid.Width = ALIGNMENT + 1;
    if (SUCCEEDED(ID3D12Device_CreatePlacedResource(dev, heap, ALIGNMENT, &invalid, 0, NULL,
                                                    &IID_ID3D12Resource, (void **)&a)) || a)
        return 11;
    invalid = buffer;
    invalid.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if (SUCCEEDED(ID3D12Device_CreatePlacedResource(dev, heap, 0, &invalid, 0, NULL,
                                                    &IID_ID3D12Resource, (void **)&a)) || a)
        return 12;
    if (FAILED(place(dev, heap, 0, D3D12_RESOURCE_STATE_COPY_DEST, &a)) ||
        FAILED(place(dev, heap, ALIGNMENT, D3D12_RESOURCE_STATE_COMMON, &b)) ||
        FAILED(place(dev, up, ALIGNMENT, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(place(dev, down, ALIGNMENT, D3D12_RESOURCE_STATE_COPY_DEST, &readback)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local.Properties, 0, &buffer,
                                                    D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&c)))
        return 13;
    UINT64 base = ID3D12Resource_GetGPUVirtualAddress(a);
    D3D12_HEAP_PROPERTIES props;
    D3D12_HEAP_FLAGS flags;
    if (FAILED(ID3D12Resource_GetHeapProperties(common_up, &props, &flags)) ||
        props.Type != D3D12_HEAP_TYPE_UPLOAD || flags != D3D12_HEAP_FLAG_CREATE_NOT_ZEROED ||
        ID3D12Resource_GetDesc(common_up).Width != UPLOAD_BYTES)
        return 27;
    if (!base || base % ALIGNMENT || ID3D12Resource_GetGPUVirtualAddress(b) - base != ALIGNMENT ||
        !ID3D12Resource_GetGPUVirtualAddress(c) || ID3D12Resource_GetGPUVirtualAddress(c) == base ||
        ID3D12Resource_GetDesc(a).Width != BUFFER_BYTES ||
        FAILED(ID3D12Resource_GetHeapProperties(b, &props, &flags)) ||
        props.Type != D3D12_HEAP_TYPE_DEFAULT || flags != local.Flags)
        return 14;
    // A failed Map leaves the pointer alone.
    void *const untouched = (void *)(uintptr_t)1, *mapped = untouched;
    D3D12_RANGE bad = {BUFFER_BYTES, BUFFER_BYTES + 1};
    if (SUCCEEDED(ID3D12Resource_Map(a, 0, NULL, &mapped)) || mapped != untouched ||
        SUCCEEDED(ID3D12Resource_Map(upload, 0, &bad, &mapped)) || mapped != untouched)
        return 15;
    ID3D12Heap_Release(heap);
    ID3D12Heap_Release(up);
    ID3D12Heap_Release(down);
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_COPY};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 16;
    D3D12_RANGE empty = {0, 0}, written = {256, 256 + DATA}, reads = {512, 512 + DATA};
    D3D12_RANGE tail = {LAST_WORD, UPLOAD_BYTES}, head = {0, 4};
    ID3D12GraphicsCommandList_CopyBufferRegion(list, common_down, 0, common_up, LAST_WORD, 4);
#ifdef BLACK_COPY_OOB
    ID3D12GraphicsCommandList_CopyBufferRegion(list, a, BUFFER_BYTES - DATA + 1, upload, 256, DATA);
#else
    ID3D12GraphicsCommandList_CopyBufferRegion(list, a, 1024, upload, 256, DATA);
#endif
#ifndef BLACK_COPY_STATE
    barrier(list, a);
#endif
    ID3D12GraphicsCommandList_CopyResource(list, b, a);
    barrier(list, b);
    ID3D12GraphicsCommandList_CopyResource(list, c, b);
    barrier(list, c);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 512, c, 1024, DATA);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 17;
#ifdef BLACK_COPY_STALE
    ID3D12Resource_Release(a);
#endif
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    for (UINT pass = 0; pass < PASSES; ++pass) {
        if (FAILED(ID3D12Resource_Map(common_up, 0, &empty, &mapped)))
            return 28;
#ifdef HIGH_UPLOAD
        if ((uintptr_t)mapped < (64ull << 30))
            return 91;
#endif
        ((uint32_t *)mapped)[LAST_WORD / 4] = pattern(LAST_WORD / 4, pass);
        ID3D12Resource_Unmap(common_up, 0, &tail);
        if (FAILED(ID3D12Resource_Map(upload, 0, &empty, &mapped)))
            return 18;
        for (UINT i = 0; i < DATA / 4; ++i)
            ((uint32_t *)mapped)[i + 64] = pattern(i, pass);
        ID3D12Resource_Unmap(upload, 0, &written);
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, pass + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, pass + 1, NULL)) ||
            ID3D12Fence_GetCompletedValue(fence) != pass + 1)
            return 19;
        if (FAILED(ID3D12Resource_Map(readback, 0, &reads, &mapped)))
            return 20;
        for (UINT i = 0; i < DATA / 4; ++i)
            if (((uint32_t *)mapped)[i + 128] != pattern(i, pass))
                return 21;
        ID3D12Resource_Unmap(readback, 0, &empty);
        if (FAILED(ID3D12Resource_Map(common_down, 0, &head, &mapped)) ||
            *(uint32_t *)mapped != pattern(LAST_WORD / 4, pass))
            return 29;
        ID3D12Resource_Unmap(common_down, 0, &empty);
    }
    if (ID3D12Resource_Release(a) || ID3D12Resource_Release(b) || ID3D12Resource_Release(c) ||
        ID3D12Resource_Release(common_up) || ID3D12Resource_Release(common_down) ||
        ID3D12Resource_Release(upload) || ID3D12Resource_Release(readback))
        return 22;
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Device_Release(dev))
        return 24;
    return 0x4d454d31;
}
