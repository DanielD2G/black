#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

// The two fences are independent until a queue signal names the CPU fence.
uint64_t entry(void) {
    ID3D12Device3 *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *gpu, *cpu;
    ID3D12Resource *src, *dst;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_HEAP_PROPERTIES upload = {.Type = D3D12_HEAP_TYPE_UPLOAD}, host = {.Type = D3D12_HEAP_TYPE_READBACK};
    enum { N = 16384 };
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 4 * N, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc.Count = 1, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device3, (void **)&dev) ||
        ID3D12Device3_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue) ||
        ID3D12Device3_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool) ||
        ID3D12Device3_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list) ||
        ID3D12Device3_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&gpu) ||
        ID3D12Device3_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&cpu) ||
        ID3D12Device3_CreateCommittedResource(dev, &upload, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                             NULL, &IID_ID3D12Resource, (void **)&src) ||
        ID3D12Device3_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                             NULL, &IID_ID3D12Resource, (void **)&dst))
        return 1;
    UINT *in, *out;
    if (ID3D12Resource_Map(src, 0, NULL, (void **)&in))
        return 2;
    for (UINT i = 0; i < N; ++i) {
        in[i] = 0x12340000 + i;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, dst, 4 * i, src, 4 * (N - 1 - i), 4);
    }
    ID3D12Resource_Unmap(src, 0, NULL);
    if (ID3D12GraphicsCommandList_Close(list))
        return 3;
    ID3D12Pageable *object = (ID3D12Pageable *)src;
    UINT early = 0;
#ifdef BLACK_TIMES
    LARGE_INTEGER begin, signalled, end, frequency;
    UINT64 calls = 0, total = 0;
    QueryPerformanceFrequency(&frequency);
#endif
    for (UINT i = 1; i <= 4; ++i) {
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
        if (ID3D12CommandQueue_Signal(queue, gpu, i))
            return 4;
#ifdef BLACK_TIMES
        QueryPerformanceCounter(&begin);
#endif
        if (ID3D12Fence_Signal(cpu, 3 * i))
            return 9;
#ifdef BLACK_TIMES
        QueryPerformanceCounter(&signalled);
#endif
        if (ID3D12Fence_GetCompletedValue(cpu) != 3 * i)
            return 10;
        early += ID3D12Fence_GetCompletedValue(gpu) < i;
        if (ID3D12Device3_MakeResident(dev, 1, &object) ||
            ID3D12Device3_EnqueueMakeResident(dev, 0, 1, &object, cpu, 3 * i + 1) ||
            ID3D12Fence_GetCompletedValue(cpu) != 3 * i + 1 ||
            ID3D12CommandQueue_Wait(queue, gpu, i) ||
            ID3D12CommandQueue_Signal(queue, cpu, 3 * i + 2) ||
            ID3D12Fence_SetEventOnCompletion(cpu, 3 * i + 2, NULL) ||
            ID3D12Fence_GetCompletedValue(gpu) != i || ID3D12Fence_GetCompletedValue(cpu) != 3 * i + 2)
            return 5;
#ifdef BLACK_TIMES
        QueryPerformanceCounter(&end);
        calls += signalled.QuadPart - begin.QuadPart;
        total += end.QuadPart - begin.QuadPart;
#endif
    }
    if (ID3D12Resource_Map(dst, 0, NULL, (void **)&out))
        return 6;
    for (UINT i = 0; i < N; ++i)
        if (out[i] != 0x12340000 + N - 1 - i)
            return 7;
    ID3D12Resource_Unmap(dst, 0, NULL);
    ID3D12Resource_Release(dst);
    ID3D12Resource_Release(src);
    ID3D12Fence_Release(cpu);
    ID3D12Fence_Release(gpu);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device3_Release(dev);
#ifdef BLACK_TIMES
    return (UINT64)early << 60 | (calls * 1000000 / frequency.QuadPart << 30) |
           (total * 1000000 / frequency.QuadPart);
#else
    return early ? 0x12000004 : 8;
#endif
}
