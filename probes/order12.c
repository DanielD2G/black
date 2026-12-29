// A queue waits for signals that come later, from another queue, from the
// processor and through a second fence. What it was given has to run after the
// signal and before what follows, though all its lists are recorded again at once.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdint.h>

enum { WORDS = 1024, BYTES = WORDS * 4, STEPS = 4, SIDE = 64 };

static ID3D12Device *dev;

static ID3D12Resource *buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *out = NULL;
    return FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                       (void **)&out)) ? NULL : out;
}

typedef struct {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
} Stream;

static int open_stream(Stream *s, D3D12_COMMAND_LIST_TYPE type) {
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = type}, got;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &desc, &IID_ID3D12CommandQueue, (void **)&s->queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, type, &IID_ID3D12CommandAllocator, (void **)&s->pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, type, s->pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&s->list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(s->list)))
        return 0;
    // A queue without a node is on the first one.
    got = ID3D12CommandQueue_GetDesc(s->queue);
    return got.Type == type && got.NodeMask == 1;
}

static void copy(Stream *s, ID3D12Resource *to, UINT64 at, ID3D12Resource *from, UINT64 source) {
    ID3D12CommandList *list = (ID3D12CommandList *)s->list;
    ID3D12GraphicsCommandList_Reset(s->list, s->pool, NULL);
    ID3D12GraphicsCommandList_CopyBufferRegion(s->list, to, at, from, source, BYTES);
    ID3D12GraphicsCommandList_Close(s->list);
    ID3D12CommandQueue_ExecuteCommandLists(s->queue, 1, &list);
}

static LRESULT CALLBACK window(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcA(h, m, w, l); }

// Records a list that clears a back buffer and reads it back.
static void paint(Stream *s, ID3D12Resource *back, D3D12_CPU_DESCRIPTOR_HANDLE rtv, const float *color, ID3D12Resource *read) {
    ID3D12GraphicsCommandList_Reset(s->list, s->pool, NULL);
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Transition = {back,
        D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(s->list, 1, &b);
    ID3D12GraphicsCommandList_ClearRenderTargetView(s->list, rtv, color, 0, NULL);
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
    b.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
    ID3D12GraphicsCommandList_ResourceBarrier(s->list, 1, &b);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = back, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX},
        to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, .PlacedFootprint = {0,
            {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, SIDE * 4}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(s->list, &to, 0, 0, 0, &from, NULL);
    b.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
    b.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(s->list, 1, &b);
    ID3D12GraphicsCommandList_Close(s->list);
}

static ID3D12Fence *watched;

static DWORD WINAPI watcher(void *value) {
    return FAILED(ID3D12Fence_SetEventOnCompletion(watched, (UINT64)(uintptr_t)value, NULL));
}

// A list that ran before runs again while its queue waits. The chain keeps its
// size until that frame is over, and a thread sleeps on it meanwhile.
static int again(Stream *late, Stream *early, IDXGISwapChain3 *chain, D3D12_CPU_DESCRIPTOR_HANDLE rtv, ID3D12Fence *gate,
                 ID3D12Fence *done, ID3D12Resource *read, const UINT *out) {
    static Stream more;
    static const float red[4] = {1, 0, 0, 1}, green[4] = {0, 1, 0, 1};
    if (!open_stream(&more, D3D12_COMMAND_LIST_TYPE_DIRECT))
        return 0x80;
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)late->list, (ID3D12CommandList *)more.list};
    for (UINT i = 0; i < 3; ++i) {
        ID3D12Resource *back;
        if (FAILED(IDXGISwapChain3_GetBuffer(chain, IDXGISwapChain3_GetCurrentBackBufferIndex(chain), &IID_ID3D12Resource,
                                             (void **)&back)))
            return 0x81;
        ID3D12Device_CreateRenderTargetView(dev, back, NULL, rtv);
        paint(i & 1 ? &more : late, back, rtv, i & 1 ? red : green, read);
        ID3D12Resource_Release(back);
        ID3D12CommandQueue_ExecuteCommandLists(late->queue, 1, &lists[i & 1]);
        if (FAILED(IDXGISwapChain3_Present(chain, 0, 0)))
            return 0x82;
    }
    ID3D12CommandQueue_Signal(late->queue, done, 101);
    if (FAILED(ID3D12Fence_SetEventOnCompletion(done, 101, NULL)) || out[0] != 0xff00ff00)
        return 0x83;
    UINT64 base = ID3D12Fence_GetCompletedValue(gate);
    ID3D12CommandQueue_Wait(late->queue, gate, base + 1);
    ID3D12CommandQueue_ExecuteCommandLists(late->queue, 1, &lists[1]);
    if (FAILED(IDXGISwapChain3_Present(chain, 0, 0)))
        return 0x84;
    ID3D12CommandQueue_Signal(late->queue, done, 102);
    watched = done;
    HANDLE thread = CreateThread(NULL, 0, watcher, (void *)(uintptr_t)102, 0, NULL);
    if (!thread || WaitForSingleObject(thread, 20) != WAIT_TIMEOUT)
        return 0x85;
    if (IDXGISwapChain3_ResizeBuffers(chain, 0, SIDE * 2, SIDE, DXGI_FORMAT_UNKNOWN, 0) != DXGI_ERROR_INVALID_CALL ||
        out[0] != 0xff00ff00)
        return 0x86;
    ID3D12CommandQueue_Signal(early->queue, gate, base + 1);
    if (WaitForSingleObject(thread, 10000) != WAIT_OBJECT_0 || out[0] != 0xff0000ff)
        return 0x87;
    return FAILED(IDXGISwapChain3_ResizeBuffers(chain, 0, SIDE * 2, SIDE, DXGI_FORMAT_UNKNOWN, 0)) ? 0x88 : 0;
}

