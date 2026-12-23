#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D12_QUERY_HEAP_DESC) == 12 && sizeof(ID3D12QueryHeapVtbl) == 64 &&
               offsetof(ID3D12DeviceVtbl, CreateQueryHeap) == 39 * 8 &&
               offsetof(ID3D12GraphicsCommandListVtbl, BeginQuery) == 52 * 8 &&
               offsetof(ID3D12GraphicsCommandListVtbl, EndQuery) == 53 * 8 &&
               offsetof(ID3D12GraphicsCommandListVtbl, ResolveQueryData) == 54 * 8,
               "D3D12 query Win64 ABI");

static HRESULT create(ID3D12Device *dev, D3D12_QUERY_HEAP_DESC desc, ID3D12QueryHeap **out) {
    return ID3D12Device_CreateQueryHeap(dev, &desc, &IID_ID3D12QueryHeap, (void **)out);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) != S_OK)
        return 1;
    D3D12_QUERY_HEAP_DESC occlusion = {D3D12_QUERY_HEAP_TYPE_OCCLUSION, 8, 0};
    D3D12_QUERY_HEAP_DESC timestamp = {D3D12_QUERY_HEAP_TYPE_TIMESTAMP, 64, 1};
    ID3D12QueryHeap *samples, *ticks;
    if (create(dev, occlusion, NULL) != S_FALSE || create(dev, timestamp, NULL) != S_FALSE)
        return 2;
    ULONG baseline = ID3D12Device_AddRef(dev);
    if (ID3D12Device_Release(dev) != baseline - 1 ||
        create(dev, occlusion, &samples) != S_OK || !samples ||
        create(dev, timestamp, &ticks) != S_OK || !ticks || samples == ticks)
        return 3;
#ifdef BLACK_QUERY_COMMANDS
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    const D3D12_COMMAND_LIST_TYPE type = D3D12_COMMAND_LIST_TYPE_DIRECT;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, type, &IID_ID3D12CommandAllocator,
                                                   (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, type, allocator, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 4;
#ifdef BLACK_QUERY_BEGIN
    ID3D12GraphicsCommandList_BeginQuery(list, samples, D3D12_QUERY_TYPE_BINARY_OCCLUSION, 7);
#elif defined(BLACK_QUERY_END)
    ID3D12GraphicsCommandList_EndQuery(list, samples, D3D12_QUERY_TYPE_OCCLUSION, 5);
#elif defined(BLACK_QUERY_INDEX)
    ID3D12GraphicsCommandList_EndQuery(list, ticks, D3D12_QUERY_TYPE_TIMESTAMP, 64);
#else
    ID3D12Resource *dst;
    D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 128, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&dst)))
        return 5;
#ifdef BLACK_QUERY_RESOLVE
    ID3D12GraphicsCommandList_ResolveQueryData(list, samples, D3D12_QUERY_TYPE_OCCLUSION, 1, 3, dst, 8);
#elif defined(BLACK_QUERY_ALIGN)
    ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, D3D12_QUERY_TYPE_TIMESTAMP, 1, 1, dst, 4);
#elif defined(BLACK_QUERY_RANGE)
    ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, D3D12_QUERY_TYPE_TIMESTAMP, 63, 2, dst, 8);
#else
    ID3D12CommandQueue *queue;
    ID3D12Fence *fence;
    ID3D12Resource *local;
    UINT64 hz;
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = type};
    heap.Type = D3D12_HEAP_TYPE_DEFAULT;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &desc, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12CommandQueue_GetTimestampFrequency(queue, &hz)) || !hz ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&local)))
        return 18;
    const D3D12_QUERY_TYPE ts = D3D12_QUERY_TYPE_TIMESTAMP;
#ifdef BLACK_QUERY_ASYNC
    // Double-buffer the results. The first pair must already be readable
    // while the second pair in the same resource is still in flight.
    for (UINT pair = 0; pair < 2; ++pair) {
        UINT slot = 2 * pair;
        ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, slot);
        ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, slot + 1);
        ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, ts, slot, 2, dst, slot * 8);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 27;
        ID3D12CommandList *cmd = (ID3D12CommandList *)list;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
        if (pair) {
            D3D12_RANGE ready = {0, 16}, none = {0, 0};
            UINT64 *ring;
            if (FAILED(ID3D12Resource_Map(dst, 0, &ready, (void **)&ring)) || !ring)
                return 28;
            if (!ring[0] || ring[0] > ring[1])
                return 29;
            ID3D12Resource_Unmap(dst, 0, &none);
        }
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, pair + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, pair + 1, NULL)) ||
            FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
            FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, NULL)))
            return 30;
    }
#endif
    ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, 61);
#ifndef BLACK_QUERY_UNWRITTEN
    ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, 62);
#endif
    ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, 63);
    ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, ts, 61, 3, dst, 8);
    ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, ts, 61, 3, local, 32);
    D3D12_RESOURCE_BARRIER barrier = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {local, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                       D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, dst, 40, local, 32, 24);
    ID3D12GraphicsCommandList_EndQuery(list, ticks, ts, 63);
    ID3D12GraphicsCommandList_ResolveQueryData(list, ticks, ts, 63, 1, dst, 120);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 19;
#ifdef BLACK_QUERY_RELEASED
    ID3D12QueryHeap_Release(ticks);
    if (FAILED(create(dev, timestamp, &ticks)))
        return 20;
