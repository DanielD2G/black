#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

enum { LAYERS = 8, PAGE = 65536, SIDE = 64, PITCH = SIDE * 4, BYTES = SIDE * PITCH };
static const D3D12_RESOURCE_STATES write_depth = D3D12_RESOURCE_STATE_DEPTH_WRITE;

static int placed(ID3D12Device *dev, UINT side, ID3D12Resource **image) {
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = side, .Height = side, .DepthOrArraySize = LAYERS, .MipLevels = 1,
        .Format = DXGI_FORMAT_D32_FLOAT, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (info.SizeInBytes < (UINT64)side * side * LAYERS * 4 || info.Alignment != PAGE)
        return 2;
    D3D12_HEAP_DESC desc = {.SizeInBytes = info.SizeInBytes, .Alignment = info.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap) != S_OK)
        return 3;
    D3D12_CLEAR_VALUE clear = {.Format = texture.Format, .DepthStencil = {1.f, 0}};
    if (side == SIDE) {
        *image = (ID3D12Resource *)(uintptr_t)1;
        if (ID3D12Device_CreatePlacedResource(dev, heap, info.SizeInBytes, &texture, write_depth, &clear,
                                             &IID_ID3D12Resource, (void **)image) != E_INVALIDARG || *image)
            return 4;
        *image = (ID3D12Resource *)(uintptr_t)1;
        D3D12_CLEAR_VALUE wrong = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT};
        if (ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, write_depth, &wrong,
                                             &IID_ID3D12Resource, (void **)image) != E_INVALIDARG || *image)
            return 5;
    }
    if (ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, write_depth, &clear,
                                         &IID_ID3D12Resource, (void **)image) != S_OK || !*image)
        return 6;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(*image);
    D3D12_HEAP_PROPERTIES props;
    D3D12_HEAP_FLAGS flags;
    if (actual.Dimension != texture.Dimension || actual.Width != side || actual.Height != side ||
        actual.DepthOrArraySize != LAYERS || actual.MipLevels != 1 || actual.Format != texture.Format ||
        actual.Layout != texture.Layout || actual.SampleDesc.Count != 1 || actual.SampleDesc.Quality ||
        actual.Flags != texture.Flags ||
        ID3D12Resource_GetHeapProperties(*image, &props, &flags) != S_OK ||
        flags != desc.Flags || props.Type != desc.Properties.Type || ID3D12Heap_Release(heap) != 0)
        return 7;
    return 0;
}

#ifdef BLACK_ARRAY_TRANSFER
static UINT pattern(UINT slice, UINT pixel) {
    return 0x3e000000u | (slice << 16) | (pixel ^ 0x9acu);
}
#endif

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    ID3D12Resource *image;
#ifdef BLACK_ARRAY_PLACE
    int status = placed(dev, 2048, &image);
    if (status)
        return status;
    if (ID3D12Resource_Release(image) || ID3D12Device_Release(dev))
        return 8;
    return 0xda120800;
#else
    int status = placed(dev, SIDE, &image);
    if (status)
        return status;
    D3D12_RESOURCE_DESC desc = ID3D12Resource_GetDesc(image);
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layouts[LAYERS];
    UINT rows[LAYERS];
    UINT64 widths[LAYERS], bytes;
    ID3D12Device_GetCopyableFootprints(dev, &desc, 0, LAYERS, 0, layouts, rows, widths, &bytes);
    if (bytes != LAYERS * BYTES)
        return 9;
    for (UINT i = 0; i < LAYERS; ++i) {
        D3D12_SUBRESOURCE_FOOTPRINT f = layouts[i].Footprint;
        if (layouts[i].Offset != i * BYTES || rows[i] != SIDE || widths[i] != PITCH ||
            f.Format != desc.Format || f.RowPitch != PITCH || f.Width != SIDE || f.Height != SIDE || f.Depth != 1)
            return 10;
    }
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *dsv;
    ID3D12Resource *read;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 4};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = bytes, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&dsv)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 11;
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    ID3D12DescriptorHeap *rtv;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = SIDE, .Height = SIDE, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    const D3D12_DESCRIPTOR_HEAP_DESC color = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &color, &IID_ID3D12DescriptorHeap, (void **)&rtv)))
        return 31;
    D3D12_CPU_DESCRIPTOR_HANDLE target = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, target);
    D3D12_RESOURCE_BARRIER open = {.Transition = {back, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &open);
    const float pixel[4] = {1.f, 0.f, 1.f, 1.f};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target, pixel, 0, NULL);
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(dsv);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    static const UINT first[] = {0, 2, 3, 7}, count[] = {LAYERS, 3, 1, 1};
    static const float depth[] = {0.75f, 0.375f, 0.125f, 0.5f};
    for (UINT i = 0; i < 4; ++i, handle.ptr += stride) {
        D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = desc.Format,
            .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = first[i], .ArraySize = count[i]}};
