#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

#ifdef BLACK_VOLUME_PLACE
enum { W = 256, H = 144, D = 64 };
#else
enum { W = 17, H = 9, D = 5 };
#endif
#ifndef BLACK_VOLUME_FORMAT
#define BLACK_VOLUME_FORMAT DXGI_FORMAT_R11G11B10_FLOAT
#endif
enum { HALF = BLACK_VOLUME_FORMAT == DXGI_FORMAT_R16_FLOAT ||
              BLACK_VOLUME_FORMAT == DXGI_FORMAT_R16G16_FLOAT ||
              BLACK_VOLUME_FORMAT == DXGI_FORMAT_R16G16B16A16_FLOAT,
       PACKED = BLACK_VOLUME_FORMAT == DXGI_FORMAT_R11G11B10_FLOAT,
       CHANNELS = BLACK_VOLUME_FORMAT == DXGI_FORMAT_R16G16B16A16_FLOAT ||
                  BLACK_VOLUME_FORMAT == DXGI_FORMAT_R32G32B32A32_FLOAT ? 4 :
                  BLACK_VOLUME_FORMAT == DXGI_FORMAT_R16G16_FLOAT ||
                  BLACK_VOLUME_FORMAT == DXGI_FORMAT_R32G32_FLOAT ? 2 : 1,
       TEXEL = (HALF ? 2 : 4) * CHANNELS, PAGE = 65536,
       ALLOCATION = (W * H * D * TEXEL + PAGE - 1) & ~(PAGE - 1),
       PITCH = (W * TEXEL + 255) & ~255, BYTES = (H * D - 1) * PITCH + W * TEXEL };

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    D3D12_RESOURCE_DESC volume = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        .Width = W, .Height = H, .DepthOrArraySize = D, .MipLevels = 1,
        .Format = BLACK_VOLUME_FORMAT, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &volume);
    if (info.SizeInBytes < ALLOCATION || info.Alignment != PAGE)
        return 2;
    D3D12_HEAP_DESC heap = {.SizeInBytes = info.SizeInBytes, .Alignment = PAGE,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    ID3D12Heap *memory;
    if (FAILED(ID3D12Device_CreateHeap(dev, &heap, &IID_ID3D12Heap, (void **)&memory)))
        return 3;
    ID3D12Resource *image = (ID3D12Resource *)(uintptr_t)1;
    D3D12_RESOURCE_STATES state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    if (ID3D12Device_CreatePlacedResource(dev, memory, info.SizeInBytes, &volume, state, NULL,
                                         &IID_ID3D12Resource, (void **)&image) != E_INVALIDARG || image)
        return 4;
    if (ID3D12Device_CreatePlacedResource(dev, memory, 0, &volume, state, NULL,
                                         &IID_ID3D12Resource, (void **)&image) != S_OK || !image)
        return 5;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    if (actual.Dimension != volume.Dimension || actual.Width != W || actual.Height != H ||
        actual.DepthOrArraySize != D || actual.MipLevels != 1 || actual.Format != volume.Format ||
        actual.Flags != volume.Flags || ID3D12Heap_Release(memory))
        return 6;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout;
    UINT rows;
    UINT64 width, bytes;
    ID3D12Device_GetCopyableFootprints(dev, &actual, 0, 1, 0, &layout, &rows, &width, &bytes);
    D3D12_SUBRESOURCE_FOOTPRINT f = layout.Footprint;
    if (layout.Offset || rows != H || width != W * TEXEL || bytes != BYTES ||
        f.Format != volume.Format || f.Width != W || f.Height != H || f.Depth != D || f.RowPitch != PITCH)
        return 7;
#ifndef BLACK_VOLUME_PLACE
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *online, *offline;
    ID3D12Resource *read;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC storage = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 1, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = BYTES, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
#ifdef BLACK_VOLUME_PARTIAL
    storage.NumDescriptors = 2;
#endif
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &storage, &IID_ID3D12DescriptorHeap, (void **)&online)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 8;
    storage.Flags = 0;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &storage, &IID_ID3D12DescriptorHeap, (void **)&offline)))
        return 9;
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    ID3D12DescriptorHeap *rtv;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    const D3D12_DESCRIPTOR_HEAP_DESC color = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &color, &IID_ID3D12DescriptorHeap, (void **)&rtv)))
        return 10;
    D3D12_CPU_DESCRIPTOR_HANDLE target = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, target);
    D3D12_RESOURCE_BARRIER open = {.Transition = {back, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &open);
    const float pixel[4] = {1.f, 0.f, 1.f, 1.f};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target, pixel, 0, NULL);
#endif
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = volume.Format, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D,
        .Texture3D = {.WSize = D}};
#ifdef BLACK_VOLUME_BAD_VIEW
    uav.Texture3D.FirstWSlice = 1;
#elif defined(BLACK_VOLUME_BAD_MIP)
    uav.Texture3D.MipSlice = 1;
#elif defined(BLACK_VOLUME_BAD_FORMAT)
    uav.Format = DXGI_FORMAT_R8_UNORM;
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE mirror = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(offline);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, mirror);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, NULL,
        ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(online));
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &online);
    const float changed[4] = {0.5f, 1.f, 2.f, -1.f};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list,
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(online), mirror, image, changed, 0, NULL);
#ifdef BLACK_VOLUME_PARTIAL
    uav.Texture3D.FirstWSlice = 1;
    uav.Texture3D.WSize = D - 2;
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, storage.Type);
    D3D12_CPU_DESCRIPTOR_HANDLE host = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(online);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(online);
    host.ptr += stride;
    gpu.ptr += stride;
    mirror.ptr += stride;
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, mirror);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, host);
    D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {image}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &order);
    const float zero[4] = {0};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu, mirror, image, zero, 0, NULL);
#endif
    D3D12_RESOURCE_BARRIER barrier = {.Transition = {image, 0, state, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = image};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = layout};
#ifdef BLACK_VOLUME_BAD_DEPTH
    dst.PlacedFootprint.Footprint.Depth--;
#endif
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_REMOTE_BLIT
    D3D12_RESOURCE_BARRIER close = {.Transition = {back, 0, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &close);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 11;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 12;
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    void *mapped;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)) || !mapped)
        return 13;
    static const uint16_t halves[] = {0x3800, 0x3c00, 0x4000, 0xbc00};
    static const uint32_t words[] = {0x3f000000u, 0x3f800000u, 0x40000000u, 0xbf800000u};
    for (UINT i = 0; i < H * D; ++i) {
        const BYTE *row = (const BYTE *)mapped + i * PITCH;
        for (UINT x = 0; x < W * CHANNELS; ++x) {
            UINT expected = PACKED ? (0x380u | (0x3c0u << 11) | (0x200u << 22)) :
                            HALF ? halves[x % CHANNELS] : words[x % CHANNELS];
#ifdef BLACK_VOLUME_PARTIAL
            if (i / H > 0 && i / H < D - 1)
                expected = 0;
#endif
            UINT value = HALF ? ((const uint16_t *)row)[x] : ((const uint32_t *)row)[x];
            if (value != expected)
                return 0xee000000u | (i << 8) | x;
        }
    }
    D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12Resource_Release(read);
    ID3D12DescriptorHeap_Release(online);
    ID3D12DescriptorHeap_Release(offline);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
#endif
    if (ID3D12Resource_Release(image) || ID3D12Device_Release(dev))
        return 14;
    return 0x3d140000u | D;
}
