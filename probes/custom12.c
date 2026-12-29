#include "small12.h"

// Custom heaps with the properties of the usual types: programs ask for them to
// read back with cached pages. Bytes go up, through a local buffer, and back.
enum { WORDS = 64 };

static HRESULT make(D3D12_CPU_PAGE_PROPERTY page, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {D3D12_HEAP_TYPE_CUSTOM, page, D3D12_MEMORY_POOL_L0, 1, 1};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = WORDS * 4, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_HEAP_PROPERTIES got;
    const HRESULT hr = ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
    if (FAILED(hr))
        return hr;
    if (FAILED(ID3D12Resource_GetHeapProperties(*out, &got, NULL)) || got.Type != heap.Type ||
        got.CPUPageProperty != page || got.MemoryPoolPreference != heap.MemoryPoolPreference)
        return E_FAIL;
    return S_OK;
}

uint64_t entry(void) {
    ID3D12Resource *upload, *cached, *local, *read, *image;
    void *mapped;
    (void)desc;
    if (FAILED(start()) || FAILED(make(D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)))
        return 1;
    if (FAILED(make(D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_RESOURCE_STATE_GENERIC_READ, &cached)))
        return 2;
    if (FAILED(make(D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_RESOURCE_STATE_COPY_DEST, &local)))
        return 3;
    if (FAILED(make(D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_RESOURCE_STATE_COPY_DEST, &read)))
        return 4;
    const D3D12_HEAP_PROPERTIES heap = {D3D12_HEAP_TYPE_CUSTOM, D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_MEMORY_POOL_L0, 1, 1};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 8, .Height = 8,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
    D3D12_HEAP_PROPERTIES got;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&image)) ||
        FAILED(ID3D12Resource_GetHeapProperties(image, &got, NULL)) || got.Type != heap.Type ||
        got.CPUPageProperty != heap.CPUPageProperty)
        return 5;
    ID3D12Resource *const sources[] = {upload, cached};
    for (UINT s = 0; s < 2; ++s) {
        if (FAILED(ID3D12Resource_Map(sources[s], 0, NULL, &mapped)))
            return 6;
        for (UINT i = 0; i < WORDS; ++i)
            ((volatile UINT *)mapped)[i] = (s + 1) << 16 | i;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, local, s * WORDS * 2, sources[s], 0, WORDS * 2);
    }
    transition(list, local, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, local, 0, WORDS * 4);
    const UINT *results = finish(read);
    if (!results)
        return 7;
    for (UINT i = 0; i < WORDS; ++i)
        if (results[i] != ((i / (WORDS / 2) + 1) << 16 | i % (WORDS / 2)))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i];
    return 0x5120100c;
}
