#include "small12.h"

// A null image and a null buffer both read zero. The shader adds a marker
// so that an untouched output is not enough to pass.
uint64_t entry(void) {
    (void)desc;
    const D3D12_DESCRIPTOR_HEAP_TYPE views = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    const D3D12_DESCRIPTOR_RANGE ranges[] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 2, 0, 0, 0},
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 2}};
    const D3D12_ROOT_PARAMETER table = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        .DescriptorTable = {2, ranges}};
    const D3D12_ROOT_SIGNATURE_DESC sig = {1, &table, 0, NULL, 0};
    const DXGI_FORMAT format = DXGI_FORMAT_R32_UINT;
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 1, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *result, *out;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    ID3DBlob *blob;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &out)) || FAILED(heap_of(views, 3, TRUE, &heap)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            NULL, &IID_ID3D12Resource, (void **)&result)) ||
        FAILED(D3D12SerializeRootSignature(&sig, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
            &IID_ID3D12RootSignature, (void **)&root)))
        return 1;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = root, .CS = {nullviews_cs, sizeof(nullviews_cs)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&pso)))
        return 2;
    const D3D12_SHADER_RESOURCE_VIEW_DESC texture = {.Format = format, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1},
        words = {.Format = format, .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Buffer.NumElements = 4};
    ID3D12Device_CreateShaderResourceView(dev, NULL, &texture, slot_of(heap, views, 0));
    ID3D12Device_CreateShaderResourceView(dev, NULL, &words, slot_of(heap, views, 1));
    ID3D12Device_CreateUnorderedAccessView(dev, result, NULL, NULL, slot_of(heap, views, 2));
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pso);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap));
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    transition(list, result, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {result, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {out, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0, {format, 1, 1, 1, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    const UINT *value = finish(out);
    return value ? *value : 3;
}
