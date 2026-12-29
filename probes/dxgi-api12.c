#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_6.h>
#include <stdint.h>

uint64_t entry(void) {
    IDXGIFactory7 *factory;
    IDXGIAdapter4 *adapter;
    IDXGIOutput *output;
    IDXGIOutput6 *display;
    if (CreateDXGIFactory2(0, &IID_IDXGIFactory7, (void **)&factory) ||
        IDXGIFactory7_EnumAdapterByGpuPreference(factory, 0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                                &IID_IDXGIAdapter4, (void **)&adapter) ||
        IDXGIAdapter4_EnumOutputs(adapter, 0, &output) ||
        IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput6, (void **)&display))
        return 1;
    DXGI_MODE_DESC1 requested = {.Format = DXGI_FORMAT_B8G8R8A8_UNORM}, result;
    if (IDXGIOutput6_FindClosestMatchingMode1(display, &requested, &result, NULL) ||
        !result.Width || !result.Height || result.Format != requested.Format || result.Stereo)
        return 2;
    DXGI_QUERY_VIDEO_MEMORY_INFO memory;
    if (IDXGIAdapter4_SetVideoMemoryReservation(adapter, 0, 0, 65536) ||
        IDXGIAdapter4_QueryVideoMemoryInfo(adapter, 0, 0, &memory) ||
        memory.CurrentReservation != 65536 || !memory.Budget ||
        IDXGIAdapter4_SetVideoMemoryReservation(adapter, 0, 0, 0))
        return 3;
    DWORD cookie;
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!event || IDXGIFactory7_RegisterAdaptersChangedEvent(factory, event, &cookie) ||
        IDXGIFactory7_UnregisterAdaptersChangedEvent(factory, cookie) ||
        IDXGIAdapter4_RegisterVideoMemoryBudgetChangeNotificationEvent(adapter, event, &cookie))
        return 4;
    IDXGIAdapter4_UnregisterVideoMemoryBudgetChangeNotification(adapter, cookie);
    CloseHandle(event);
    ID3D12Device9 *device;
    ID3D12CommandQueue *queue;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (D3D12CreateDevice((IUnknown *)adapter, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device9, (void **)&device) ||
        ID3D12Device9_CreateCommandQueue1(device, &direct, &IID_ID3D12Device9, &IID_ID3D12CommandQueue,
                                          (void **)&queue))
        return 5;
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 128, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc.Count = 1, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD, .Flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT};
    DXGI_SWAP_CHAIN_FULLSCREEN_DESC windowed = {.Windowed = TRUE};
    WNDCLASSA kind = {.lpfnWndProc = DefWindowProcA, .hInstance = GetModuleHandleA(NULL), .lpszClassName = "dxgi12"};
    if (!RegisterClassA(&kind))
        return 18;
    for (int i = 0; i < 2; ++i) {
        HWND window = CreateWindowExA(0, kind.lpszClassName, "", WS_POPUP | WS_VISIBLE,
                                      32, 24, 256, 192, NULL, NULL, kind.hInstance, NULL);
        RECT rect;
        if (!window)
            return 19;
        IDXGISwapChain1 *base;
        IDXGISwapChain4 *swap;
        IDXGIOutput *parent;
        if (IDXGIFactory7_CreateSwapChainForHwnd(factory, (IUnknown *)queue, window, &desc,
                                                &windowed, NULL, &base) ||
            IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain4, (void **)&swap) ||
            IDXGISwapChain4_GetContainingOutput(swap, &parent) || parent != output)
            return 6;
        BOOL full = TRUE;
        DXGI_SWAP_CHAIN_DESC legacy;
        DXGI_SWAP_CHAIN_FULLSCREEN_DESC mode;
        if (IDXGISwapChain4_GetFullscreenState(swap, &full, NULL) || full ||
            IDXGISwapChain4_SetFullscreenState(swap, TRUE, parent))
            return 13;
        IDXGIOutput_Release(parent);
        parent = NULL;
        if (IDXGISwapChain4_GetFullscreenState(swap, &full, &parent) || !full || parent != output ||
            IDXGISwapChain4_GetFullscreenDesc(swap, &mode) || mode.Windowed ||
            IDXGISwapChain4_GetDesc(swap, &legacy) || legacy.Windowed || legacy.BufferUsage != desc.BufferUsage ||
            legacy.SwapEffect != desc.SwapEffect || legacy.Flags != desc.Flags || legacy.BufferCount != 2 ||
            IDXGISwapChain4_SetFullscreenState(swap, FALSE, parent) != DXGI_ERROR_INVALID_CALL)
            return 14;
        IDXGIOutput_Release(parent);
        if (IDXGISwapChain4_SetFullscreenState(swap, TRUE, NULL) ||
            IDXGISwapChain4_ResizeBuffers(swap, 0, 0, 0, DXGI_FORMAT_UNKNOWN, desc.Flags) ||
            IDXGISwapChain4_GetDesc(swap, &legacy) || legacy.BufferDesc.Width != 128 || legacy.BufferDesc.Height != 64 ||
            !GetWindowRect(window, &rect) || rect.left || rect.top || rect.right != 128 || rect.bottom != 64)
            return 20;
        if (IDXGISwapChain4_SetFullscreenState(swap, FALSE, NULL) ||
            IDXGISwapChain4_GetFullscreenState(swap, &full, &parent) || full || parent ||
            IDXGISwapChain4_GetDesc(swap, &legacy) || !legacy.Windowed)
            return 15;
        if (IDXGISwapChain4_ResizeBuffers(swap, 0, 0, 0, DXGI_FORMAT_UNKNOWN, desc.Flags) ||
            IDXGISwapChain4_GetDesc(swap, &legacy) || legacy.BufferDesc.Width != 256 || legacy.BufferDesc.Height != 192 ||
            !GetWindowRect(window, &rect) || rect.left != 32 || rect.top != 24 || rect.right != 288 || rect.bottom != 216)
            return 21;
        RECT dirty = {0, 0, 32, 32};
        DXGI_PRESENT_PARAMETERS area = {.DirtyRectsCount = 1, .pDirtyRects = &dirty};
        if (IDXGISwapChain4_Present1(swap, 0, 0, &area))
            return 16;
        IDXGISwapChain1_Release(base);
        UINT latency;
        HANDLE wait = IDXGISwapChain4_GetFrameLatencyWaitableObject(swap);
        if (!wait || IDXGISwapChain4_SetMaximumFrameLatency(swap, 2) ||
            IDXGISwapChain4_GetMaximumFrameLatency(swap, &latency) || latency != 2 ||
            WaitForSingleObject(wait, 0) || WaitForSingleObject(wait, 0) ||
            WaitForSingleObject(wait, 0) != WAIT_TIMEOUT)
            return 7;
        CloseHandle(wait);
        ID3D12Resource2 *resource;
        if (IDXGISwapChain4_GetBuffer(swap, 0, &IID_ID3D12Resource2, (void **)&resource) ||
            IDXGISwapChain4_ResizeBuffers(swap, 0, 128, 64, DXGI_FORMAT_UNKNOWN, desc.Flags) != DXGI_ERROR_INVALID_CALL)
            return 8;
        D3D12_RESOURCE_DESC1 info = ID3D12Resource2_GetDesc1(resource);
        if (info.Width != 256 || info.Height != 192 || info.Format != desc.Format)
            return 9;
        ID3D12Resource2_Release(resource);
        const UINT masks[2] = {1, 1};
        IUnknown *queues[2] = {(IUnknown *)queue, (IUnknown *)queue};
        if (IDXGISwapChain4_ResizeBuffers1(swap, 2, 128, 64, desc.Format, desc.Flags, masks, queues) ||
            !DestroyWindow(window) || IDXGISwapChain4_SetFullscreenState(swap, TRUE, NULL) != DXGI_ERROR_INVALID_CALL ||
            IDXGISwapChain4_GetFullscreenState(swap, &full, NULL) || full || IDXGISwapChain4_Release(swap))
            return 10;
    }
    LARGE_INTEGER version = {.QuadPart = -1};
    if (IDXGIAdapter4_CheckInterfaceSupport(adapter, &IID_IDXGIDevice, &version) || version.HighPart ||
        IDXGIAdapter4_CheckInterfaceSupport(adapter, &IID_IDXGIDevice, NULL) ||
        IDXGIAdapter4_CheckInterfaceSupport(adapter, &IID_ID3D12Device, &version) != DXGI_ERROR_UNSUPPORTED)
        return 17;
    if (ID3D12CommandQueue_Release(queue) || ID3D12Device9_Release(device))
        return 11;
    IDXGIOutput6_Release(display);
    IDXGIOutput_Release(output);
    IDXGIAdapter4_Release(adapter);
    return IDXGIFactory7_Release(factory) ? 12 : 42;
}
