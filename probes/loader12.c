// What a loading screen asks of Direct3D 12: one thread creates resources, asks about them, fills them and
// releases them, while the others are busy with short calls of their own.
#include "resourcecases12.h"

#ifdef BLACK_TIMES
enum { ROUNDS = 4000 };
#else
enum { ROUNDS = 256 };
#endif
enum { OTHERS = 6, SLOTS = 8, SIDE = 64 };

static volatile LONG over, calls;

static DWORD WINAPI other(void *arg) {
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    DWORD flags;
    LONG n = 0;
    (void)arg;
    for (; event && !over; ++n) {
        if (!GetHandleInformation(event, &flags))
            return 1;
        // What the thread does with the answer.
        for (volatile int i = 0; i < 2000; ++i)
            ;
    }
    InterlockedExchangeAdd(&calls, n);
    return !event;
}

static int same(const D3D12_RESOURCE_DESC *a, const D3D12_RESOURCE_DESC *b) {
    return a->Dimension == b->Dimension && a->Width == b->Width && a->Height == b->Height &&
        a->DepthOrArraySize == b->DepthOrArraySize && a->MipLevels == b->MipLevels && a->Format == b->Format &&
        a->Layout == b->Layout && a->Flags == b->Flags && a->Alignment == PAGE;
}

// The questions of an engine that wraps what it was given.
static int ask(ID3D12Resource *r, const D3D12_RESOURCE_DESC *desc, D3D12_HEAP_TYPE type, D3D12_HEAP_FLAGS flags) {
    ID3D12Resource1 *again;
    ID3D12Device *owner;
    D3D12_HEAP_PROPERTIES props;
    D3D12_HEAP_FLAGS got;
    D3D12_RESOURCE_DESC d = ID3D12Resource_GetDesc(r);
    if (!same(&d, desc)) return 1;
    if (FAILED(ID3D12Resource_GetHeapProperties(r, &props, &got)) || props.Type != type ||
        props.CreationNodeMask != 1 || got != flags) return 2;
    if (FAILED(ID3D12Resource_QueryInterface(r, &IID_ID3D12Resource1, (void **)&again)) ||
        (void *)again != (void *)r) return 3;
    if (ID3D12Resource_AddRef(r) != 3 || ID3D12Resource1_Release(again) != 2 || ID3D12Resource_Release(r) != 1) return 4;
    if (FAILED(ID3D12Resource_GetDevice(r, &IID_ID3D12Device, (void **)&owner)) || owner != device) return 5;
    return ID3D12Device_Release(owner) ? 0 : 6;
}

