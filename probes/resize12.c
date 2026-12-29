#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>

// A chain takes another size, another number of buffers and another format, and
// one that was let go leaves its place to a different one on another queue.
enum { FLAGS = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH | DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, MOST = 16 };

static ID3D12Device *dev;
static ID3D12CommandQueue *queue, *other;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12DescriptorHeap *heap;
static ID3D12Fence *fence;
static IDXGIFactory2 *factory;
static IDXGISwapChain3 *chain;
static ID3D12Resource *read;
static HANDLE turn, done;
static UINT64 value;
static HWND window;

static void move(ID3D12Resource *r, D3D12_RESOURCE_STATES from, D3D12_RESOURCE_STATES to) {
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, from, to}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static D3D12_CPU_DESCRIPTOR_HANDLE view(UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    return at;
}

static int finish(ID3D12CommandQueue *on) {
    return SUCCEEDED(ID3D12CommandQueue_Signal(on, fence, ++value)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, done)) &&
           WaitForSingleObject(done, 10000) == WAIT_OBJECT_0;
}

// Clears the buffer, copies its last row and checks both ends of it.
static int frame(ID3D12CommandQueue *on, ID3D12Resource *back, UINT at, const D3D12_RESOURCE_DESC *desc, UINT n) {
    const FLOAT color[4] = {(n & 1) ? 1.f : 0.f, (n & 2) ? 1.f : 0.f, (n & 1) ? 1.f : 0.f, 1};
    const UINT want = 0xff000000u | ((n & 1) ? 0xff00ff : 0) | ((n & 2) ? 0xff00 : 0);
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = view(at);
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 1;
    move(back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    move(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {desc->Format, (UINT)desc->Width, desc->Height, 1, ((UINT)desc->Width * 4 + 255) & ~255u}}};
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = back, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    move(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 2;
    ID3D12CommandQueue_ExecuteCommandLists(on, 1, (ID3D12CommandList *const *)&list);
    if (!finish(on))
        return 3;
    BYTE *p;
    if (FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 4;
    UINT pitch = to.PlacedFootprint.Footprint.RowPitch;
    UINT first = *(UINT *)p, last = *(UINT *)(p + (desc->Height - 1) * pitch + (desc->Width - 1) * 4);
    *(UINT *)p = 0;
    ID3D12Resource_Unmap(read, 0, NULL);
    return first == want && last == want ? 0 : 5;
}

static HRESULT resize(UINT count, UINT width, UINT height, DXGI_FORMAT format, UINT flags) {
    return IDXGISwapChain3_ResizeBuffers(chain, count, width, height, format, flags);
}

static uint64_t play(ID3D12CommandQueue *on, UINT width, UINT height, UINT count, DXGI_FORMAT format, UINT frames) {
    ID3D12Resource *back[MOST], *none;
    DXGI_SWAP_CHAIN_DESC1 now;
    if (FAILED(IDXGISwapChain3_GetDesc1(chain, &now)) || now.Width != width || now.Height != height ||
        now.BufferCount != count || now.Format != format || now.Flags != FLAGS)
        return 1;
    if (IDXGISwapChain3_GetBuffer(chain, count, &IID_ID3D12Resource, (void **)&none) != DXGI_ERROR_INVALID_CALL)
        return 2;
    for (UINT i = 0; i < count; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(chain, i, &IID_ID3D12Resource, (void **)&back[i])))
            return 3;
        for (UINT j = 0; j < i; ++j)
            if (back[i] == back[j])
                return 4;
        ID3D12Device_CreateRenderTargetView(dev, back[i], NULL, view(i));
    }
    D3D12_RESOURCE_DESC desc = ID3D12Resource_GetDesc(back[count - 1]);
    if (desc.Width != width || desc.Height != height || desc.Format != format)
        return 5;
    // The program still has the old buffers, so nothing may change.
    if (resize(0, 32, 32, DXGI_FORMAT_UNKNOWN, FLAGS) != DXGI_ERROR_INVALID_CALL)
        return 6;
    for (UINT i = 0; i < frames; ++i) {
        // The wait still counts right after buffers were replaced.
        if (WaitForSingleObject(turn, 10000) != WAIT_OBJECT_0)
            return 7;
        UINT at = IDXGISwapChain3_GetCurrentBackBufferIndex(chain);
        if (at != i % count)
            return 8;
        int rc = frame(on, back[at], at, &desc, i + 1);
        if (rc)
            return 0x10 + rc;
        if (FAILED(IDXGISwapChain3_Present(chain, 0, 0)))
            return 9;
    }
    // A frame that nobody shows must not get in the way.
    UINT at = IDXGISwapChain3_GetCurrentBackBufferIndex(chain);
    if (frames & 1 && frame(on, back[at], at, &desc, 3))
        return 10;
    for (UINT i = 0; i < count; ++i)
        ID3D12Resource_Release(back[i]);
    return 0;
}

