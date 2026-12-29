#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { WIDTH = 97, HEIGHT = 53, OFFSET = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT };
static const D3D12_RESOURCE_DESC target_desc = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    .Width = WIDTH,
    .Height = HEIGHT,
    .DepthOrArraySize = 1,
    .MipLevels = 1,
    .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
    .SampleDesc = {1, 0},
    .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
};
static const D3D12_HEAP_PROPERTIES local = {
    .Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES host = {
    .Type = D3D12_HEAP_TYPE_READBACK, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES writer = {
    .Type = D3D12_HEAP_TYPE_UPLOAD, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_COMMAND_QUEUE_DESC queue_desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_DESCRIPTOR_HEAP_DESC heap_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                                     .NumDescriptors = 2};

static inline uint32_t pattern(unsigned x, unsigned y) {
    return 0xff000000u | (x << 16) | (y << 8) | (x ^ y);
}

static inline void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *resource,
                              D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *target, *readback, *upload;
    ID3D12Fence *fence;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)))
        return 1;
    if (FAILED(ID3D12Device_CreateCommandQueue(device, &queue_desc, &IID_ID3D12CommandQueue,
                                               (void **)&queue)))
        return 2;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   &IID_ID3D12CommandAllocator, (void **)&allocator)))
        return 3;
    if (FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator,
                                              NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 4;
    if (FAILED(ID3D12Device_CreateFence(device, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence,
                                        (void **)&fence)))
        return 5;
#ifdef BLACK_MULTI_LIST
    ID3D12CommandQueue *second;
    if (FAILED(ID3D12Device_CreateCommandQueue(device, &queue_desc, &IID_ID3D12CommandQueue, (void **)&second)) ||
        second == queue || ID3D12CommandQueue_GetDesc(second).Type != queue_desc.Type ||
        ID3D12CommandQueue_AddRef(second) != 2 || ID3D12CommandQueue_Release(second) != 1) return 32;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *copy;
    ID3D12Fence *other;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        pool == allocator || SUCCEEDED(ID3D12CommandAllocator_Reset(allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool,
                                              NULL, &IID_ID3D12GraphicsCommandList, (void **)&copy)) ||
        copy == list || ID3D12GraphicsCommandList_AddRef(copy) != 2 || ID3D12GraphicsCommandList_Release(copy) != 1)
        return 21;
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!event || FAILED(ID3D12Device_CreateFence(device, 20, 0, &IID_ID3D12Fence, (void **)&other)) ||
        ID3D12Fence_GetCompletedValue(other) != 20 || ID3D12Fence_GetCompletedValue(fence) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(other, 21, event)) ||
        WaitForSingleObject(event, 0) != WAIT_TIMEOUT || FAILED(ID3D12Fence_Signal(other, 21)) ||
        WaitForSingleObject(event, 0) != WAIT_OBJECT_0 || ID3D12Fence_GetCompletedValue(fence)) return 22;
#else
    ID3D12GraphicsCommandList *copy = list;
#endif
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &heap_desc, &IID_ID3D12DescriptorHeap,
                                                 (void **)&heap)))
        return 6;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &local, D3D12_HEAP_FLAG_NONE, &target_desc,
                                                    D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                    &IID_ID3D12Resource, (void **)&target)))
        return 7;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    rtv.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);

    UINT rows;
    UINT64 row_size, total;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout;
    ID3D12Device_GetCopyableFootprints(device, &target_desc, 0, 1, 0, &layout, &rows, &row_size,
                                       &total);
    if (rows != HEIGHT || row_size != WIDTH * 4 || layout.Offset || layout.Footprint.RowPitch != 512 ||
        total < (HEIGHT - 1) * 512 + WIDTH * 4 || total > HEIGHT * 512)
        return 8;
    D3D12_RESOURCE_DESC buffer = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = OFFSET + total,
        .Height = 1,
        .DepthOrArraySize = 1,
        .MipLevels = 1,
        .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    };
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &host, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&readback)))
        return 9;
    layout.Offset = OFFSET;
    D3D12_TEXTURE_COPY_LOCATION src = {
        .pResource = target, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, .SubresourceIndex = 0};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback,
                                       .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                       .PlacedFootprint = layout};
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT input = layout;
    input.Offset = 2 * OFFSET;
    input.Footprint.RowPitch += D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
    buffer.Width = input.Offset + (HEIGHT - 1) * input.Footprint.RowPitch + row_size;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)))
        return 15;
