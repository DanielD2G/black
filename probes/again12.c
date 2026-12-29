// A program can leave the back buffer ready to show, and draw on it again
// before it presents it. What the first list drew has to stay below.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>

enum { FRAMES = 4 };

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *first;
    IDXGISwapChain3 *swap;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *heap;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc.Count = 1, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 3,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) ||
        ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue) ||
        CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory) ||
        IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc,
                                             NULL, NULL, &first) ||
        IDXGISwapChain1_QueryInterface(first, &IID_IDXGISwapChain3, (void **)&swap) ||
        ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence) ||
        ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap))
        return 1;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12CommandAllocator *pools[2];
    ID3D12GraphicsCommandList *lists[2];
    for (UINT i = 0; i < 2; i++)
        if (ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pools[i]) ||
            ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[i], NULL,
                                           &IID_ID3D12GraphicsCommandList, (void **)&lists[i]) ||
            ID3D12GraphicsCommandList_Close(lists[i]))
            return 2;
    const FLOAT colors[2][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}};
    for (UINT frame = 0; frame < FRAMES; frame++) {
        ID3D12Resource *back;
        if (IDXGISwapChain3_GetBuffer(swap, IDXGISwapChain3_GetCurrentBackBufferIndex(swap),
                                      &IID_ID3D12Resource, (void **)&back))
            return 3;
        ID3D12Device_CreateRenderTargetView(dev, back, NULL, rtv);
        for (UINT i = 0; i < 2; i++) {
            // The second list only covers the right half.
            const D3D12_RECT half = {32, 0, 64, 64};
            D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                .Transition = {back, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                               D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
            if (ID3D12CommandAllocator_Reset(pools[i]) || ID3D12GraphicsCommandList_Reset(lists[i], pools[i], NULL))
                return 4;
            ID3D12GraphicsCommandList_ResourceBarrier(lists[i], 1, &barrier);
            ID3D12GraphicsCommandList_ClearRenderTargetView(lists[i], rtv, colors[i], i, i ? &half : NULL);
            barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
            barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
            ID3D12GraphicsCommandList_ResourceBarrier(lists[i], 1, &barrier);
            if (ID3D12GraphicsCommandList_Close(lists[i]))
                return 5;
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&lists[i]);
            // The device can finish the first list by itself.
            if (!i && frame % 2 && (ID3D12CommandQueue_Signal(queue, fence, frame * 2 + 1) ||
                                    ID3D12Fence_SetEventOnCompletion(fence, frame * 2 + 1, NULL)))
                return 6;
        }
        UINT count;
        if (IDXGISwapChain3_Present(swap, 0, 0) || IDXGISwapChain3_GetLastPresentCount(swap, &count) ||
            count != frame + 1)
            return 7;
        if (ID3D12CommandQueue_Signal(queue, fence, frame * 2 + 2) ||
            ID3D12Fence_SetEventOnCompletion(fence, frame * 2 + 2, NULL))
            return 8;
        ID3D12Resource_Release(back);
    }
    for (UINT i = 0; i < 2; i++) {
        ID3D12GraphicsCommandList_Release(lists[i]);
        ID3D12CommandAllocator_Release(pools[i]);
    }
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Fence_Release(fence);
    IDXGISwapChain3_Release(swap);
    IDXGISwapChain1_Release(first);
    IDXGIFactory2_Release(factory);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xa9a10004;
}
