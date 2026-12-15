#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>

__declspec(dllimport) int SDL_SetHint(const char *, const char *);
__declspec(dllimport) int SDL_Init(unsigned);
__declspec(dllimport) int SDL_NumJoysticks(void);
__declspec(dllimport) int SDL_PollEvent(void *);
__declspec(dllimport) void SDL_GameControllerUpdate(void);
__declspec(dllimport) void *SDL_GameControllerOpen(int);
__declspec(dllimport) int SDL_GameControllerGetAttached(void *);
__declspec(dllimport) unsigned char SDL_GameControllerGetButton(void *, int);
__declspec(dllimport) short SDL_GameControllerGetAxis(void *, int);
__declspec(dllimport) void SDL_GameControllerClose(void *);

typedef union {
    struct { uint32_t type, timestamp; int which; };
    uint64_t padding[8];
} Event;

static int present(void) {
    static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    static const DXGI_SWAP_CHAIN_DESC1 display = {
        .Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    static const D3D12_DESCRIPTOR_HEAP_DESC views = {
        .Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *buffer;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                             (void **)&list)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&buffer)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(dev, buffer, NULL, rtv);
    D3D12_RESOURCE_BARRIER transition = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {buffer, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_PRESENT,
                       D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &transition);
    static const float color[] = {0, 0.5f, 0, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    transition.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
    transition.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &transition);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    return SUCCEEDED(IDXGISwapChain1_Present(swap, 0, 0));
}

uint64_t entry(void) {
#ifdef BLACK_SDL_INITIAL
    if (!present())
        return 1;
#endif
    SDL_SetHint("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    SDL_SetHint("SDL_JOYSTICK_RAWINPUT", "0");
    if (SDL_Init(0x2200) < 0)
        return 2;
    unsigned status = SDL_NumJoysticks() > 0;
#ifndef BLACK_SDL_INITIAL
    if (!present())
        return 1;
#endif
    // SDL2 schedules a rescan on a window timer after a HID interface notification.
    for (int step = 0; step < 48; ++step) {
        MSG msg;
        for (int n = 0; n < 128 && PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE); ++n) {
            if (msg.message == WM_DEVICECHANGE && msg.wParam == 0x8000)
                status |= 2;
            TranslateMessage(&msg);
            DispatchMessageA(&msg);
        }
        SDL_GameControllerUpdate();
        Event ev;
        for (int n = 0; n < 128 && SDL_PollEvent(&ev); ++n) {
            if (ev.type != 0x653) // SDL_CONTROLLERDEVICEADDED
                continue;
            void *pad = SDL_GameControllerOpen(ev.which);
            if (!pad)
                return 3;
            SDL_GameControllerUpdate();
            int ok = SDL_GameControllerGetAttached(pad) && SDL_GameControllerGetButton(pad, 0) &&
                     SDL_GameControllerGetAxis(pad, 0) == 16384;
            SDL_GameControllerClose(pad);
            return ok ? 0x5d120000u | status : 4;
        }
        Sleep(20);
    }
    return status || SDL_NumJoysticks() != 0 ? 5 : 0x5d120000u;
}
