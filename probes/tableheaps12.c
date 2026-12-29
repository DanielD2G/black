// Two visible rings, a larger CPU heap, and the last descriptor of each.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev))) return 1;
    UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, 0);
    ID3D12DescriptorHeap *heaps[4];
    D3D12_CPU_DESCRIPTOR_HANDLE last[4];
    const UINT sizes[] = {1000000, 1000000, 100000, 1100000};
    for (UINT i = 0; i < 4; ++i) {
        D3D12_DESCRIPTOR_HEAP_DESC d = {0, sizes[i], i < 2, 0};
        HRESULT hr = ID3D12Device_CreateDescriptorHeap(dev, &d, &IID_ID3D12DescriptorHeap, (void **)&heaps[i]);
        if (FAILED(hr)) return (UINT)hr;
        last[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[i]);
        last[i].ptr += step * (sizes[i] - 1);
    }
    D3D12_SHADER_RESOURCE_VIEW_DESC null_view = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Texture2D.MipLevels = 1};
    ID3D12Device_CreateShaderResourceView(dev, NULL, &null_view, last[3]);
    for (UINT i = 0; i < 3; ++i)
        ID3D12Device_CopyDescriptorsSimple(dev, 1, last[2-i], last[i ? 2 : 3], 0);
    return 0x12340004;
}
