#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdint.h>

enum { W = 259, H = 68, PITCH = 1280, BASE = 512, SLICE = H * PITCH,
       BYTES = BASE + 3 * SLICE - PITCH + W * 4 };
enum { RGBA, BGRA, BACK };
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM};
static const DXGI_SWAP_CHAIN_DESC1 display = {
    .Width = W, .Height = H, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
    .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 3};
static const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
static const D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_READBACK};
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static const FLOAT yellow[] = {1, 1, 0, 1}, red[] = {1, 0, 0, 1}, green[] = {0, 1, 0, 1};
static ID3D12GraphicsCommandList *list;
static ID3D12Resource *image[3], *readback;
static D3D12_CPU_DESCRIPTOR_HANDLE rtv[3];

static void transition(UINT i, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image[i], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void clear(UINT i, const FLOAT *color) {
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[i], color, 0, NULL);
    transition(i, D3D12_RESOURCE_STATE_RENDER_TARGET,
               i == BACK ? D3D12_RESOURCE_STATE_PRESENT : D3D12_RESOURCE_STATE_COPY_SOURCE);
}

static void copy(UINT i, UINT slot) {
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = image[i]};
    D3D12_TEXTURE_COPY_LOCATION dst = {
        .pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {BASE + slot * SLICE, {formats[i], W, H, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
}

#ifdef BLACK_CPU
static UINT texel(UINT x, UINT y) {
    return 0xff000000 | (x << 8) | y;
}

static int initialize(ID3D12Device *dev, ID3D12Resource **upload) {
    const D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    void *data;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)upload)) ||
        FAILED(ID3D12Resource_Map(*upload, 0, NULL, &data)))
        return 0;
    for (UINT y = 0; y < H; ++y) {
        UINT *row = (UINT *)((BYTE *)data + BASE + y * PITCH);
        for (UINT x = 0; x < W; ++x)
            row[x] = texel(x, y);
    }
    ID3D12Resource_Unmap(*upload, 0, NULL);
    transition(RGBA, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = *upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {BASE, {formats[RGBA], W, H, 1, PITCH}}};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = image[RGBA]};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    transition(RGBA, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    return 1;
}
#endif

static UINT verify(UINT step) {
    static const D3D12_RANGE reads = {BASE, BYTES}, no_writes = {0, 0};
    static const UINT colors[][3] = {
        {0, 0xff00ffff, 0}, {0xff0000ff, 0xff00ffff, 0}, {0xff00ff00, 0xff00ffff, 0xffff0000}};
    static void *data;
#ifdef BLACK_MAPPED
    if (step != 2)
#endif
    if (FAILED(ID3D12Resource_Map(readback, 0, &reads, &data)))
        return 20 + step;
    for (UINT slot = 0; slot < 3; ++slot) {
        UINT expected = colors[step][slot];
#ifdef BLACK_BACKBUFFER
        if (step == 2 && slot == 1)
            expected = 0xff0000ff;
#endif
        if (!expected)
            continue;
        for (UINT y = 0; y < H; ++y) {
            const UINT *row = (const UINT *)((const BYTE *)data + BASE + slot * SLICE + y * PITCH);
            for (UINT x = 0; x < W; ++x) {
#ifdef BLACK_CPU
                if (slot == 1)
                    expected = texel(x, y);
#endif
                if (row[x] != expected)
                    return 0xee000000 | (step << 20) | (slot << 16) | (y * W + x);
            }
        }
    }
#ifdef BLACK_MAPPED
    if (step == 1)
        return 0;
#endif
    ID3D12Resource_Unmap(readback, 0, &no_writes);
    return 0;
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12Fence *fence;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *chain;
    ID3D12DescriptorHeap *heap;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &chain)) ||
        FAILED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D12Resource, (void **)&image[BACK])) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                   NULL, &IID_ID3D12Resource, (void **)&readback)))
        return 1;
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H,
                               .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
                               .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    for (UINT i = 0; i < 3; ++i) {
        if (i != BACK) {
            tex.Format = formats[i];
            if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &tex, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                           NULL, &IID_ID3D12Resource, (void **)&image[i])))
                return 2;
        }
        rtv[i] = handle;
        ID3D12Device_CreateRenderTargetView(dev, image[i], NULL, handle);
        handle.ptr += stride;
    }
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
#ifdef BLACK_CPU
    ID3D12Resource *upload;
    if (!initialize(dev, &upload))
        return 8;
#endif
    for (UINT step = 0; step < 3; ++step) {
        if (step && (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                     FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL))))
            return 3;
        if (!step) {
#ifndef BLACK_CPU
            clear(RGBA, yellow);
#endif
            copy(RGBA, 1);
            transition(RGBA, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
#ifndef BLACK_CPU
            clear(RGBA, red);
#endif
        } else if (step == 1) {
#ifdef BLACK_CPU
            clear(RGBA, red);
#endif
            copy(RGBA, 0);
        } else {
            // The two writes straddle the first copy, which must still contain yellow.
            transition(RGBA, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
            clear(RGBA, green);
            copy(RGBA, 0);
            clear(BGRA, red);
            copy(BGRA, 2);
            transition(BACK, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
#ifdef BLACK_BACKBUFFER
            clear(BACK, red);
            transition(BACK, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
            copy(BACK, 1);
            transition(BACK, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#else
            clear(BACK, yellow);
#endif
        }
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 4;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, cmd);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, step + 1)))
            return 5;
#ifdef BLACK_BACKBUFFER
        for (UINT polls = 0; ID3D12Fence_GetCompletedValue(fence) < step + 1; ++polls)
            if (polls >= 1000000)
                return 7;
#endif
        if ((step == 2 && FAILED(IDXGISwapChain1_Present(chain, 0, 0))) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, step + 1, NULL)))
            return 5;
        UINT error = verify(step);
        if (error)
            return error;
    }
    UINT count;
    if (FAILED(IDXGISwapChain1_GetLastPresentCount(chain, &count)) || count != 1)
        return 6;
    for (UINT i = 0; i < 3; ++i)
        ID3D12Resource_Release(image[i]);
#ifdef BLACK_CPU
    ID3D12Resource_Release(upload);
#endif
    ID3D12Resource_Release(readback);
    ID3D12DescriptorHeap_Release(heap);
    IDXGISwapChain1_Release(chain);
    IDXGIFactory2_Release(factory);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xd1500000 | count;
}
