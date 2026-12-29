#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>

enum { FRAMES = 64, BUFFERS = 3, FLAGS = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT };

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12DescriptorHeap *heap;
    ID3D12Fence *done;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *first;
    IDXGISwapChain3 *swap;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = BUFFERS};
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc.Count = 1, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = BUFFERS,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD, .Flags = FLAGS};
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) ||
        ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue) ||
        ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool) ||
        ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap) ||
        ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&done) ||
        CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory) ||
        IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc,
                                             NULL, NULL, &first) ||
        IDXGISwapChain1_QueryInterface(first, &IID_IDXGISwapChain3, (void **)&swap))
        return 1;
    HANDLE turn = IDXGISwapChain3_GetFrameLatencyWaitableObject(swap);
    if (!turn || IDXGISwapChain3_SetMaximumFrameLatency(swap, 1))
        return 2;
#ifdef BLACK_TIMES
    LARGE_INTEGER start, middle, end, frequency;
    QueryPerformanceFrequency(&frequency);
#endif
    for (UINT pass = 0; pass < 2; ++pass) {
        ID3D12Resource *back[BUFFERS];
        ID3D12GraphicsCommandList *lists[FRAMES];
        D3D12_CPU_DESCRIPTOR_HANDLE rtv[BUFFERS];
        for (UINT i = 0; i < BUFFERS; ++i) {
            if (IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&back[i]))
                return 3;
            rtv[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
            rtv[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
            ID3D12Device_CreateRenderTargetView(dev, back[i], NULL, rtv[i]);
        }
#ifdef BLACK_TIMES
        QueryPerformanceCounter(&start);
#endif
        for (UINT i = 0; i < FRAMES; ++i) {
            if (!pass && i == FRAMES / 2) {
                if (!CloseHandle(turn) || !(turn = IDXGISwapChain3_GetFrameLatencyWaitableObject(swap)))
                    return 6;
            }
            if (!pass && WaitForSingleObject(turn, 1000) != WAIT_OBJECT_0)
                return 0x100 + i;
            if (!pass && WaitForSingleObject(turn, 0) != WAIT_TIMEOUT)
                return 0x400 + i;
            if (IDXGISwapChain3_GetCurrentBackBufferIndex(swap) != i % BUFFERS)
                return 0x200 + i;
            ID3D12GraphicsCommandList *list;
            if (ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list))
                return 4;
            lists[i] = list;
            UINT at = i % BUFFERS;
            D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                .Transition = {back[at], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                               D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
            const FLOAT color[4] = {pass, i & 1, 0, 1};
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[at], color, 0, NULL);
            barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
            barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
            if (ID3D12GraphicsCommandList_Close(list))
                return 5;
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&lists[i]);
            if (IDXGISwapChain3_Present(swap, 0, 0))
                return 0x300 + i;
        }
        if (ID3D12CommandQueue_Signal(queue, done, pass + 1) || ID3D12Fence_SetEventOnCompletion(done, pass + 1, NULL))
            return 7;
#ifdef BLACK_TIMES
        QueryPerformanceCounter(&end);
        if (!pass)
            middle.QuadPart = end.QuadPart - start.QuadPart;
#endif
        for (UINT i = 0; i < FRAMES; ++i)
            ID3D12GraphicsCommandList_Release(lists[i]);
        for (UINT i = 0; i < BUFFERS; ++i)
            ID3D12Resource_Release(back[i]);
        if (!pass && (IDXGISwapChain3_ResizeBuffers(swap, BUFFERS, 96, 64, desc.Format, FLAGS) ||
                      IDXGISwapChain3_SetMaximumFrameLatency(swap, BUFFERS)))
            return 8;
    }
    UINT count;
    if (IDXGISwapChain3_GetLastPresentCount(swap, &count) || count != 2 * FRAMES)
        return 9;
    for (UINT i = 0; i < BUFFERS; ++i)
        if (WaitForSingleObject(turn, 0) != WAIT_OBJECT_0)
            return 10;
    if (WaitForSingleObject(turn, 0) != WAIT_TIMEOUT || !CloseHandle(turn))
        return 11;
#ifdef BLACK_TIMES
    return (middle.QuadPart * 1000000 / frequency.QuadPart << 32) |
           ((end.QuadPart - start.QuadPart) * 1000000 / frequency.QuadPart);
#else
    return 0x12000000 | count;
#endif
}
