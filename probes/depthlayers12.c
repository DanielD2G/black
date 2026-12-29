#include "small12.h"

// Copies out of a depth array whose layers are cleared one by one: the whole
// resource into a color array, and the stencil plane of its last layer.
uint64_t entry(void) {
    const D3D12_DESCRIPTOR_HEAP_TYPE DSV = D3D12_DESCRIPTOR_HEAP_TYPE_DSV;
    static const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    static const DXGI_FORMAT formats[] = {DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_R32_FLOAT};
    static const float depths[2] = {0.25f, 0.75f};
    ID3D12DescriptorHeap *views;
    ID3D12Resource *images[3], *read;
    (void)desc;
    if (FAILED(start()) || FAILED(heap_of(DSV, 4, FALSE, &views)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 2048, &read)))
        return 1;
    for (UINT i = 0; i < 3; ++i) {
        const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 16, .Height = 16,
            .DepthOrArraySize = 2, .MipLevels = 1, .Format = formats[i], .SampleDesc = {1, 0},
            .Flags = i < 2 ? D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL : D3D12_RESOURCE_FLAG_NONE};
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &what,
                i < 2 ? D3D12_RESOURCE_STATE_DEPTH_WRITE : D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                &IID_ID3D12Resource, (void **)&images[i])))
            return 2 + i;
        for (UINT layer = 0; i < 2 && layer < 2; ++layer) {
            const D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = formats[i],
                .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {0, layer, 1}};
            const D3D12_CPU_DESCRIPTOR_HANDLE at = slot_of(views, DSV, 2 * i + layer);
            ID3D12Device_CreateDepthStencilView(dev, images[i], &view, at);
            ID3D12GraphicsCommandList_ClearDepthStencilView(list, at,
                D3D12_CLEAR_FLAG_DEPTH | (i ? D3D12_CLEAR_FLAG_STENCIL : 0), depths[layer], (UINT8)(0x51 + layer), 0, NULL);
        }
    }
    transition(list, images[0], D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(list, images[1], D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyResource(list, images[2], images[0]);
    transition(list, images[2], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    // The last texel row of each color layer, then of the depth and stencil of the second layer.
    static const struct { UINT image, sub; DXGI_FORMAT format; UINT wanted; } reads[] = {
        {2, 0, DXGI_FORMAT_R32_TYPELESS, 0x3e800000}, {2, 1, DXGI_FORMAT_R32_TYPELESS, 0x3f400000},
        {1, 1, DXGI_FORMAT_R32_TYPELESS, 0x3f400000}, {1, 3, DXGI_FORMAT_R8_TYPELESS, 0x52525252}};
    for (UINT i = 0; i < 4; ++i) {
        const D3D12_BOX last = {0, 15, 0, 16, 16, 1};
        const D3D12_TEXTURE_COPY_LOCATION
            from = {images[reads[i].image], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = reads[i].sub}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {512 * i,
                {reads[i].format, 16, 1, 1, 256}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, &last);
    }
    const UINT *texels = finish(read);
    if (!texels)
        return 5;
    for (UINT i = 0; i < 4; ++i)
        if (texels[128 * i + 3] != reads[i].wanted)
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | texels[128 * i + 3];
    return 0x5120100f;
}
