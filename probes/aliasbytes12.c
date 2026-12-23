#include "resourcecases12.h"

static void exchange(ID3D12Resource *a, ID3D12Resource *b) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {a, b}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

uint64_t entry(void) {
    ID3D12Resource *a, *b, *upload, *read;
    ID3D12Heap *heap;
    D3D12_HEAP_DESC hd = {.SizeInBytes = PAGE * 2, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    if (!start() || !staging(D3D12_HEAP_TYPE_UPLOAD, 2, &upload) || !staging(D3D12_HEAP_TYPE_READBACK, 2, &read) ||
        FAILED(ID3D12Device_CreateHeap(device, &hd, &IID_ID3D12Heap, (void **)&heap)))
        return 1;
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 128, .Height = 256,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
    if (FAILED(ID3D12Device_CreatePlacedResource(device, heap, 0, &tex, D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)&a)))
        return 2;
    tex.Width = 64;
    tex.Format = DXGI_FORMAT_R32_UINT;
    if (FAILED(ID3D12Device_CreatePlacedResource(device, heap, PAGE, &tex, D3D12_RESOURCE_STATE_COPY_SOURCE,
        NULL, &IID_ID3D12Resource, (void **)&b)) || ID3D12Heap_Release(heap))
        return 3;
    UINT *p;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&p)))
        return 4;
    for (UINT i = 0; i < PAGE / 2; i++)
        p[i] = 0x7fc0dead ^ i;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION linear = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint.Footprint = {DXGI_FORMAT_R8G8B8A8_UNORM, 128, 256, 1, 512}};
    D3D12_TEXTURE_COPY_LOCATION first = {.pResource = a}, second = {.pResource = b};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &first, 0, 0, 0, &linear, NULL);
    exchange(a, b);
    linear.pResource = read;
    linear.PlacedFootprint.Footprint = (D3D12_SUBRESOURCE_FOOTPRINT){tex.Format, 64, 256, 1, 256};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &linear, 0, 0, 0, &second, NULL);
    transition(b, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
    linear.pResource = upload;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &second, 0, 0, 0, &linear, NULL);
    exchange(b, a);
    transition(a, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    linear.pResource = read;
    linear.PlacedFootprint.Offset = PAGE;
    linear.PlacedFootprint.Footprint = (D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM, 128, 128, 1, 512};
    D3D12_BOX box = {0, 128, 0, 128, 256, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &linear, 0, 0, 0, &first, &box);
    if (!submit(1) || FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 5;
    for (UINT i = 0; i < PAGE / 2; i++)
        if (p[i] != (0x7fc0deadu ^ (i ^ (PAGE / 4))))
            return 0xea000000u | i;
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(a);
    ID3D12Resource_Release(b);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(upload);
    return finish(0x1204a11b);
}
