#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_GRID_WIDTH
#include "lab12.h"
#define BLACK_ARRAY_UAV
#endif
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

#ifdef BLACK_ARRAY_PLACE
enum { LAYERS = 13 };
#else
enum { LAYERS = 4 };
#endif
enum { PAGE = 65536, SIDE = 64, PITCH = SIDE * 16, BYTES = SIDE * PITCH };
static const D3D12_RESOURCE_STATES color_state = D3D12_RESOURCE_STATE_RENDER_TARGET;

static int placed(ID3D12Device *dev, UINT side, ID3D12Resource **image) {
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = side, .Height = side, .DepthOrArraySize = LAYERS, .MipLevels = 1,
        .Format = DXGI_FORMAT_R32G32B32A32_FLOAT, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (info.SizeInBytes < (UINT64)side * side * LAYERS * 16 || info.Alignment != PAGE)
        return 2;
    D3D12_HEAP_DESC desc = {.SizeInBytes = info.SizeInBytes, .Alignment = info.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap) != S_OK)
        return 3;
    D3D12_CLEAR_VALUE clear = {.Format = texture.Format, .Color = {0.f, 0.f, 0.f, 0.f}};
    if (side == SIDE) {
        *image = (ID3D12Resource *)(uintptr_t)1;
        if (ID3D12Device_CreatePlacedResource(dev, heap, info.SizeInBytes - PAGE, &texture, color_state, &clear,
                                             &IID_ID3D12Resource, (void **)image) != E_INVALIDARG || *image)
            return 4;
        *image = (ID3D12Resource *)(uintptr_t)1;
        D3D12_CLEAR_VALUE wrong = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT};
        if (ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, color_state, &wrong,
                                             &IID_ID3D12Resource, (void **)image) != E_INVALIDARG || *image)
            return 5;
    }
    if (ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, color_state, &clear,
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

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    ID3D12Resource *image;
#ifdef BLACK_ARRAY_PLACE
    int status = placed(dev, 256, &image);
    if (status)
        return status;
    if (ID3D12Resource_Release(image) || ID3D12Device_Release(dev))
        return 8;
    return 0xca12010d;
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
    ID3D12DescriptorHeap *colors;
    ID3D12Resource *read;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = LAYERS};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = bytes, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&colors)) ||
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
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(colors);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    static const float values[4][4] = {
        {0.f, .25f, .5f, 1.f}, {1.f, .5f, 0.f, .25f}, {.125f, .75f, 1.f, 0.f}, {.25f, 0.f, 1.f, .5f}};
    for (UINT i = 0; i < LAYERS; ++i, handle.ptr += stride) {
        D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = desc.Format,
            .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = i, .ArraySize = 1}};
#ifdef BLACK_ARRAY_BAD_VIEW
        if (i == LAYERS - 1)
            view.Texture2DArray.ArraySize = 2;
#endif
#ifdef BLACK_ARRAY_BAD_MIP
        view.Texture2DArray.MipSlice = 1;
#endif
        ID3D12Device_CreateRenderTargetView(dev, image, &view, handle);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, handle, values[i], 0, NULL);
    }
    D3D12_RESOURCE_STATES before = color_state;
#ifdef BLACK_ARRAY_UAV
    ID3D12DescriptorHeap *online, *offline;
    D3D12_DESCRIPTOR_HEAP_DESC storage = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 1, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &storage, &IID_ID3D12DescriptorHeap, (void **)&online)))
        return 15;
    storage.Flags = 0;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &storage, &IID_ID3D12DescriptorHeap, (void **)&offline)))
        return 16;
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = desc.Format,
        .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
        .Texture2DArray = {.FirstArraySlice = 2, .ArraySize = 1}};
#ifdef BLACK_GRID_WIDTH
    uav.Texture2DArray.FirstArraySlice = 1;
    uav.Texture2DArray.ArraySize = 2;
