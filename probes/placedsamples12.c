#include "small12.h"

// A large multisampled target that asks for the small alignment and is then placed
// without one, as Forza Horizon 4 does. Two of them share a heap.
uint64_t entry(void) {
    const D3D12_DESCRIPTOR_HEAP_TYPE RTV = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
    D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 1920, .Height = 1080,
        .Alignment = 65536, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {4, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    static const FLOAT colors[2][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}};
    static const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    ID3D12DescriptorHeap *views;
    ID3D12Resource *drawn[2], *flat[2], *read;
    ID3D12Heap *heap;
    (void)desc;
    if (FAILED(start()) || FAILED(heap_of(RTV, 2, FALSE, &views)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 2048, &read)))
        return 1;
    const D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &what);
    if (info.Alignment != 65536 || info.SizeInBytes < 1920 * 1080 * 16 || info.SizeInBytes > UINT64_C(1) << 30)
        return UINT64_C(0xa110) << 48 | info.SizeInBytes;
    const D3D12_HEAP_DESC both = {2 * info.SizeInBytes, local, 0, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    if (FAILED(ID3D12Device_CreateHeap(dev, &both, &IID_ID3D12Heap, (void **)&heap)))
        return 2;
    what.Alignment = 0;
    D3D12_RESOURCE_DESC single = what;
    single.SampleDesc.Count = 1;
    for (UINT i = 0; i < 2; ++i) {
        if (FAILED(ID3D12Device_CreatePlacedResource(dev, heap, i * info.SizeInBytes, &what,
                D3D12_RESOURCE_STATE_RENDER_TARGET, NULL, &IID_ID3D12Resource, (void **)&drawn[i])) ||
            FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &single, D3D12_RESOURCE_STATE_RESOLVE_DEST,
                NULL, &IID_ID3D12Resource, (void **)&flat[i])))
            return 3 + i;
        ID3D12Device_CreateRenderTargetView(dev, drawn[i], NULL, slot_of(views, RTV, i));
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, slot_of(views, RTV, i), colors[i], 0, NULL);
    }
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_BOX last = {1916, 1079, 0, 1920, 1080, 1};
        transition(list, drawn[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
        ID3D12GraphicsCommandList_ResolveSubresource(list, flat[i], 0, drawn[i], 0, what.Format);
        transition(list, flat[i], D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION
            from = {flat[i], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {512 * i,
                {DXGI_FORMAT_R8G8B8A8_UNORM, 4, 1, 1, 256}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, &last);
    }
    const UINT *pixels = finish(read);
    if (!pixels)
        return 5;
    for (UINT i = 0; i < 2; ++i)
        if (pixels[128 * i + 3] != (i ? 0xff00ff00 : 0xff0000ff))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | pixels[128 * i + 3];
    return 0x5120100d;
}
