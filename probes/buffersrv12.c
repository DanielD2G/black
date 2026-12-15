#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D12_SHADER_RESOURCE_VIEW_DESC) == 40 &&
                   offsetof(D3D12_SHADER_RESOURCE_VIEW_DESC, Buffer) == 16 &&
                   offsetof(ID3D12DeviceVtbl, CopyDescriptors) == 23 * 8,
               "D3D12 buffer SRV Win64 ABI");

enum { BYTES = 65536 };

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12Resource *resource;
    ID3D12DescriptorHeap *heap[2];
    const D3D12_HEAP_PROPERTIES upload = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_DESC buffer = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &upload, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&resource)))
        return 1;
    const D3D12_DESCRIPTOR_HEAP_TYPE type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, type);
    D3D12_CPU_DESCRIPTOR_HANDLE handles[2][4];
    for (UINT i = 0; i < 2; ++i) {
        D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = type, .NumDescriptors = 4,
            .Flags = i ? D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE : D3D12_DESCRIPTOR_HEAP_FLAG_NONE};
        if (!step || FAILED(ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap,
                                                             (void **)&heap[i])))
            return 2;
        D3D12_CPU_DESCRIPTOR_HANDLE start = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap[i]);
        for (UINT j = 0; j < 4; ++j)
            handles[i][j].ptr = start.ptr + step * j;
    }
    D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {0, BYTES / 4, 0, D3D12_BUFFER_SRV_FLAG_RAW}};
#ifdef BLACK_SRV_OOB
    srv.Buffer.FirstElement = 4;
#endif
    ID3D12Device_CreateShaderResourceView(dev, resource, &srv, handles[0][0]);
    srv.Format = DXGI_FORMAT_UNKNOWN;
    srv.Buffer = (D3D12_BUFFER_SRV){1, BYTES / 16 - 1, 16, D3D12_BUFFER_SRV_FLAG_NONE};
    ID3D12Device_CreateShaderResourceView(dev, resource, &srv, handles[0][1]);
    srv.Format = DXGI_FORMAT_R32_FLOAT;
    srv.Buffer = (D3D12_BUFFER_SRV){BYTES / 4 - 1, 1, 0, D3D12_BUFFER_SRV_FLAG_NONE};
    ID3D12Device_CreateShaderResourceView(dev, resource, &srv, handles[0][2]);
    const UINT64 addr = ID3D12Resource_GetGPUVirtualAddress(resource);
    if (!addr)
        return 4;
    const D3D12_CONSTANT_BUFFER_VIEW_DESC cbv = {addr + BYTES - 256, 256};
    ID3D12Device_CreateConstantBufferView(dev, &cbv, handles[0][3]);
#ifdef BLACK_CBV_INVALID
    const D3D12_CONSTANT_BUFFER_VIEW_DESC empty = {0, 256};
#else
    const D3D12_CONSTANT_BUFFER_VIEW_DESC empty = {0, 0};
#endif
    ID3D12Device_CreateConstantBufferView(dev, &empty, handles[0][3]);
#ifdef BLACK_DESCRIPTOR_BENCH
    for (UINT i = 0; i < 50000; ++i) {
        UINT count = (i & 3) + 1;
        ID3D12Device_CopyDescriptorsSimple(dev, count, handles[1][4 - count], handles[0][0], type);
    }
#endif
    ID3D12Device_CopyDescriptorsSimple(dev, 4, handles[1][0], handles[0][0], type);
    const UINT sizes[] = {2, 1};
    const D3D12_CPU_DESCRIPTOR_HANDLE to[] = {handles[1][2], handles[1][0]};
    const D3D12_CPU_DESCRIPTOR_HANDLE from[] = {handles[0][1], handles[0][2], handles[0][0]};
    ID3D12Device_CopyDescriptors(dev, 2, to, sizes, 3, from, NULL, type);
    ID3D12Device_CopyDescriptors(dev, 3, handles[1], NULL, 2, from, sizes, type);
    if (ID3D12Resource_Release(resource) || ID3D12DescriptorHeap_Release(heap[0]) ||
        ID3D12DescriptorHeap_Release(heap[1]) || ID3D12Device_Release(dev))
        return 3;
    return 0xb5120003;
}