#ifdef BLACK_MULTI_LIST
    ID3D12Resource *first = upload, *alias;
    ID3D12Device *owner;
    buffer.Alignment = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                     NULL, &IID_ID3D12Resource, (void **)&upload))) return 27;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(upload);
    ULONG baseline = ID3D12Device_AddRef(device);
    if (baseline < 2 || ID3D12Device_Release(device) != baseline - 1) return 32;
    if (actual.Width != buffer.Width || actual.Alignment != buffer.Alignment ||
        FAILED(ID3D12Resource_QueryInterface(upload, &IID_ID3D12Resource, (void **)&alias)) ||
        alias != upload || ID3D12Resource_Release(alias) != 1 ||
        FAILED(ID3D12Resource_GetDevice(upload, &IID_ID3D12Device, (void **)&owner)) ||
        owner != device || ID3D12Device_Release(owner) != baseline - 1) return 28;
    uint32_t *firstData, *secondData, *again;
    if (FAILED(ID3D12Resource_Map(first, 0, NULL, (void **)&firstData)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&secondData)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&again)) ||
        secondData != again || firstData == secondData ||
        ID3D12Resource_GetGPUVirtualAddress(first) == ID3D12Resource_GetGPUVirtualAddress(upload)) return 29;
    *firstData = 0x7ad3;
    *secondData = 1;
    if (*firstData != 0x7ad3 || *again != 1) return 30;
    ID3D12Resource_Unmap(upload, 0, NULL);
    ID3D12Resource_Unmap(upload, 0, NULL);
    ID3D12Resource_Unmap(first, 0, NULL);
    if (ID3D12Resource_Release(first) != 0) return 31;
#endif
    D3D12_TEXTURE_COPY_LOCATION pixels = {.pResource = upload,
                                          .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                          .PlacedFootprint = input};
    const FLOAT colors[][4] = {{1, 0, 0, 1}, {0, 1, 1, 1}};
    const uint32_t expected[] = {0xff0000ff, 0xffffff00};
    uint32_t verified = 0;
    for (unsigned i = 0; i < 3; ++i) {
        if (i) {
            if (FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, NULL)))
                return 10;
#ifdef BLACK_MULTI_LIST
            if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(copy, pool, NULL))) return 23;
#endif
            transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE,
                       i == 2 ? D3D12_RESOURCE_STATE_COPY_DEST : D3D12_RESOURCE_STATE_RENDER_TARGET);
        }
        if (i == 2) {
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &src, 0, 0, 0, &pixels, NULL);
            transition(list, target, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        } else {
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, colors[i], 0, NULL);
            transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        }
        ID3D12GraphicsCommandList_CopyTextureRegion(copy, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_MULTI_LIST
        if (FAILED(ID3D12GraphicsCommandList_Close(copy))) return 24;
#endif
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 11;
        void *mapped;
        if (i == 2) {
            const D3D12_RANGE no_reads = {0, 0};
            if (FAILED(ID3D12Resource_Map(upload, 0, &no_reads, &mapped)))
                return 16;
            for (unsigned y = 0; y < HEIGHT; ++y) {
                BYTE *pixel = (BYTE *)mapped + input.Offset + y * input.Footprint.RowPitch;
                uint32_t *row = (uint32_t *)pixel;
                for (unsigned x = 0; x < WIDTH; ++x)
                    row[x] = pattern(x, y);
            }
            const D3D12_RANGE written = {input.Offset, buffer.Width};
            ID3D12Resource_Unmap(upload, 0, &written);
        }
        ID3D12CommandList *commands[] = {(ID3D12CommandList *)list, (ID3D12CommandList *)copy};
        ID3D12CommandQueue_ExecuteCommandLists(queue, list == copy ? 1 : 2, commands);
#ifdef BLACK_MULTI_LIST
        if (FAILED(ID3D12Fence_SetEventOnCompletion(other, 22 + i, event)) ||
            FAILED(ID3D12CommandQueue_Signal(queue, other, 22 + i)) ||
            FAILED(ID3D12CommandQueue_Wait(second, other, 22 + i)) ||
            // Neither the signal nor the wait stops this thread until the device is done.
            WaitForSingleObject(event, 4000) != WAIT_OBJECT_0 ||
            ID3D12Fence_GetCompletedValue(other) != 22 + i ||
            ID3D12Fence_GetCompletedValue(fence) != i) return 25;
#endif
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, i + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, i + 1, NULL)) ||
            ID3D12Fence_GetCompletedValue(fence) != i + 1)
            return 12;
        D3D12_RANGE range = {OFFSET, OFFSET + total};
        if (FAILED(ID3D12Resource_Map(readback, 0, &range, &mapped)))
            return 13;
        for (unsigned y = 0; y < HEIGHT; ++y) {
            const BYTE *pixel = (const BYTE *)mapped + layout.Offset + y * layout.Footprint.RowPitch;
            const uint32_t *row = (const uint32_t *)pixel;
            for (unsigned x = 0; x < WIDTH; ++x) {
                if (row[x] != (i == 2 ? pattern(x, y) : expected[i]))
                    return 14;
                ++verified;
            }
        }
        const D3D12_RANGE unchanged = {0, 0};
        ID3D12Resource_Unmap(readback, 0, &unchanged);
    }
#ifdef BLACK_MULTI_LIST
    if (ID3D12CommandQueue_Release(second) || ID3D12GraphicsCommandList_Release(copy) || ID3D12CommandAllocator_Release(pool) ||
        ID3D12Fence_Release(other) || !CloseHandle(event)) return 26;
#endif
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(target);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(device);
    return verified;
}
