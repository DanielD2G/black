#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { SIDE = 64, PAGE = 65536 };
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = PAGE, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;

static int submit(UINT64 value) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *cmd = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, value)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
}

static int mapped_aliases(D3D12_HEAP_TYPE type, ID3D12Resource **a, ID3D12Resource **b) {
    ID3D12Heap *h;
    D3D12_HEAP_DESC desc = {.SizeInBytes = PAGE, .Properties.Type = type,
                            .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    D3D12_RESOURCE_STATES state = type == D3D12_HEAP_TYPE_UPLOAD ?
        D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST;
    return SUCCEEDED(ID3D12Device_CreateHeap(device, &desc, &IID_ID3D12Heap, (void **)&h)) &&
        SUCCEEDED(ID3D12Device_CreatePlacedResource(device, h, 0, &buffer, state, NULL,
                                                    &IID_ID3D12Resource, (void **)a)) &&
        SUCCEEDED(ID3D12Device_CreatePlacedResource(device, h, 0, &buffer, state, NULL,
                                                    &IID_ID3D12Resource, (void **)b)) &&
        ID3D12Resource_GetGPUVirtualAddress(*a) == ID3D12Resource_GetGPUVirtualAddress(*b) &&
        ID3D12Heap_Release(h) == 0;
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {0};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    ID3D12Resource *a, *b, *read, *alias;
    void *p, *q;
    if (!mapped_aliases(D3D12_HEAP_TYPE_UPLOAD, &a, &b) ||
        !mapped_aliases(D3D12_HEAP_TYPE_READBACK, &read, &alias) ||
        FAILED(ID3D12Resource_Map(a, 0, NULL, &p)) || FAILED(ID3D12Resource_Map(b, 0, NULL, &q)) ||
        !p || p != q)
        return 2;
    for (UINT i = 0; i < PAGE / 4; i++)
        ((UINT *)p)[i] = 0x12345678 ^ i;
    ID3D12Resource_Unmap(a, 0, NULL);
    ID3D12Resource_Release(a);
    if (*(UINT *)q != 0x12345678)
        return 3;
    ID3D12Resource_Unmap(b, 0, NULL);

    ID3D12Heap *tiles;
    D3D12_HEAP_DESC tile_heap = {.SizeInBytes = 4 * PAGE, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT};
    ID3D12Resource *sparse;
    if (FAILED(ID3D12Device_CreateHeap(device, &tile_heap, &IID_ID3D12Heap, (void **)&tiles)) ||
        FAILED(ID3D12Device_CreateReservedResource(device, &buffer, D3D12_RESOURCE_STATE_COMMON,
                                                    NULL, &IID_ID3D12Resource, (void **)&sparse)))
        return 4;
    UINT offset = 3, count = 1, total = 0;
    D3D12_TILE_SHAPE shape;
    D3D12_SUBRESOURCE_TILING layout;
    ID3D12Device_GetResourceTiling(device, sparse, &total, NULL, &shape, &count, 0, &layout);
    D3D12_HEAP_PROPERTIES heap_properties;
    p = NULL;
    if (total != 1 || count != 1 || shape.WidthInTexels != PAGE || layout.WidthInTiles != 1 ||
        ID3D12Resource_GetHeapProperties(sparse, &heap_properties, NULL) != E_INVALIDARG ||
        ID3D12Resource_Map(sparse, 0, NULL, &p) != E_INVALIDARG || p)
        return 5;
    ID3D12CommandQueue_UpdateTileMappings(queue, sparse, 1, NULL, NULL, tiles, 1, NULL, &offset, &count, 0);
    D3D12_TILE_REGION_SIZE one = {.NumTiles = 1, .UseBox = TRUE, .Width = 1, .Height = 1, .Depth = 1};
    D3D12_TILED_RESOURCE_COORDINATE origin = {0};
    ID3D12GraphicsCommandList_CopyTiles(list, sparse, &origin, &one, b, 0,
        D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE);
    if (!submit(1) || FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 6;
    D3D12_TILE_RANGE_FLAGS unmap = D3D12_TILE_RANGE_FLAG_NULL;
    ID3D12CommandQueue_UpdateTileMappings(queue, sparse, 1, NULL, NULL, NULL, 1, &unmap, NULL, &count, 0);
    ID3D12CommandQueue_UpdateTileMappings(queue, sparse, 1, NULL, NULL, tiles, 1, NULL, &offset, &count, 0);
    ID3D12GraphicsCommandList_CopyTiles(list, sparse, &origin, &one, read, 0, D3D12_TILE_COPY_FLAG_NONE);

    ID3D12Heap *heap;
    D3D12_HEAP_DESC hd = {.SizeInBytes = 4194304, .Alignment = 4194304,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    D3D12_RESOURCE_DESC color = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = SIDE, .Height = SIDE, .DepthOrArraySize = 2, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {4, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    ID3D12Resource *src, *twin, *dst;
    if (FAILED(ID3D12Device_CreateHeap(device, &hd, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(device, heap, 0, &color, D3D12_RESOURCE_STATE_RENDER_TARGET,
            NULL, &IID_ID3D12Resource, (void **)&src)) ||
        FAILED(ID3D12Device_CreatePlacedResource(device, heap, 0, &color, D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
            NULL, &IID_ID3D12Resource, (void **)&twin)) || ID3D12Heap_Release(heap))
        return 7;
    color.Width = color.Height = 2 * SIDE;
    color.MipLevels = 2;
    color.SampleDesc.Count = 1;
    color.Flags = 0;
    color.Layout = D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE;
    if (FAILED(ID3D12Device_CreateReservedResource(device, &color, D3D12_RESOURCE_STATE_RESOLVE_DEST,
        NULL, &IID_ID3D12Resource, (void **)&dst)))
        return 8;
    count = 1;
    ID3D12Device_GetResourceTiling(device, dst, &total, NULL, &shape, &count, 3, &layout);
    if (total != 4 || shape.WidthInTexels != 128 || layout.StartTileIndexInOverallResource != 3)
        return 9;
    offset = 1;
    D3D12_TILED_RESOURCE_COORDINATE coord = {.Subresource = 3};
    ID3D12CommandQueue_UpdateTileMappings(queue, dst, 1, &coord, NULL, tiles, 1, NULL, &offset, &count, 0);
    ID3D12Heap_Release(tiles);
    ID3D12DescriptorHeap *views;
    D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &desc, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 10;
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = color.Format, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY,
        .Texture2DMSArray = {.FirstArraySlice = 1, .ArraySize = 1}};
    ID3D12Device_CreateRenderTargetView(device, src, &view, handle);
    const float pixel[4] = {1, 0, 1, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, handle, pixel, 0, NULL);
    const D3D12_RECT region[] = {{3, 5, 43, 37}, {0, 0, 0, 0}};
    const float green[4] = {0, 1, 0, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, handle, green, 2, region);
    D3D12_RESOURCE_BARRIER change = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {src, twin}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &change);
    ID3D12GraphicsCommandList_ResolveSubresource(list, dst, 3, twin, 1, color.Format);
    D3D12_RESOURCE_BARRIER copy = {.Transition = {dst, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
        D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &copy);
    D3D12_TEXTURE_COPY_LOCATION source = {.pResource = dst, .SubresourceIndex = 3};
    D3D12_TEXTURE_COPY_LOCATION output = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint.Footprint = {color.Format, SIDE, SIDE, 1, 256}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &output, 0, 0, 0, &source, NULL);
    if (!submit(2) || ID3D12Resource_Release(read) || FAILED(ID3D12Resource_Map(alias, 0, NULL, &q)) || !q)
        return 11;
    const UINT *pixels = q;
    for (UINT i = SIDE * SIDE; i < PAGE / 4; i++)
        if (pixels[i] != (0x12345678 ^ i))
            return 0xec000000u | i;
    for (UINT i = 0; i < SIDE * SIDE; i++)
        if (pixels[i] != (i % SIDE >= 3 && i % SIDE < 43 && i / SIDE >= 5 && i / SIDE < 37
                          ? 0xff00ff00u : 0xffff00ffu))
            return 0xee000000u | i;
    ID3D12Resource_Unmap(alias, 0, NULL);

    if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 12;
    if (FAILED(ID3D12Resource_Map(b, 0, NULL, &p)) || !p)
        return 15;
    for (UINT i = 0; i < PAGE / 4; i++)
        ((UINT *)p)[i] = 0x87654321u ^ i;
    ID3D12Resource_Unmap(b, 0, NULL);
    copy.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
    copy.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &copy);
    ID3D12GraphicsCommandList_CopyTiles(list, dst, &coord, &one, b, 0,
        D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE);
    copy.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
    copy.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &copy);
    ID3D12GraphicsCommandList_CopyTiles(list, dst, &coord, &one, alias, 0,
        D3D12_TILE_COPY_FLAG_SWIZZLED_TILED_RESOURCE_TO_LINEAR_BUFFER);
    if (!submit(3) || FAILED(ID3D12Resource_Map(alias, 0, NULL, &q)) || !q)
        return 14;
    pixels = q;
    for (UINT y = 0; y < SIDE; y++)
        for (UINT x = 0; x < SIDE; x++) {
            UINT i = y * shape.WidthInTexels + x;
            if (pixels[i] != (0x87654321u ^ i))
                return 0xed000000u | i;
        }
    ID3D12Resource_Unmap(alias, 0, NULL);
    ID3D12Resource_Release(alias);
    ID3D12Resource_Release(b);
    ID3D12Resource_Release(src);
    ID3D12Resource_Release(twin);
    ID3D12Resource_Release(dst);
    ID3D12Resource_Release(sparse);
    ID3D12DescriptorHeap_Release(views);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Fence_Release(fence);
    return ID3D12Device_Release(device) ? 13 : 0x1204a11a;
}
