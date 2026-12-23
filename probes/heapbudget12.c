// Two virtual texture heaps may already consume 2 GiB of GPU addresses.
// A small committed upload must still have its own backing and mapping.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

uint64_t entry(void) {
    ID3D12Device5 *device;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device5, (void **)&device)))
        return 1;
    D3D12_HEAP_DESC heap = {.SizeInBytes = 1ull << 30,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_DENY_BUFFERS};
    ID3D12Heap *ranges[2];
    for (unsigned i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device5_CreateHeap(device, &heap, &IID_ID3D12Heap, (void **)&ranges[i])))
            return 2;
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Alignment = 65536,
        .Width = 1024, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    for (unsigned i = 0; i < 8; ++i) {
        ID3D12Resource *r;
        HRESULT hr = ID3D12Device5_CreateCommittedResource1(device, &props, 0, &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ, NULL, NULL, &IID_ID3D12Resource, (void **)&r);
        if (FAILED(hr)) return (uint32_t)hr;
        volatile UINT *map;
        if (FAILED(ID3D12Resource_Map(r, 0, NULL, (void **)&map))) return 3;
        map[0] = 42 + i;
        map[255] = i;
        if (map[0] - map[255] != 42) return 4;
        ID3D12Resource_Unmap(r, 0, NULL);
        if (ID3D12Resource_Release(r)) return 5;
    }
    if (ID3D12Heap_Release(ranges[0]) || ID3D12Heap_Release(ranges[1])) return 6;
    return ID3D12Device5_Release(device) ? 7 : 0x12000800;
}