static int open_chain(ID3D12CommandQueue *on, UINT width, UINT height, UINT count) {
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = width, .Height = height, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = count,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD, .Flags = FLAGS};
    IDXGISwapChain1 *first;
    if (FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)on, window, &desc, NULL, NULL, &first)) ||
        FAILED(IDXGISwapChain1_QueryInterface(first, &IID_IDXGISwapChain3, (void **)&chain)))
        return 0;
    IDXGISwapChain1_Release(first);
    turn = IDXGISwapChain3_GetFrameLatencyWaitableObject(chain);
    return turn != NULL;
}

uint64_t entry(void) {
    static const struct { UINT width, height, count, frames; DXGI_FORMAT format; } sizes[] = {
        {96, 64, 0, 0, 0}, {128, 72, 3, 7, 0}, {64, 128, 2, 5, DXGI_FORMAT_B8G8R8A8_UNORM}, {64, 128, 0, 3, 0},
        {64, 128, 16, 18, DXGI_FORMAT_R8G8B8A8_UNORM}, {320, 180, 2, 9, 0}, {320, 180, 4, 6, 0}};
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = MOST};
    D3D12_HEAP_PROPERTIES back = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC bytes = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 32 << 20, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    window = GetDesktopWindow();
    done = CreateEventA(NULL, FALSE, FALSE, NULL);
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&other)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &back, 0, &bytes, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&read)))
        return 1;
    if (!open_chain(queue, 64, 64, 2))
        return 2;
    UINT count = 2;
    DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
    for (UINT i = 0; i < sizeof(sizes) / sizeof(*sizes); ++i) {
        if (FAILED(resize(sizes[i].count, sizes[i].width, sizes[i].height, sizes[i].format, FLAGS)))
            return 0x100 + i;
        if (sizes[i].count)
            count = sizes[i].count;
        if (sizes[i].format)
            format = sizes[i].format;
        uint64_t rc = play(queue, sizes[i].width, sizes[i].height, count, format, sizes[i].frames);
        if (rc)
            return 0x1000 + i * 256 + rc;
    }
    if (resize(17, 64, 64, 0, FLAGS) != DXGI_ERROR_INVALID_CALL || resize(1, 64, 64, 0, FLAGS) != DXGI_ERROR_INVALID_CALL ||
        resize(0, 64, 64, 0, DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH) != DXGI_ERROR_INVALID_CALL)
        return 3;
    // Another queue shows the frames from here on.
    UINT masks[2] = {0, 0};
    IUnknown *queues[2] = {(IUnknown *)other, (IUnknown *)other};
    if (FAILED(IDXGISwapChain3_ResizeBuffers1(chain, 2, 100, 50, DXGI_FORMAT_UNKNOWN, FLAGS, masks, queues)))
        return 4;
    uint64_t rc = play(other, 100, 50, 2, format, 5);
    if (rc)
        return 0x2000 + rc;
    // The next chain has nothing in common with this one.
    if (IDXGISwapChain3_Release(chain) || !open_chain(other, 256, 128, 3))
        return 5;
    rc = play(other, 256, 128, 3, DXGI_FORMAT_R8G8B8A8_UNORM, 7);
    if (rc)
        return 0x3000 + rc;
    if (IDXGISwapChain3_Release(chain) || !open_chain(queue, 160, 90, 2))
        return 6;
    rc = play(queue, 160, 90, 2, DXGI_FORMAT_R8G8B8A8_UNORM, 4);
    if (rc)
        return 0x4000 + rc;
    // Zero is the size of the window.
    RECT client;
    if (FAILED(resize(0, 0, 0, 0, FLAGS)) || !GetClientRect(window, &client))
        return 7;
    rc = play(queue, client.right, client.bottom, 2, DXGI_FORMAT_R8G8B8A8_UNORM, 2);
    if (rc)
        return 0x5000 + rc;
    IDXGISwapChain3_Release(chain);
    // The window follows its target, and its next buffers the window.
    WNDCLASSA kind = {.lpfnWndProc = DefWindowProcA, .hInstance = GetModuleHandleA(NULL), .lpszClassName = "resize12"};
    window = RegisterClassA(&kind) ? CreateWindowExA(0, kind.lpszClassName, "", WS_POPUP | WS_VISIBLE, 0, 0, 300, 200, NULL, NULL,
                                                     kind.hInstance, NULL) : NULL;
    DXGI_MODE_DESC target = {.Width = 640, .Height = 360, .Format = DXGI_FORMAT_R8G8B8A8_UNORM};
    if (!window || !open_chain(queue, 0, 0, 2))
        return 8;
    rc = play(queue, 300, 200, 2, DXGI_FORMAT_R8G8B8A8_UNORM, 1);
    if (rc)
        return 0x6000 + rc;
    if (FAILED(IDXGISwapChain3_ResizeTarget(chain, &target)) || !GetClientRect(window, &client) ||
        client.right != 640 || client.bottom != 360 || FAILED(resize(0, 0, 0, 0, FLAGS)))
        return 9;
    rc = play(queue, 640, 360, 2, DXGI_FORMAT_R8G8B8A8_UNORM, 3);
    return rc ? 0x7000 + rc : 0x7e512e12;
}
