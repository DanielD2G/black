#define COBJMACROS
#define INITGUID
#include <d3d12.h>
#include <stdint.h>

// Queues that wait for values nobody has signaled yet. The list that the first
// queue holds is reset and recorded again before it runs.
static ID3D12Device *dev;
static ID3D12GraphicsCommandList *list;
static ID3D12Resource *upload, *read;

static HRESULT buffer(D3D12_HEAP_TYPE type, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 256, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static void run(ID3D12CommandQueue *queue) {
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
}

static UINT64 value(ID3D12Fence *fence) {
    return ID3D12Fence_GetCompletedValue(fence);
}

uint64_t entry(void) {
    ID3D12CommandQueue *first, *second;
    ID3D12CommandAllocator *pools[2];
    ID3D12Fence *start, *middle, *end;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&first)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&second)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pools[0])) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pools[1])) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&start)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&middle)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&end)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST, &read)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[0], NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)))
        return 1;
    volatile UINT *words;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&words)))
        return 2;
    words[0] = 0x51, words[1] = 0x52;
    // The first queue writes words 0 and 2, the second one words 0 and 1.
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, upload, 0, 4);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 8, upload, 0, 4);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12CommandQueue_Wait(first, start, 3)))
        return 3;
    run(first);
    if (FAILED(ID3D12CommandQueue_Signal(first, middle, 1)) || FAILED(ID3D12CommandQueue_Wait(second, middle, 1)))
        return 4;
    if (FAILED(ID3D12GraphicsCommandList_Reset(list, pools[1], NULL)))
        return 5;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, upload, 4, 4);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 4, upload, 4, 4);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 6;
    run(second);
    if (FAILED(ID3D12CommandQueue_Signal(second, end, 1)))
        return 7;
    // A smaller value releases nothing.
    if (FAILED(ID3D12Fence_Signal(start, 2)) || value(middle) || value(end))
        return 8;
    HANDLE done = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!done || FAILED(ID3D12Fence_SetEventOnCompletion(end, 1, done)) || WaitForSingleObject(done, 0) != WAIT_TIMEOUT)
        return 9;
    if (FAILED(ID3D12Fence_Signal(start, 3)) || WaitForSingleObject(done, 20000) != WAIT_OBJECT_0)
        return 10;
    if (value(middle) != 1 || value(end) != 1)
        return 11;
    volatile UINT *result;
    if (FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&result)))
        return 12;
    if (result[0] != 0x52 || result[1] != 0x52 || result[2] != 0x51)
        return 0x100 | result[0];
    if (FAILED(ID3D12CommandAllocator_Reset(pools[0])) || FAILED(ID3D12CommandAllocator_Reset(pools[1])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pools[0], NULL)))
        return 13;
    // A wait remembers that its fence got there, even behind another wait.
    if (FAILED(ID3D12CommandQueue_Wait(first, start, 5)) || FAILED(ID3D12CommandQueue_Wait(first, middle, 4)) ||
        FAILED(ID3D12CommandQueue_Signal(first, end, 2)) || FAILED(ID3D12Fence_Signal(middle, 4)) ||
        FAILED(ID3D12Fence_Signal(middle, 1)) || value(end) != 1)
        return 16;
    if (FAILED(ID3D12Fence_SetEventOnCompletion(end, 2, done)) || FAILED(ID3D12Fence_Signal(start, 5)) ||
        WaitForSingleObject(done, 20000) != WAIT_OBJECT_0 || value(end) != 2)
        return 17;
    // A fence that goes away ends the waits for it.
    if (FAILED(ID3D12Fence_SetEventOnCompletion(middle, 100, done)) || FAILED(ID3D12CommandQueue_Wait(second, middle, 100)) ||
        FAILED(ID3D12CommandQueue_Signal(second, end, 3)) || value(end) != 2 || ID3D12Fence_Release(middle))
        return 18;
    if (WaitForSingleObject(done, 20000) != WAIT_OBJECT_0 || FAILED(ID3D12Fence_SetEventOnCompletion(end, 3, done)) ||
        WaitForSingleObject(done, 20000) != WAIT_OBJECT_0)
        return 19;
    // Releasing a queue drops what it still holds.
    if (FAILED(ID3D12GraphicsCommandList_Close(list)) || FAILED(ID3D12CommandQueue_Wait(first, start, 9)))
        return 14;
    run(first);
    if (ID3D12CommandQueue_Release(first) || FAILED(ID3D12Fence_Signal(start, 9)))
        return 15;
    return 0x51201001;
}
