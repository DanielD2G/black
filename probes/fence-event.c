// The device sets the events of its fences on its own. Neither registering one
// nor signalling a fence that has one waits for the device, whichever comes
// first, and the results are there as soon as the event is.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { WORDS = 4 << 20, BYTES = WORDS * 4, PASSES = 96, ROUNDS = 6 };

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence;
static HANDLE called;
static UINT64 seen;

static ID3D12Resource *buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *out = NULL;
    return FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                       (void **)&out)) ? NULL : out;
}

static void move(ID3D12GraphicsCommandList *list, ID3D12Resource *r, D3D12_RESOURCE_STATES from,
                 D3D12_RESOURCE_STATES to) {
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, from, to}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static VOID CALLBACK pool_wait(PTP_CALLBACK_INSTANCE instance, void *arg, PTP_WAIT wait, TP_WAIT_RESULT result) {
    (void)instance, (void)arg, (void)wait;
    seen = result == WAIT_OBJECT_0 ? ID3D12Fence_GetCompletedValue(fence) : 0;
    SetEvent(called);
}

// Threads only run beside the queue once the program has a second one.
static DWORD WINAPI rest(void *leave) {
    return WaitForSingleObject(leave, INFINITE);
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandAllocator *pools[2];
    ID3D12GraphicsCommandList *list;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)&pools[i])))
            return 2;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[0], NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 3;
    ID3D12Resource *upload = buffer(D3D12_HEAP_TYPE_UPLOAD, 65536, D3D12_RESOURCE_STATE_GENERIC_READ);
    ID3D12Resource *read = buffer(D3D12_HEAP_TYPE_READBACK, 65536, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12Resource *a = buffer(D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_STATE_COMMON);
    ID3D12Resource *b = buffer(D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_STATE_COMMON);
    HANDLE done = CreateEventA(NULL, FALSE, FALSE, NULL);
    called = CreateEventA(NULL, FALSE, FALSE, NULL);
    PTP_WAIT pool = CreateThreadpoolWait(pool_wait, NULL, NULL);
    HANDLE leave = CreateEventA(NULL, TRUE, FALSE, NULL);
    HANDLE other = leave ? CreateThread(NULL, 0, rest, leave, 0, NULL) : NULL;
    UINT *in, *out;
    if (!upload || !read || !a || !b || !done || !called || !pool || !other ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&in)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&out)))
        return 4;
    for (UINT round = 0; round < ROUNDS; ++round) {
        UINT64 value = round + 1;
        UINT how = round % 3;
        in[0] = 0x51000000u + round;
        if (FAILED(ID3D12CommandAllocator_Reset(pools[round & 1])) ||
            FAILED(ID3D12GraphicsCommandList_Reset(list, pools[round & 1], NULL)))
            return 0x100 + round;
        move(list, a, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, a, 0, upload, 0, 65536);
        move(list, a, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        move(list, b, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
        // Long enough for every call below to come back first.
        for (UINT i = 0; i < PASSES; ++i) {
            ID3D12GraphicsCommandList_CopyBufferRegion(list, b, 0, a, 0, BYTES);
            move(list, a, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
            move(list, b, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            ID3D12Resource *swap = a;
            a = b, b = swap;
        }
        ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, a, 0, 65536);
        move(list, a, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
        move(list, b, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 0x200 + round;
        // Before the signal, after it, and through a wait of the thread pool.
        if (how != 1 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, value, done)))
            return 0x300 + round;
        if (how == 2)
            SetThreadpoolWait(pool, done, NULL);
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, value)))
            return 0x400 + round;
        if (how == 1 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, value, done)))
            return 0x500 + round;
        if (how != 2) {
            // The calls came back while the device still worked.
            if (WaitForSingleObject(done, 0) != WAIT_TIMEOUT)
                return 0xb00 + round;
            // Nothing else runs meanwhile, so only the device can end this.
            if (WaitForSingleObject(done, 20000) != WAIT_OBJECT_0 || ID3D12Fence_GetCompletedValue(fence) < value)
                return 0x600 + round;
        } else {
            if (WaitForSingleObject(called, 0) != WAIT_TIMEOUT)
                return 0xb00 + round;
            if (WaitForSingleObject(called, 20000) != WAIT_OBJECT_0 || seen < value)
                return 0x700 + round;
        }
        if (out[0] != in[0])
            return 0x800 + round;
        // It was set once.
        if (WaitForSingleObject(done, 0) != WAIT_TIMEOUT)
            return 0x900 + round;
        // A value already there sets its event at once.
        if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, value, done)) ||
            WaitForSingleObject(done, 0) != WAIT_OBJECT_0)
            return 0xa00 + round;
    }
    SetEvent(leave);
    return WaitForSingleObject(other, 20000) == WAIT_OBJECT_0 ? 0xfe12e7 : 0xc00;
}
