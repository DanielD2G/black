#include "small12.h"

// ClearUnorderedAccessView on some layers of one mip, and on rectangles of formats
// that Black's own clear shader does not write.
enum { SIDE = 16, LAYERS = 4, MIPS = 2, PARTS = 2 * LAYERS * MIPS, PART = 256 * SIDE };

static HRESULT texture(DXGI_FORMAT format, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = LAYERS, .MipLevels = MIPS, .Format = format, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    return ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    static const union { FLOAT f[4]; UINT u[4]; } halves = {{0.5f, 1, 2, -1}}, words = {.u = {0x01234567, 2, 3, 4}},
                                                  more = {.u = {0x89abcdef, 0, 0, 0}};
    static const D3D12_RECT corners[] = {{0, 0, 3, 2}, {SIDE - 1, SIDE - 2, SIDE, SIDE}};
    const D3D12_DESCRIPTOR_HEAP_TYPE kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    const DXGI_FORMAT formats[] = {DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_UINT};
    ID3D12Resource *images[2], *read;
    ID3D12DescriptorHeap *visible, *plain;
    (void)desc;
    if (FAILED(start()) || FAILED(texture(formats[0], &images[0])) || FAILED(texture(formats[1], &images[1])) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, PARTS * PART, &read)) || FAILED(heap_of(kind, 6, TRUE, &visible)) ||
        FAILED(heap_of(kind, 6, FALSE, &plain)))
        return 1;
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
    static const struct {
        UINT image, mip, first, count;
        const UINT *values;
        UINT rects;
    } clears[] = {
        {0, 1, 1, 2, halves.u, 0},                // Two layers of the small mip.
        {0, 0, 3, 1, halves.u, 2},                // The rest of this layer stays zero.
        {1, 0, 0, UINT32_MAX, words.u, 0},        // Every layer,
        {1, 0, 2, UINT32_MAX, more.u, 2},         // and then parts of the last two.
        {1, 1, 2, 1, more.u, 1},
    };
    for (UINT i = 0; i < sizeof(clears) / sizeof(*clears); ++i) {
        const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = formats[clears[i].image],
            .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {.MipSlice = clears[i].mip,
                .FirstArraySlice = clears[i].first, .ArraySize = clears[i].count}};
        ID3D12Resource *image = images[clears[i].image];
        const D3D12_CPU_DESCRIPTOR_HANDLE cpu = slot_of(plain, kind, i);
        ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &view, slot_of(visible, kind, i));
        ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &view, cpu);
        if (clears[i].image)
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, gpu, cpu, image, clears[i].values,
                                                                   clears[i].rects, corners);
        else
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu, cpu, image, (const FLOAT *)clears[i].values,
                                                                    clears[i].rects, corners);
        gpu.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, kind);
    }
    for (UINT i = 0; i < PARTS; ++i) {
        const UINT image = i / (LAYERS * MIPS), sub = i % (LAYERS * MIPS), side = SIDE >> sub % MIPS;
        const D3D12_TEXTURE_COPY_LOCATION from = {images[image], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = sub}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {(UINT64)i * PART,
                {formats[image], side, side, 1, 256}}}};
        if (!sub)
            transition(list, images[image], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    const UINT *texels = finish(read);
    if (!texels)
        return 2;
    for (UINT i = 0; i < PARTS; ++i) {
        const UINT image = i / (LAYERS * MIPS), layer = i % (LAYERS * MIPS) / MIPS, mip = i % MIPS, side = SIDE >> mip;
        for (UINT y = 0; y < side; ++y)
            for (UINT x = 0; x < side; ++x) {
                const int start_corner = x < 3 && y < 2, corner = start_corner || (x >= SIDE - 1 && y >= SIDE - 2);
                const UINT *at = texels + (i * PART + y * 256) / 4 + x * (image ? 1 : 2);
                if (image) {
                    const UINT wanted = mip ? (layer == 2 && start_corner ? more.u[0] : 0) : layer >= 2 && corner ? more.u[0] : words.u[0];
                    if (*at != wanted)
                        return UINT64_C(0xbad) << 48 | (UINT64)(i << 8 | y << 4 | x) << 32 | *at;
                } else {
                    const int hit = mip ? layer == 1 || layer == 2 : layer == 3 && corner;
                    if (at[0] != (hit ? 0x3c003800u : 0) || at[1] != (hit ? 0xbc004000u : 0))
                        return UINT64_C(0xbad) << 48 | (UINT64)(i << 8 | y << 4 | x) << 32 | at[0];
                }
            }
    }
    return 0x51201015;
}
