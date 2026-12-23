#include "resourcecases12.h"

static void map(ID3D12Resource *r, D3D12_TILED_RESOURCE_COORDINATE coord, ID3D12Heap *heap, UINT page) {
    UINT count = 1;
    D3D12_TILE_RANGE_FLAGS flag = heap ? D3D12_TILE_RANGE_FLAG_NONE : D3D12_TILE_RANGE_FLAG_NULL;
    ID3D12CommandQueue_UpdateTileMappings(queue, r, 1, &coord, NULL, heap, 1, &flag, &page, &count, 0);
}

uint64_t entry(void) {
    ID3D12Resource *a, *b, *upload, *read;
    ID3D12Heap *heap;
    D3D12_HEAP_DESC hd = {.SizeInBytes = 2 * PAGE, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT};
    if (!start() || !staging(D3D12_HEAP_TYPE_UPLOAD, 2, &upload) || !staging(D3D12_HEAP_TYPE_READBACK, 4, &read) ||
        FAILED(ID3D12Device_CreateHeap(device, &hd, &IID_ID3D12Heap, (void **)&heap)))
        return 1;
    D3D12_RESOURCE_DESC big = buffer;
    big.Width = (UINT64)PAGE * 65537;
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 16384, .Height = 16384,
        .DepthOrArraySize = 2, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE};
    if (FAILED(ID3D12Device_CreateReservedResource(device, &big, D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)&a)) ||
        FAILED(ID3D12Device_CreateReservedResource(device, &tex, D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)&b)))
        return 2;
    UINT n = 0;
    ID3D12Device_GetResourceTiling(device, a, &n, NULL, NULL, NULL, 0, NULL);
    if (n != 65537 || ID3D12Resource_GetDesc(a).Width != big.Width)
        return 3;
    ID3D12Device_GetResourceTiling(device, b, &n, NULL, NULL, NULL, 0, NULL);
    if (n != 32768)
        return 4;
    D3D12_TILED_RESOURCE_COORDINATE high = {.X = 65536};
    D3D12_TILED_RESOURCE_COORDINATE last = {.X = 127, .Y = 127, .Subresource = 1};
    map(a, high, heap, 1);
    map(b, last, heap, 0);
    UINT *p;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&p)))
        return 5;
    for (UINT i = 0; i < PAGE / 2; i++)
        p[i] = 0x1aee0000 ^ i;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TILE_REGION_SIZE one = {.NumTiles = 1};
    ID3D12GraphicsCommandList_CopyTiles(list, a, &high, &one, upload, 0, D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE);
    ID3D12GraphicsCommandList_CopyTiles(list, b, &last, &one, upload, PAGE, D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE);
    transition(a, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(b, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    if (!submit(1) || FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 6;
    map(a, high, NULL, 0);
    D3D12_TILED_RESOURCE_COORDINATE moved = {.X = 65535};
    map(a, moved, heap, 1);
    ID3D12Heap_Release(heap);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, a, big.Width - 2 * PAGE, 2 * PAGE);
    ID3D12GraphicsCommandList_CopyTiles(list, b, &last, &one, read, 2 * PAGE, D3D12_TILE_COPY_FLAG_NONE);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = b, .SubresourceIndex = 1};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {.Offset = 3 * PAGE, .Footprint = {tex.Format, 4, 2, 1, 256}}};
    D3D12_BOX box = {16254, 16259, 0, 16258, 16261, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, &box);
    if (!submit(2) || FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 7;
    for (UINT i = 0; i < PAGE / 4; i++) {
        if (p[i] != (0x1aee0000u ^ i) || p[i + PAGE / 4] || p[i + PAGE / 2] != (0x1aee0000u ^ (i + PAGE / 4)))
            return 0xeb000000u | i;
    }
    for (UINT y = 0; y < 2; y++) {
        const UINT *row = p + 3 * PAGE / 4 + 64 * y;
        UINT offset = PAGE / 4 + (y + 3) * 128;
        if (row[0] || row[1] || row[2] != (0x1aee0000u ^ offset) || row[3] != (0x1aee0000u ^ (offset + 1)))
            return 0xeb010000u | y;
    }
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(a);
    ID3D12Resource_Release(b);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(upload);
    return finish(0x1204a11c);
}
