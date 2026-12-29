// The device goes away in the middle of a program, see tools/vulkan-shim/lost.c. Work that the device never did
// may not pass for done: every wait ends, the fences are at UINT64_MAX, and the device and the chain say why.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdint.h>

enum { ROUNDS = 64, BYTES = 65536 };

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12Resource *up, *down;
static HANDLE done, never;

#ifdef BLACK_PEER
static volatile LONG over;
static DWORD WINAPI peer(void *arg) {
    (void)arg;
    while (!over)
        Sleep(1);
    return 0;
}
#endif

static int buffer(D3D12_HEAP_TYPE type, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                          (void **)out));
}

#ifdef BLACK_CHAIN
static IDXGISwapChain3 *chain;
static ID3D12Resource *back[2];
static ID3D12DescriptorHeap *heap;

static int show(void) {
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc, NULL,
                                                    NULL, &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&chain)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    for (UINT i = 0; i < 2; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(chain, i, &IID_ID3D12Resource, (void **)&back[i])))
            return 0;
        ID3D12Device_CreateRenderTargetView(dev, back[i], NULL, at);
        at.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    }
    return 1;
}

static void paint(void) {
    static const FLOAT red[4] = {1, 0, 0, 1};
    UINT i = IDXGISwapChain3_GetCurrentBackBufferIndex(chain);
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {back[i], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_PRESENT,
                       D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, at, red, 0, NULL);
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
    b.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}
#endif

static uint64_t play(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    volatile UINT *from, *to;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        !buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, &up) ||
        !buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST, &down) ||
        !(done = CreateEventW(NULL, FALSE, FALSE, NULL)) || !(never = CreateEventW(NULL, FALSE, FALSE, NULL)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, ROUNDS + 1, never)) ||
        FAILED(ID3D12Resource_Map(up, 0, NULL, (void **)&from)) ||
        FAILED(ID3D12Resource_Map(down, 0, NULL, (void **)&to)))
        return 1;
#ifdef BLACK_CHAIN
    if (!show())
        return 2;
#endif
    HRESULT told = S_OK;
    for (UINT n = 1; n <= ROUNDS && !told; ++n) {
        if (n > 1 && (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                      FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL))))
            break;
        *from = n;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, down, 0, up, 0, BYTES);
#ifdef BLACK_CHAIN
        paint();
#endif
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 3;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&list);
#ifdef BLACK_CHAIN
        told = IDXGISwapChain3_Present(chain, 0, 0);
#endif
        // Odd rounds wait in the call, and even ones for an event.
        HRESULT signalled = ID3D12CommandQueue_Signal(queue, fence, n);
        HRESULT waited = ID3D12Fence_SetEventOnCompletion(fence, n, n % 2 ? NULL : done);
        if (n % 2 == 0 && SUCCEEDED(waited) && WaitForSingleObject(done, 10000) != WAIT_OBJECT_0)
            return 4;
        if (!told)
            told = signalled ? signalled : waited;
        if (!told)
            told = ID3D12Device_GetDeviceRemovedReason(dev);
        if (!told && (*to != n || ID3D12Fence_GetCompletedValue(fence) != n))
            return 5;
    }
    if (told != DXGI_ERROR_DEVICE_REMOVED)
        return 6;
    if (ID3D12Device_GetDeviceRemovedReason(dev) != DXGI_ERROR_DEVICE_REMOVED)
        return 7;
    if (ID3D12Fence_GetCompletedValue(fence) != UINT64_MAX)
        return 8;
    // Nobody sleeps for what will never come, and nothing brings the device back.
    if (WaitForSingleObject(never, 10000) != WAIT_OBJECT_0)
        return 9;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&list);
    ID3D12CommandQueue_Signal(queue, fence, ROUNDS);
    ResetEvent(done);
    if (SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, ROUNDS + 1, done)) &&
        WaitForSingleObject(done, 10000) != WAIT_OBJECT_0)
        return 10;
    if (ID3D12Fence_GetCompletedValue(fence) != UINT64_MAX ||
        ID3D12Device_GetDeviceRemovedReason(dev) != DXGI_ERROR_DEVICE_REMOVED)
        return 11;
#ifdef BLACK_CHAIN
    if (IDXGISwapChain3_Present(chain, 0, 0) != DXGI_ERROR_DEVICE_REMOVED)
        return 12;
#endif
    // What the program lets go of afterwards goes without the device.
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Resource_Release(up);
    ID3D12Resource_Release(down);
    ID3D12Fence_Release(fence);
    return 0x4ef10512;
}

uint64_t entry(void) {
#ifdef BLACK_PEER
    CreateThread(NULL, 0, peer, NULL, 0, NULL);
#endif
    uint64_t result = play();
#ifdef BLACK_PEER
    over = 1;
#endif
    return result;
}