#ifdef BLACK_ARRAY_BAD_VIEW
        if (i == 3)
            view.Texture2DArray.ArraySize = 2;
#endif
#ifdef BLACK_ARRAY_BAD_MIP
        view.Texture2DArray.MipSlice = 1;
#endif
        ID3D12Device_CreateDepthStencilView(dev, image, i ? &view : NULL, handle);
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, handle, D3D12_CLEAR_FLAG_DEPTH, depth[i], 0, 0, NULL);
    }
    D3D12_RESOURCE_STATES before = write_depth;
#ifdef BLACK_ARRAY_TRANSFER
    ID3D12Resource *upload, *source = image;
    status = placed(dev, SIDE, &image);
    if (status)
        return 20 + status;
    cpu.Type = D3D12_HEAP_TYPE_UPLOAD;
    void *data;
    D3D12_RANGE empty = {0, 0};
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &empty, &data)) || !data)
        return 28;
    for (UINT i = 0; i < LAYERS; ++i)
        for (UINT p = 0; p < SIDE * SIDE; ++p)
            ((UINT *)data)[i * SIDE * SIDE + p] = pattern(i, p);
    ID3D12Resource_Unmap(upload, 0, NULL);
    before = D3D12_RESOURCE_STATE_COPY_DEST;
    D3D12_RESOURCE_BARRIER start[] = {
        {.Transition = {source, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, write_depth, before}},
        {.Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, write_depth, before}}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 2, start);
    for (UINT i = 0; i < LAYERS; ++i) {
#ifdef BLACK_ARRAY_REWRITE
        UINT sourceLayer = i & ~1u;
        if (i != sourceLayer) {
            D3D12_RESOURCE_BARRIER reset = {.Transition = {source, sourceLayer, D3D12_RESOURCE_STATE_COPY_SOURCE, before}};
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &reset);
        }
#else
        UINT sourceLayer = i;
#endif
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, .PlacedFootprint = layouts[i]};
        D3D12_TEXTURE_COPY_LOCATION mid = {.pResource = source, .SubresourceIndex = sourceLayer};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = image, .SubresourceIndex = LAYERS - 1 - i};
        D3D12_RESOURCE_BARRIER barrier = {.Transition = {source, sourceLayer, before, D3D12_RESOURCE_STATE_COPY_SOURCE}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &mid, 0, 0, 0, &from, NULL);
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &mid, NULL);
    }
#endif
    // Read after all writes so aliases between slices are visible.
    for (UINT i = 0; i < LAYERS; ++i) {
        D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            .Transition = {image, i, before, D3D12_RESOURCE_STATE_COPY_SOURCE}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = image, .SubresourceIndex = i};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = layouts[i]};
#ifdef BLACK_ARRAY_BAD_COPY
        src.SubresourceIndex = LAYERS;
#endif
#ifdef BLACK_ARRAY_BAD_FORMAT
        dst.PlacedFootprint.Footprint.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
#endif
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
#ifdef BLACK_REMOTE_BLIT
    D3D12_RESOURCE_BARRIER close = {.Transition = {back, 0, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &close);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 12;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 32;
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    void *mapped;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != 1 || FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)) || !mapped)
        return 13;
#ifdef BLACK_ARRAY_TRANSFER
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(source);
#else
    static const uint32_t expected[LAYERS] = {
        0x3f400000, 0x3f400000, 0x3ec00000, 0x3e000000, 0x3ec00000, 0x3f400000, 0x3f400000, 0x3f000000};
#endif
    for (UINT i = 0; i < LAYERS; ++i) {
        const uint32_t *slice = (const uint32_t *)mapped + i * SIDE * SIDE;
        for (UINT p = 0; p < SIDE * SIDE; ++p)
#ifdef BLACK_ARRAY_TRANSFER
            if (slice[p] != pattern(LAYERS - 1 - i, p))
#else
            if (slice[p] != expected[i])
#endif
                return (0xeeull << 56) | ((uint64_t)i << 48) | ((uint64_t)p << 32) | slice[p];
    }
    D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(dsv);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(image) || ID3D12Device_Release(dev))
        return 14;
#ifdef BLACK_ARRAY_TRANSFER
    return 0xda148000u;
#else
    return 0xda120000u | (LAYERS * SIDE * SIDE);
#endif
#endif
}
