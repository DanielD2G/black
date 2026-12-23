#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <xinput.h>
#include <stdint.h>

static const struct { WORD buttons; SHORT x, y; } expected[] = {
#include "expected.h"
};

static int matches(XINPUT_GAMEPAD pad, unsigned index) {
    return index < sizeof(expected) / sizeof(*expected) &&
           pad.wButtons == expected[index].buttons &&
           pad.sThumbLX == expected[index].x && pad.sThumbLY == expected[index].y;
}

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const DXGI_SWAP_CHAIN_DESC1 desc = {
        .Width = 320, .Height = 180, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
        .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                   &desc, NULL, NULL, &swap)))
        return 1;

    ID3D12Fence *fence;
    ID3D12DescriptorHeap *heap;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12Resource *targets[2];
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    if (FAILED(ID3D12Device_CreateFence(device, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator,
                                                   (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, allocator, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 2;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[2];
    for (unsigned i = 0; i < 2; ++i) {
        if (FAILED(IDXGISwapChain1_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&targets[i])))
            return 3;
        rtv[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
        rtv[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(device, views.Type);
        ID3D12Device_CreateRenderTargetView(device, targets[i], NULL, rtv[i]);
    }
    unsigned seen = 0;
    for (unsigned frame = 0; ; ++frame) {
        if (frame) {
            XINPUT_STATE state;
            if (XInputGetState(0, &state) != ERROR_SUCCESS)
                return 4;
            if (matches(state.Gamepad, seen)) {
                if (++seen == sizeof(expected) / sizeof(*expected))
                    OutputDebugStringA("bench pad verified");
            } else if (!seen || !matches(state.Gamepad, seen - 1)) {
                return 5;
            }
            if (FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, NULL)))
                return 6;
            Sleep(10);
        }
        unsigned n = frame % 2;
        D3D12_RESOURCE_BARRIER barrier = {
            .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            .Transition = {targets[n], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                           D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        const float color[] = {(seen & 1) ? 1.f : 0.f, 0.25f, 0.5f, 1.f};
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[n], color, 0, NULL);
        barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
        barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 7;
        ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)) ||
            FAILED(IDXGISwapChain1_Present(swap, 1, 0)) ||
            (ID3D12Fence_GetCompletedValue(fence) < frame + 1 &&
             FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 1, NULL))))
            return 8;
    }
}