// Draws and shows a frame while its queue waits. The next one starts at once.
static int frames(Stream *late, Stream *early, ID3D12Fence *gate, ID3D12Fence *done, ID3D12Resource *read,
                  const UINT *out) {
    WNDCLASSA type = {.lpfnWndProc = window, .hInstance = GetModuleHandleA(NULL), .lpszClassName = "order12"};
    IDXGIFactory4 *factory;
    IDXGISwapChain1 *first;
    IDXGISwapChain3 *chain;
    ID3D12DescriptorHeap *heap;
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = SIDE, .Height = SIDE, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    RegisterClassA(&type);
    HWND hwnd = CreateWindowExA(0, "order12", "", WS_POPUP, 0, 0, SIDE, SIDE, NULL, NULL, type.hInstance, NULL);
    if (!hwnd || FAILED(CreateDXGIFactory1(&IID_IDXGIFactory4, (void **)&factory)) ||
        FAILED(IDXGIFactory4_CreateSwapChainForHwnd(factory, (IUnknown *)late->queue, hwnd, &desc, NULL, NULL, &first)) ||
        FAILED(IDXGISwapChain1_QueryInterface(first, &IID_IDXGISwapChain3, (void **)&chain)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 0x40;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    UINT64 base = ID3D12Fence_GetCompletedValue(gate);
    // Even a blank frame takes its turn behind the wait.
    ID3D12CommandQueue_Wait(late->queue, gate, base + 1);
    if (IDXGISwapChain3_Present(chain, 0, 0) != S_OK)
        return 0x41;
    for (UINT i = 0; i < 3; ++i) {
        ID3D12Resource *back;
        ID3D12CommandList *list = (ID3D12CommandList *)late->list;
        const float color[4] = {i == 0, i == 1, i == 2, 1};
        if (IDXGISwapChain3_GetCurrentBackBufferIndex(chain) != (i + 1) % 2 ||
            FAILED(IDXGISwapChain3_GetBuffer(chain, (i + 1) % 2, &IID_ID3D12Resource, (void **)&back)))
            return 0x50 + i;
        ID3D12Device_CreateRenderTargetView(dev, back, NULL, rtv);
        paint(late, back, rtv, color, read);
        ID3D12CommandQueue_ExecuteCommandLists(late->queue, 1, &list);
        if (FAILED(IDXGISwapChain3_Present(chain, 0, 0)))
            return 0x60 + i;
        ID3D12Resource_Release(back);
    }
    ID3D12CommandQueue_Signal(late->queue, done, 100);
    if (ID3D12Fence_GetCompletedValue(done) >= 100)
        return 0x70;
    ID3D12CommandQueue_Signal(early->queue, gate, base + 1);
    if (FAILED(ID3D12Fence_SetEventOnCompletion(done, 100, NULL)))
        return 0x71;
    UINT shown = 0;
    IDXGISwapChain3_GetLastPresentCount(chain, &shown);
    if (shown != 4 || out[0] != 0xffff0000 || out[SIDE * SIDE - 1] != 0xffff0000)
        return 0x72;
    return again(late, early, chain, rtv, gate, done, read, out);
}

uint64_t entry(void) {
    static Stream late, early;
    ID3D12Fence *gate, *done;
    UINT *in, *out;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        !open_stream(&late, D3D12_COMMAND_LIST_TYPE_DIRECT) || !open_stream(&early, D3D12_COMMAND_LIST_TYPE_COMPUTE) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&gate)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&done)))
        return 1;
    ID3D12Resource *upload = buffer(D3D12_HEAP_TYPE_UPLOAD, STEPS * BYTES, D3D12_RESOURCE_STATE_GENERIC_READ);
    ID3D12Resource *work = buffer(D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_STATE_COMMON);
    ID3D12Resource *read = buffer(D3D12_HEAP_TYPE_READBACK, STEPS * BYTES, D3D12_RESOURCE_STATE_COPY_DEST);
    if (!upload || !work || !read || FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&in)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&out)))
        return 2;
    for (UINT i = 0; i < STEPS * WORDS; ++i)
        in[i] = i * 0x9e3779b9u + 7;
    // Odd values open the way for the late queue, which answers with the next one.
    for (UINT i = 0; i < STEPS; ++i) {
        if (FAILED(ID3D12CommandQueue_Wait(late.queue, gate, 2 * i + 1)))
            return 0x10 + i;
        copy(&late, read, i * BYTES, work, 0);
        ID3D12CommandQueue_Signal(late.queue, gate, 2 * i + 2);
        ID3D12CommandQueue_Signal(late.queue, done, i + 1);
        if (ID3D12Fence_GetCompletedValue(done) > i)
            return 0x20 + i;
        if (i)
            ID3D12CommandQueue_Wait(early.queue, gate, 2 * i);
        copy(&early, work, 0, upload, i * BYTES);
        if (i & 1) {
            // The processor lets the queue go once the copy is over.
            ID3D12CommandQueue_Signal(early.queue, done, 0x1000);
            if (FAILED(ID3D12Fence_SetEventOnCompletion(done, 0x1000, NULL)))
                return 0x30 + i;
            ID3D12Fence_Signal(done, i);
            ID3D12Fence_Signal(gate, 2 * i + 1);
        } else {
            ID3D12CommandQueue_Signal(early.queue, gate, 2 * i + 1);
        }
        if (FAILED(ID3D12Fence_SetEventOnCompletion(done, i + 1, NULL)))
            return 0x38 + i;
    }
    for (UINT i = 0; i < STEPS * WORDS; ++i)
        if (out[i] != in[i])
            return 0x10000 + i;
    ID3D12Resource *pixels = buffer(D3D12_HEAP_TYPE_READBACK, SIDE * SIDE * 4, D3D12_RESOURCE_STATE_COPY_DEST);
    if (!pixels || FAILED(ID3D12Resource_Map(pixels, 0, NULL, (void **)&out)))
        return 3;
    int failed = frames(&late, &early, gate, done, pixels, out);
    return failed ? failed : 0x0de12;
}
