#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D12_WRITEBUFFERIMMEDIATE_PARAMETER) == 16 &&
               offsetof(D3D12_WRITEBUFFERIMMEDIATE_PARAMETER, Value) == 8 &&
               offsetof(ID3D12GraphicsCommandList4Vtbl, WriteBufferImmediate) == 66 * 8,
               "D3D12 WriteBufferImmediate ABI");

enum { COUNT = 10, WORDS = 32, PLACEMENT = 65536 };
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = WORDS * sizeof(UINT),
    .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
    .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};

static void barrier(ID3D12GraphicsCommandList4 *list, ID3D12Resource *buffer,
                    D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER op = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {buffer, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList4_ResourceBarrier(list, 1, &op);
}

// Keep the whole recording local, with enough packets for parallel conversion.
// Each call must keep its own arguments even though the next one reuses them.
static void singles(ID3D12GraphicsCommandList4 *list, UINT64 gpu, UINT64 cpu, UINT seed) {
    const D3D12_WRITEBUFFERIMMEDIATE_MODE modes[] = {
        D3D12_WRITEBUFFERIMMEDIATE_MODE_DEFAULT, D3D12_WRITEBUFFERIMMEDIATE_MODE_DEFAULT,
        D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT};
    D3D12_WRITEBUFFERIMMEDIATE_PARAMETER param;
    D3D12_WRITEBUFFERIMMEDIATE_MODE mode;
    for (UINT i = 0; i < WORDS; ++i) {
        param.Dest = (i < WORDS / 2 ? gpu : cpu) + 4 * i;
        param.Value = seed + i;
        mode = modes[i % 4];
        ID3D12GraphicsCommandList4_WriteBufferImmediate(list, 1, &param, i % 4 ? &mode : NULL);
        // Poison both inputs before Close, even on the last iteration.
        *(volatile D3D12_WRITEBUFFERIMMEDIATE_PARAMETER *)&param =
            (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){gpu, 0};
        *(volatile D3D12_WRITEBUFFERIMMEDIATE_MODE *)&mode = (D3D12_WRITEBUFFERIMMEDIATE_MODE)3;
    }
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *base;
    ID3D12GraphicsCommandList4 *list;
    ID3D12Fence *fence;
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &desc, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, desc.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, desc.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&base)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    if (FAILED(ID3D12GraphicsCommandList_QueryInterface(base, &IID_ID3D12GraphicsCommandList4, (void **)&list)))
        return 2;
    ID3D12GraphicsCommandList_Release(base);
    const D3D12_RESOURCE_STATES dst = D3D12_RESOURCE_STATE_COPY_DEST;
    const D3D12_RESOURCE_STATES src = D3D12_RESOURCE_STATE_COPY_SOURCE;
    ID3D12Heap *heap;
    ID3D12Resource *local, *read;
    D3D12_HEAP_DESC h = {.SizeInBytes = 2 * PLACEMENT, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
                         .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    const D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_READBACK};
    if (FAILED(ID3D12Device_CreateHeap(dev, &h, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, heap, PLACEMENT, &buffer, dst, NULL,
                                                 &IID_ID3D12Resource, (void **)&local)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, dst, NULL,
                                                    &IID_ID3D12Resource, (void **)&read)))
        return 3;
    ID3D12Heap_Release(heap);
    UINT64 gpu = ID3D12Resource_GetGPUVirtualAddress(local);
    UINT64 cpu = ID3D12Resource_GetGPUVirtualAddress(read);
    if (!gpu || !cpu || gpu == cpu)
        return 4;
    D3D12_WRITEBUFFERIMMEDIATE_PARAMETER params[COUNT];
    for (UINT i = 0; i < COUNT; ++i)
        params[i] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){gpu + 4 + 4 * i, 0x10300000u + i};
    ID3D12GraphicsCommandList4_WriteBufferImmediate(list, COUNT, params, NULL);
    barrier(list, local, dst, src);
    ID3D12GraphicsCommandList4_CopyBufferRegion(list, read, 0, local, 4, 4 * COUNT);
    barrier(list, local, src, dst);

    const D3D12_WRITEBUFFERIMMEDIATE_MODE modes[] = {
        D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN, D3D12_WRITEBUFFERIMMEDIATE_MODE_DEFAULT,
        D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN,
        D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT};
    params[0] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){gpu + 4, 0xaabbccdd};
    params[1] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){gpu + 16, 0x11223344};
    params[2] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){gpu + 16, 0x55667788};
    params[3] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){cpu + 44, 0x12345678};
    params[4] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){cpu + 4 * (WORDS - 1), 0xa0b1c2d3};
    ID3D12GraphicsCommandList4_WriteBufferImmediate(list, 5, params, modes);
    barrier(list, local, dst, src);
    ID3D12GraphicsCommandList4_CopyBufferRegion(list, read, 48, local, 4, 4 * COUNT);
    if (FAILED(ID3D12GraphicsCommandList4_Close(list)))
        return 5;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    const D3D12_RANGE range = {0, 4 * WORDS}, none = {0, 0};
    for (UINT pass = 1; pass <= 6; pass++) {
        const UINT seed = 0x81920000u + pass * WORDS;
        if (pass > 3) {
            if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList4_Reset(list, pool, NULL)))
                return 9;
            singles(list, gpu, cpu, seed);
            barrier(list, local, dst, src);
            ID3D12GraphicsCommandList4_CopyBufferRegion(list, read, 0, local, 0, 4 * (WORDS / 2));
            if (FAILED(ID3D12GraphicsCommandList4_Close(list)))
                return 10;
        }
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, pass)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, pass, NULL)) ||
            ID3D12Fence_GetCompletedValue(fence) != pass)
            return 6;
        UINT *words;
        if (FAILED(ID3D12Resource_Map(read, 0, &range, (void **)&words)))
            return 7;
        if (pass > 3) {
            for (UINT i = 0; i < WORDS; ++i)
                if (words[i] != seed + i)
                    return 0x300 + i;
            ID3D12Resource_Unmap(read, 0, &none);
            continue;
        }
        for (UINT i = 0; i < COUNT; i++) {
            UINT expected = 0x10300000u + i;
            if (words[i] != expected)
                return 0x100 + i;
            if (words[12 + i] != (i == 0 ? 0xaabbccddu : i == 3 ? 0x55667788u : expected))
                return 0x200 + i;
        }
        if (words[11] != 0x12345678 || words[WORDS - 1] != 0xa0b1c2d3)
            return 8;
        ID3D12Resource_Unmap(read, 0, &none);
    }
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(local);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList4_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0x57424931;
}
