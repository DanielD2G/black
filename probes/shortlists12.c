// Orders many lists of a few commands, one call after another, as engines do
// that split a frame into small tasks. Each list copies one number and the next
// one moves it on, so every list has to run once and in order.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

#define SRC D3D12_RESOURCE_STATE_COPY_SOURCE
#define DST D3D12_RESOURCE_STATE_COPY_DEST
enum { FRAMES = 40, LISTS = 48, WORDS = LISTS + 1 };

static ID3D12Device *dev;

static HRESULT buffer(ID3D12Resource **res, D3D12_HEAP_TYPE type, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES props = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = WORDS * 4, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)res);
}

static void turn(ID3D12GraphicsCommandList *list, ID3D12Resource *res, D3D12_RESOURCE_STATES before,
                 D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *lists[LISTS];
    ID3D12Fence *fence;
    ID3D12Resource *upload, *data[2], *readback;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ)) ||
        FAILED(buffer(&data[0], D3D12_HEAP_TYPE_DEFAULT, SRC)) || FAILED(buffer(&data[1], D3D12_HEAP_TYPE_DEFAULT, DST)) ||
        FAILED(buffer(&readback, D3D12_HEAP_TYPE_READBACK, DST)))
        return 2;
    UINT *in;
    const UINT *out;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&in)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&out)))
        return 3;
    for (UINT i = 0; i < LISTS; ++i)
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                                  (void **)&lists[i])) ||
            FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
            return 4;
    for (UINT frame = 1; frame <= FRAMES; ++frame) {
        if (FAILED(ID3D12CommandAllocator_Reset(pool)))
            return 5;
        in[0] = 0x51000000 | frame;
        // The first list brings a number and each of the others moves it one place.
        for (UINT i = 0; i < LISTS; ++i) {
            ID3D12Resource *from = data[i & 1], *to = data[~i & 1];
            if (FAILED(ID3D12GraphicsCommandList_Reset(lists[i], pool, NULL)))
                return 5;
            if (i)
                ID3D12GraphicsCommandList_CopyBufferRegion(lists[i], to, i * 4, from, (i - 1) * 4, 4);
            else
                ID3D12GraphicsCommandList_CopyBufferRegion(lists[i], to, 0, upload, 0, 4);
            turn(lists[i], from, SRC, DST);
            turn(lists[i], to, DST, SRC);
            if (i + 1 == LISTS)
                ID3D12GraphicsCommandList_CopyBufferRegion(lists[i], readback, 0, to, i * 4, 4);
            if (FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
                return 5;
        }
        for (UINT i = 0; i < LISTS; ++i)
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&lists[i]);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame, NULL)))
            return 6;
        if (out[0] != in[0])
            return 0xbad00000 | frame;
    }
    return 0x510a7000 | LISTS;
}