UINT64 entry(void) {
    const D3D12_HEAP_DESC block = {.SizeInBytes = 2 * SLOTS * PAGE, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
    ID3D12Heap *heaps[2];
    ID3D12CommandAllocator *pools[2];
    ID3D12Resource *kept[2][SLOTS] = {{0}}, *fills[2][SLOTS] = {{0}}, *back;
    ID3D12Fence *ours;
    HANDLE threads[OTHERS];
    LARGE_INTEGER begin, end, second;
    volatile UINT *read;
    if (!start() || FAILED(ID3D12GraphicsCommandList_Close(list)) || !staging(D3D12_HEAP_TYPE_READBACK, 1, &back) ||
        FAILED(ID3D12Resource_Map(back, 0, NULL, (void **)&read)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&ours))) return 1;
    for (UINT i = 0; i < 2; ++i) {
        D3D12_HEAP_DESC d = block;
        d.Flags = i ? D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
        if (FAILED(ID3D12Device_CreateHeap(device, &d, &IID_ID3D12Heap, (void **)&heaps[i])) ||
            FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pools[i]))) return 2;
    }
    for (UINT i = 0; i < OTHERS; ++i)
        if (!(threads[i] = CreateThread(NULL, 0, other, NULL, 0, NULL))) return 3;
    QueryPerformanceCounter(&begin);
    UINT made = 0, rc;
    for (UINT round = 0; round < ROUNDS / SLOTS; ++round) {
        const UINT now = round % 2;
        // The submission before the last one is over, so its memory can go.
        if (round > 1 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, round - 1, NULL))) return 4;
        if (round > 1 && read[now] != 0x10ad0000 + (round - 2) * SLOTS) return 5;
        for (UINT i = 0; i < SLOTS; ++i) {
            if (kept[now][i] && ID3D12Resource_Release(kept[now][i])) return 6;
            if (fills[now][i] && ID3D12Resource_Release(fills[now][i])) return 7;
            kept[now][i] = fills[now][i] = NULL;
        }
        if (FAILED(ID3D12CommandAllocator_Reset(pools[now])) ||
            FAILED(ID3D12GraphicsCommandList_Reset(list, pools[now], NULL))) return 8;
        for (UINT i = 0; i < SLOTS; ++i, ++made) {
            const D3D12_RESOURCE_DESC *desc = i % 2 ? &image : &buffer;
            const UINT64 at = (now * SLOTS + i) * PAGE;
            if (FAILED(ID3D12Device_CreatePlacedResource(device, heaps[i % 2], at, desc, D3D12_RESOURCE_STATE_COPY_DEST,
                    NULL, &IID_ID3D12Resource, (void **)&kept[now][i]))) return 9;
            if ((rc = ask(kept[now][i], desc, D3D12_HEAP_TYPE_DEFAULT, i % 2 ?
                    D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS))) return 0x100 + rc;
            if (i % 4 == 0) {
                UINT *write;
                if (!staging(D3D12_HEAP_TYPE_UPLOAD, 1, &fills[now][i])) return 10;
                if ((rc = ask(fills[now][i], &buffer, D3D12_HEAP_TYPE_UPLOAD, 0))) return 0x200 + rc;
                if (FAILED(ID3D12Resource_Map(fills[now][i], 0, NULL, (void **)&write)) || !write) return 11;
                write[0] = 0x10ad0000 + made;
                ID3D12Resource_Unmap(fills[now][i], 0, NULL);
                ID3D12GraphicsCommandList_CopyResource(list, kept[now][i], fills[now][i]);
            }
            if (FAILED(ID3D12Fence_Signal(ours, made + 1)) || ID3D12Fence_GetCompletedValue(ours) != made + 1) return 12;
        }
        transition(kept[now][0], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, back, now * sizeof(UINT), kept[now][0], 0, sizeof(UINT));
        ID3D12CommandList *cmd = (ID3D12CommandList *)list;
        if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 13;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, round + 1))) return 14;
    }
    QueryPerformanceCounter(&end);
    over = 1;
    for (UINT i = 0; i < OTHERS; ++i)
        if (WaitForSingleObject(threads[i], 60000) != WAIT_OBJECT_0) return 16;
    if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, ROUNDS / SLOTS, NULL))) return 15;
    for (UINT i = 0; i < 2 * SLOTS; ++i) {
        if (kept[i / SLOTS][i % SLOTS] && ID3D12Resource_Release(kept[i / SLOTS][i % SLOTS])) return 17;
        if (fills[i / SLOTS][i % SLOTS] && ID3D12Resource_Release(fills[i / SLOTS][i % SLOTS])) return 18;
    }
    if (ID3D12Heap_Release(heaps[0]) || ID3D12Heap_Release(heaps[1]) || ID3D12CommandAllocator_Release(pools[0]) ||
        ID3D12CommandAllocator_Release(pools[1]) || ID3D12Resource_Release(back) || ID3D12Fence_Release(ours)) return 19;
    const UINT result = finish(0x10ad0000 + made);
#ifdef BLACK_TIMES
    QueryPerformanceFrequency(&second);
    // Calls of the others per second, and nanoseconds for each resource.
    const UINT64 ticks = (UINT64)(end.QuadPart - begin.QuadPart);
    return result == 99 ? 99 : (UINT64)calls * (UINT64)second.QuadPart / ticks << 32 | ticks * 1000000000 / (UINT64)second.QuadPart / made;
#else
    (void)begin, (void)end, (void)second;
    return result;
#endif
}
