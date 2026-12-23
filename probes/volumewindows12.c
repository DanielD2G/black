#include "resourcecases12.h"
#include "dxil/resourceviews.h"

uint64_t entry(void) {
    ID3D12Resource *image, *read;
    ID3D12DescriptorHeap *heap;
    D3D12_DESCRIPTOR_HEAP_DESC hd = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 2,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D, .Width = 16, .Height = 16,
        .DepthOrArraySize = 16, .MipLevels = 2, .Format = DXGI_FORMAT_R32_FLOAT, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    if (!start() || !staging(D3D12_HEAP_TYPE_READBACK, 1, &read) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &hd, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &props, 0, &tex, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            NULL, &IID_ID3D12Resource, (void **)&image)))
        return 1;
    D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2, 0, 0, 0};
    D3D12_ROOT_PARAMETER param = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        .DescriptorTable = {1, &range}};
    D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 1, .pParameters = &param};
    ID3D12RootSignature *root = root_signature(&signature);
    D3D12_COMPUTE_PIPELINE_STATE_DESC desc = {.pRootSignature = root, .CS = {volume_cs, sizeof(volume_cs)}};
    ID3D12PipelineState *pso;
    if (!root || FAILED(ID3D12Device_CreateComputePipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 2;
    D3D12_CPU_DESCRIPTOR_HANDLE cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = tex.Format, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D,
        .Texture3D = {.MipSlice = 1, .FirstWSlice = 1, .WSize = 3}};
    ID3D12Device_CreateUnorderedAccessView(device, image, NULL, &view, cpu);
    D3D12_CPU_DESCRIPTOR_HANDLE second = {cpu.ptr + ID3D12Device_GetDescriptorHandleIncrementSize(device, hd.Type)};
    view.Texture3D.FirstWSlice = 2;
    view.Texture3D.WSize = 4;
    ID3D12Device_CreateUnorderedAccessView(device, image, NULL, &view, second);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    const float clear[4] = {17, 0, 0, 0};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu, cpu, image, clear, 0, NULL);
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {image}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    ID3D12GraphicsCommandList_SetPipelineState(list, pso);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, gpu);
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 4);
    transition(image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = image, .SubresourceIndex = 1};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint.Footprint = {tex.Format, 8, 8, 8, 256}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    float *p;
    if (!submit(1) || FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 3;
    for (UINT z = 0; z < 8; z++)
        for (UINT y = 0; y < 8; y++)
            for (UINT x = 0; x < 8; x++) {
                float expected = x & 1 ? (z == 1 ? 17 : z >= 2 && z < 6 ? 4000 + z - 2 : 0)
                                       : (z >= 1 && z < 4 ? 300 + z - 1 : 0);
                UINT i = (8 * z + y) * 64 + x;
                if (p[i] != expected)
                    return 0xec000000u | i;
            }
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(image);
    ID3D12Resource_Release(read);
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    return finish(0x1204a11d);
}