#endif
#ifdef BLACK_ARRAY_BAD_UAV
    uav.Texture2DArray.FirstArraySlice = LAYERS;
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE mirror = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(offline);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, mirror);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav,
        ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(online));
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &online);
    before = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    D3D12_RESOURCE_BARRIER rw = {.Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, color_state, before}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &rw);
#ifdef BLACK_GRID_WIDTH
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    D3D12_DESCRIPTOR_RANGE range = {.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_UAV, .NumDescriptors = 1};
    D3D12_ROOT_PARAMETER arg = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        .DescriptorTable = {1, &range}};
    D3D12_ROOT_SIGNATURE_DESC signature = { .NumParameters = 1, .pParameters = &arg };
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                 &IID_ID3D12RootSignature, (void **)&root)))
        return 17;
    ID3D10Blob_Release(blob);
#if defined(BLACK_GRID_MIXED)
    const D3D12_SHADER_BYTECODE shader = {cs_mixed66, sizeof(cs_mixed66)};
#elif defined(BLACK_GRID_SOLID)
    const D3D12_SHADER_BYTECODE shader = {cs_solid66, sizeof(cs_solid66)};
#else
    const D3D12_SHADER_BYTECODE shader = {cs_zero66, sizeof(cs_zero66)};
#endif
    D3D12_COMPUTE_PIPELINE_STATE_DESC state = {.pRootSignature = root, .CS = shader};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &state, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 18;
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(online));
    ID3D12GraphicsCommandList_Dispatch(list, BLACK_GRID_WIDTH / 16, SIDE / 16, 1);
#else
    static const float changed[4] = {.375f, .625f, .875f, .125f};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list,
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(online), mirror, image, changed, 0, NULL);
#endif
#endif
#ifdef BLACK_ARRAY_COPY
    ID3D12Resource *source = image;
    status = placed(dev, SIDE, &image);
    if (status)
        return 20 + status;
    D3D12_RESOURCE_BARRIER move[] = {
        {.Transition = {source, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, D3D12_RESOURCE_STATE_COPY_SOURCE}},
        {.Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, color_state, D3D12_RESOURCE_STATE_COPY_DEST}}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 2, move);
    for (UINT i = 0; i < LAYERS; ++i) {
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = source, .SubresourceIndex = i};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = image, .SubresourceIndex = LAYERS - 1 - i};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
    before = D3D12_RESOURCE_STATE_COPY_DEST;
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
    for (UINT i = 0; i < LAYERS; ++i) {
        UINT index = i;
#ifdef BLACK_ARRAY_COPY
        index = LAYERS - 1 - i;
#endif
        const float *expected = values[index];
#if defined(BLACK_ARRAY_UAV) && !defined(BLACK_GRID_WIDTH)
        if (index == 2)
            expected = changed;
#endif
        const float *slice = (const float *)mapped + i * SIDE * SIDE * 4;
        for (UINT p = 0; p < SIDE * SIDE * 4; ++p) {
            float value = expected[p & 3];
#ifdef BLACK_GRID_WIDTH
            if ((index == 1 || index == 2) && p / 4 % SIDE < BLACK_GRID_WIDTH) {
#if defined(BLACK_GRID_SOLID) || defined(BLACK_GRID_MIXED)
                value = (p & 3) >= 2;
#ifdef BLACK_GRID_MIXED
                if (p / 4 % 16 >= 8 && p / 4 / SIDE % 16 >= 8)
                    value = p & 1;
#endif
#else
                value = 0.f;
#endif
            }
#endif
            if (slice[p] != value)
                return 0xee000000u | (i << 16) | p;
        }
    }
#ifdef BLACK_GRID_WIDTH
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
#endif
#ifdef BLACK_ARRAY_UAV
    ID3D12DescriptorHeap_Release(online);
    ID3D12DescriptorHeap_Release(offline);
#endif
#ifdef BLACK_ARRAY_COPY
    ID3D12Resource_Release(source);
#endif
    D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(colors);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(image) || ID3D12Device_Release(dev))
        return 14;
    return 0xca120000u | (LAYERS * SIDE * SIDE);
#endif
}
