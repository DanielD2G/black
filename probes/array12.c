#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { SIDE = 64, LAYERS = 12, PITCH = 256, BYTES = PITCH * SIDE, PAGE = 65536 };
static const UINT slices[] = {2, LAYERS - 1};
static const FLOAT colors[][4] = {{0.25f, 1, 0, 1}, {1, 0.75f, 0, 1}};
static const uint16_t pixels[] = {0xff40, 0xbfff};

static int array_target(ID3D12Device *dev, UINT side, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_RESOURCE_DESC desc = {
        .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = side, .Height = side,
        .DepthOrArraySize = LAYERS, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &desc);
    UINT64 bytes = (UINT64)side * side * LAYERS * 2;
    if (info.SizeInBytes != (bytes + PAGE - 1) / PAGE * PAGE || info.Alignment != PAGE)
        return 0;
    D3D12_HEAP_DESC memory = {.SizeInBytes = info.SizeInBytes, .Alignment = info.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    D3D12_CLEAR_VALUE clear = {.Format = desc.Format, .Color = {0, 0, 0, 1}};
    ID3D12Heap *heap;
    if (ID3D12Device_CreateHeap(dev, &memory, &IID_ID3D12Heap, (void **)&heap) != S_OK ||
        ID3D12Device_CreatePlacedResource(dev, heap, 0, &desc, state, &clear,
                                         &IID_ID3D12Resource, (void **)out) != S_OK || !*out)
        return 0;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(*out);
    return actual.Dimension == desc.Dimension && actual.Width == side && actual.Height == side &&
           actual.DepthOrArraySize == LAYERS && actual.MipLevels == 1 && actual.Format == desc.Format &&
           actual.SampleDesc.Count == 1 && !actual.SampleDesc.Quality && actual.Flags == desc.Flags &&
           actual.Layout == desc.Layout && ID3D12Heap_Release(heap) == 0;
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *image, UINT index,
                       D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, index, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    ID3D12Resource *large, *image, *read;
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    if (!array_target(dev, 2048, rt, &large) || ID3D12Resource_Release(large) != 0)
        return 2;
    if (!array_target(dev, SIDE, D3D12_RESOURCE_STATE_COMMON, &image))
        return 3;

    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtv, *srv;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    D3D12_DESCRIPTOR_HEAP_DESC shaders = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 1, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = 2 * BYTES, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&rtv)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &shaders, &IID_ID3D12DescriptorHeap, (void **)&srv)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 4;

    D3D12_SHADER_RESOURCE_VIEW_DESC full = {.Format = DXGI_FORMAT_R8G8_UNORM,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Texture2DArray = {.MipLevels = 1, .ArraySize = LAYERS}};
    ID3D12Device_CreateShaderResourceView(dev, image, &full, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(srv));
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    transition(list, image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_COMMON, rt);
    for (UINT i = 0; i < 2; ++i, handle.ptr += stride) {
        D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = full.Format,
            .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = slices[i], .ArraySize = 1}};
        ID3D12Device_CreateRenderTargetView(dev, image, &view, handle);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &handle, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, handle, colors[i], 0, NULL);
        transition(list, image, slices[i], rt, D3D12_RESOURCE_STATE_COPY_SOURCE);
    }
    // Defer both copies until the last clear to expose aliases between slices.
    for (UINT i = 0; i < 2; ++i) {
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = image, .SubresourceIndex = slices[i]};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {i * BYTES, {full.Format, SIDE, SIDE, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 5;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    void *mapped;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)) || !mapped)
        return 6;
    for (UINT i = 0; i < 2; ++i) {
        for (UINT y = 0; y < SIDE; ++y) {
            const uint16_t *row = (const uint16_t *)((const BYTE *)mapped + i * BYTES + y * PITCH);
            for (UINT x = 0; x < SIDE; ++x)
                if (row[x] != pixels[i])
                    return (0xeeull << 56) | ((uint64_t)slices[i] << 48) |
                           ((uint64_t)y << 40) | ((uint64_t)x << 32) | row[x];
        }
    }
    D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(srv);
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(image) != 0 || ID3D12Device_Release(dev) != 0)
        return 7;
    return 0xa12c0000u | (2 * SIDE * SIDE);
}