#endif
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    D3D12_RANGE range = {0, 128}, none = {0, 0};
    UINT64 previous = 0;
    for (UINT pass = 1; pass <= 3; ++pass) {
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_QUERY_ASYNC
        // Mapping may race completion. Read only after the fence, through
        // the same pointer as a nested Map made after completion.
        UINT64 *early;
        if (FAILED(ID3D12Resource_Map(dst, 0, &range, (void **)&early)) || !early)
            return 24;
#endif
        if (pass == 3 && ID3D12QueryHeap_Release(ticks))
            return 21;
        UINT64 *v;
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, pass + 2)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, pass + 2, NULL)))
            return 22;
#ifdef BLACK_QUERY_ASYNC
        // Check the first mapping before the next Map can refresh it.
        if (early[1] <= previous || early[1] != early[5] || early[3] > early[15])
            return 25;
#endif
        if (FAILED(ID3D12Resource_Map(dst, 0, &range, (void **)&v)))
            return 22;
#ifdef BLACK_QUERY_ASYNC
        if (early != v)
            return 26;
        ID3D12Resource_Unmap(dst, 0, &none);
#endif
#ifdef BLACK_QUERY_ASYNC
        if (!v[0])
            return 31;
#else
        if (v[0])
            return 23;
#endif
        if (v[4] || v[8] || v[14] || v[1] <= previous || v[1] > v[2] || v[2] > v[3] ||
            v[3] > v[15] || v[1] != v[5] || v[2] != v[6] || v[3] != v[7])
            return 23;
        previous = v[15];
        ID3D12Resource_Unmap(dst, 0, &none);
    }
    ID3D12Resource_Release(local);
    ID3D12Resource_Release(dst);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12QueryHeap_Release(samples);
    ID3D12Device_Release(dev);
    return 0x51313243;
#endif
#endif
    return 6;
#else
    ID3D12Pageable *page;
    ID3D12Device *owner;
    ID3D12QueryHeap *other;
    if (ID3D12Device_AddRef(dev) != baseline + 2 || ID3D12Device_Release(dev) != baseline + 1 ||
        ID3D12QueryHeap_SetName(samples, L"Visibility") != S_OK ||
        ID3D12QueryHeap_SetName(samples, NULL) != S_OK ||
        ID3D12QueryHeap_AddRef(samples) != 2 || ID3D12QueryHeap_Release(samples) != 1 ||
        FAILED(ID3D12QueryHeap_QueryInterface(samples, &IID_ID3D12QueryHeap, (void **)&other)) ||
        other != samples || ID3D12QueryHeap_Release(other) != 1 ||
        FAILED(ID3D12QueryHeap_QueryInterface(ticks, &IID_ID3D12Pageable, (void **)&page)) ||
        (void *)page != (void *)ticks || ID3D12Pageable_Release(page) != 1 ||
        FAILED(ID3D12QueryHeap_GetDevice(ticks, &IID_ID3D12Device, (void **)&owner)) ||
        owner != dev || ID3D12Device_Release(owner) != baseline + 1)
        return 7;
    ID3D12Device1 *device1;
    ID3D12Pageable *objects[] = {(ID3D12Pageable *)samples, (ID3D12Pageable *)ticks};
    D3D12_RESIDENCY_PRIORITY priority[] = {D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW};
    if (FAILED(ID3D12Device_QueryInterface(dev, &IID_ID3D12Device1, (void **)&device1)) ||
        ID3D12Device1_SetResidencyPriority(device1, 2, objects, priority) != S_OK ||
        ID3D12Device1_Release(device1) != baseline + 1)
        return 8;
    other = ticks;
    if (ID3D12QueryHeap_QueryInterface(samples, &IID_ID3D12Fence, (void **)&other) != E_NOINTERFACE ||
        other || ID3D12Device_CreateQueryHeap(dev, &timestamp, &IID_ID3D12Heap, (void **)&other) !=
        E_NOINTERFACE || other)
        return 9;
    D3D12_QUERY_HEAP_DESC invalid = occlusion;
    invalid.Count = 0;
    other = ticks;
    if (create(dev, invalid, &other) != E_INVALIDARG || other)
        return 10;
    invalid.Count = 2;
    invalid.NodeMask = 2;
    if (create(dev, invalid, &other) != E_INVALIDARG || other)
        return 11;
    invalid.NodeMask = 0;
    invalid.Type = (D3D12_QUERY_HEAP_TYPE)UINT32_MAX;
    if (create(dev, invalid, &other) != E_INVALIDARG || other)
        return 12;
    invalid.Type = D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS;
    if (create(dev, invalid, &other) != DXGI_ERROR_UNSUPPORTED || other)
        return 13;
    invalid.Type = D3D12_QUERY_HEAP_TYPE_OCCLUSION;
    invalid.Count = UINT32_MAX;
    if (create(dev, invalid, &other) != E_OUTOFMEMORY || other)
        return 14;
    if (ID3D12QueryHeap_Release(samples) || ID3D12QueryHeap_Release(ticks))
        return 15;
    for (UINT i = 0; i < 32; ++i) {
        if (create(dev, timestamp, &ticks) != S_OK || !ticks || ID3D12QueryHeap_Release(ticks))
            return 16;
    }
    if (ID3D12Device_AddRef(dev) != baseline || ID3D12Device_Release(dev) != baseline - 1 ||
        ID3D12Device_Release(dev))
        return 17;
    return 0x51313254;
#endif
}
