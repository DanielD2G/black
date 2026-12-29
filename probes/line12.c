#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { WIDTH = 512, BYTES = 4 * WIDTH, PAGE = 65536 };
static const D3D12_RESOURCE_DESC line = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE1D, .Width = WIDTH, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_B8G8R8A8_TYPELESS,
    .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 3 * BYTES, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static const D3D12_CLEAR_VALUE colors[] = {
    {.Format = DXGI_FORMAT_B8G8R8A8_UNORM, .Color = {1, 0, 0, 1}},
    {.Format = DXGI_FORMAT_B8G8R8A8_UNORM, .Color = {0, 1, 1, 1}}};

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *image,
                       D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    ID3D12Resource *images[2];
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &props, 0, &line, D3D12_RESOURCE_STATE_RENDER_TARGET,
               colors, &IID_ID3D12Resource, (void **)&images[0])))
        return 2;
    D3D12_RESOURCE_DESC typed = line;
    typed.Height = 2;
    if (ID3D12Device_CreateCommittedResource(dev, &props, 0, &typed, D3D12_RESOURCE_STATE_RENDER_TARGET,
            NULL, &IID_ID3D12Resource, NULL) != E_INVALIDARG)
        return 3;
    typed.Height = 1;
    typed.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &typed);
    if (info.SizeInBytes < PAGE || info.Alignment != PAGE)
        return 4;
    D3D12_HEAP_DESC desc = {.SizeInBytes = 2 * info.SizeInBytes, .Alignment = PAGE, .Properties = props,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    if (FAILED(ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, heap, info.SizeInBytes, &typed, D3D12_RESOURCE_STATE_RENDER_TARGET,
            colors + 1, &IID_ID3D12Resource, (void **)&images[1])) || ID3D12Heap_Release(heap))
        return 5;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtv, *srv;
    ID3D12Resource *read, *upload;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    D3D12_DESCRIPTOR_HEAP_DESC table = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 2};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&rtv)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &table, &IID_ID3D12DescriptorHeap, (void **)&srv)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 6;
    void *data;
    D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &data))) return 7;
    for (UINT i = 0; i < WIDTH; ++i) ((UINT *)data)[i] = 0xffab0000u | i;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_RENDER_TARGET_VIEW_DESC rt = {.Format = typed.Format, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1D};
    D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1D, .Texture1D.MipLevels = 1,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
#ifdef BLACK_BAD_RTV
    rt.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
#endif
#ifdef BLACK_BAD_SRV
    view.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE target = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(srv);
    for (UINT i = 0; i < 2; ++i) {
        D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(images[i]);
        if (actual.Dimension != line.Dimension || actual.Width != WIDTH || actual.Height != 1 ||
            actual.Format != (i ? typed.Format : line.Format) || actual.MipLevels != 1 ||
            actual.DepthOrArraySize != 1 || actual.Flags != line.Flags) return 8;
        ID3D12Device_CreateShaderResourceView(dev, images[i], i ? NULL : &view, slot);
        ID3D12Device_CreateRenderTargetView(dev, images[i], i ? NULL : &rt, target);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &target, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, target, colors[i].Color, 0, NULL);
        transition(list, images[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = images[i]};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT};
        UINT rows;
        UINT64 bytes, total;
        ID3D12Device_GetCopyableFootprints(dev, &actual, 0, 1, i * BYTES, &dst.PlacedFootprint, &rows, &bytes, &total);
        if (rows != 1 || bytes != BYTES || total != BYTES || dst.PlacedFootprint.Offset != i * BYTES ||
            dst.PlacedFootprint.Footprint.Height != 1 || dst.PlacedFootprint.Footprint.RowPitch != BYTES)
            return 9;
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        target.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
        slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
    }
    D3D12_TEXTURE_COPY_LOCATION tex = {.pResource = images[0]};
    D3D12_TEXTURE_COPY_LOCATION loc = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {line.Format, WIDTH, 1, 1, BYTES}}};
    transition(list, images[0], D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &tex, 0, 0, 0, &loc, NULL);
    transition(list, images[0], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    loc.pResource = read;
    loc.PlacedFootprint.Offset = 2 * BYTES;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &loc, 0, 0, 0, &tex, NULL);
    if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 10;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &data))) return 11;
    for (UINT i = 0; i < 3 * WIDTH; ++i) {
        UINT expected = i < WIDTH ? 0xffff0000u : i < 2 * WIDTH ? 0xff00ffffu : 0xffab0000u | (i - 2 * WIDTH);
        if (((UINT *)data)[i] != expected) return 0xeeee0000u | i;
    }
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12DescriptorHeap_Release(srv);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(upload);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(images[0]) || ID3D12Resource_Release(images[1]) || ID3D12Device_Release(dev))
        return 12;
    return 0x1d120000u | (3 * WIDTH);
}
