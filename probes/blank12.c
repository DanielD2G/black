#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *first;
    IDXGISwapChain3 *swap;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc.Count = 1, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 3,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) ||
        ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue) ||
        CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory) ||
        IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc,
                                             NULL, NULL, &first) ||
        IDXGISwapChain1_QueryInterface(first, &IID_IDXGISwapChain3, (void **)&swap))
        return 1;
    ID3D12Fence *fence;
    if (ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence))
        return 6;
    for (UINT i = 0; i < 3; i++) {
        if (i == 1 && ID3D12CommandQueue_Wait(queue, fence, 1))
            return 7;
        if (IDXGISwapChain3_Present(swap, 0, DXGI_PRESENT_TEST) ||
            IDXGISwapChain3_GetCurrentBackBufferIndex(swap) != i)
            return 2;
        HRESULT hr = IDXGISwapChain3_Present(swap, 0, 0);
        if (hr)
            return (UINT)hr;
        if (i == 1 && ID3D12Fence_Signal(fence, 1))
            return 8;
    }
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *back;
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (IDXGISwapChain3_GetCurrentBackBufferIndex(swap) ||
        IDXGISwapChain3_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back) ||
        ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool) ||
        ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list) ||
        ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap))
        return 3;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, rtv);
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {back, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                       D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    const FLOAT green[4] = {0, 1, 0, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, green, 0, NULL);
#ifndef LEFT_OPEN
    barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
    barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
#endif
    if (ID3D12GraphicsCommandList_Close(list))
        return 4;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&list);
    UINT count;
    if (IDXGISwapChain3_Present(swap, 0, 0) || IDXGISwapChain3_GetLastPresentCount(swap, &count) || count != 4)
        return 5;
    if (ID3D12CommandQueue_Signal(queue, fence, 2) || ID3D12Fence_SetEventOnCompletion(fence, 2, NULL))
        return 9;
    ID3D12Fence_Release(fence);
    ID3D12Resource_Release(back);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    IDXGISwapChain3_Release(swap);
    IDXGISwapChain1_Release(first);
    IDXGIFactory2_Release(factory);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xb1a00004;
}
