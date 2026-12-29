#include "small12.h"

// A clear through a view of another format writes the bytes of that view, on the lines of
// one dimension as well as on images of two.
enum { LINES = 3, LAYERS = 2, WIDTH = 64, ROW = 512 };

static HRESULT line(UINT layers, D3D12_RESOURCE_FLAGS flags, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE1D, .Width = WIDTH, .Height = 1,
        .DepthOrArraySize = layers, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_TYPELESS, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

static UINT texel(UINT i) { return (4 * i + 1) | (4 * i + 2) << 8 | (4 * i + 3) << 16 | (4 * i + 4) << 24; }

uint64_t entry(void) {
    ID3D12DescriptorHeap *targets;
    ID3D12Resource *read, *images[LINES];
    (void)desc;
    if (FAILED(start()) || FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, LINES * LAYERS, FALSE, &targets)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, LINES * LAYERS * ROW, &read)) ||
        FAILED(line(LAYERS, D3D12_RESOURCE_FLAG_NONE, &images[0])) ||
        FAILED(line(1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, &images[1])) ||
        FAILED(line(1, D3D12_RESOURCE_FLAG_NONE, &images[2])))
        return 1;
    for (UINT i = 0; i < LINES * LAYERS; ++i) {
        const UINT image = i / LAYERS, layer = i % LAYERS;
        if (image && layer)
            continue;
        D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = DXGI_FORMAT_R8G8B8A8_UINT,
                                              .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1D};
        if (!image) {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1DARRAY;
            view.Texture1DArray = (D3D12_TEX1D_ARRAY_RTV){0, layer, 1};
        }
        const D3D12_CPU_DESCRIPTOR_HANDLE at = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, i);
        const float color[] = {4 * i + 1, 4 * i + 2, 4 * i + 3, 4 * i + 4};
        ID3D12Device_CreateRenderTargetView(dev, images[image], &view, at);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, at, color, 0, NULL);
        // The second clear covers only some texels.
        const D3D12_RECT some = {8, 0, 16, 1};
        const float ones[] = {255, 255, 255, 255};
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, at, ones, 1, &some);
    }
    for (UINT i = 0; i < LINES * LAYERS; ++i) {
        const UINT image = i / LAYERS, layer = i % LAYERS;
        if (image && layer)
            continue;
        if (!layer)
            transition(list, images[image], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION
            from = {images[image], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = layer}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                  {.PlacedFootprint = {i * ROW, {DXGI_FORMAT_R8G8B8A8_UINT, WIDTH, 1, 1, ROW}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    const UINT *results = finish(read);
    if (!results)
        return 2;
    for (UINT i = 0; i < LINES * LAYERS; ++i)
        for (UINT x = 0; x < WIDTH && !(i / LAYERS && i % LAYERS); ++x)
            if (results[i * ROW / 4 + x] != (x >= 8 && x < 16 ? 0xffffffff : texel(i)))
                return UINT64_C(0xbad) << 48 | (UINT64)(i << 8 | x) << 32 | results[i * ROW / 4 + x];
    return 0x5120101e;
}
