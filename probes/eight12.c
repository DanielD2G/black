#include "small12.h"

// Samples 3 and 7 are yellow. Their average over the whole pixel is a quarter.
// Read the last sample and its position again through a multisampled SRV.
uint64_t entry(void) {
    static const float triangle[3][8] = {{-1, 3, 0, 1}, {3, -1, 0, 1}, {-1, -1, 0, 1}};
    static const float black[4] = {0};
    const DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
    const D3D12_DESCRIPTOR_HEAP_TYPE views = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    ID3D12DescriptorHeap *targets, *heap;
    ID3D12Resource *ms, *flat, *check, *out, *vertices;
    ID3D12PipelineState *paint, *read;
    ID3D12RootSignature *root;
    ID3DBlob *blob;
    void *mapped;
    if (FAILED(start()))
        return 1;
    const DXGI_FORMAT formats[] = {format, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_D32_FLOAT};
    for (UINT i = 0; i < 4; ++i) {
        D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS q = {.Format = formats[i], .SampleCount = 8};
        if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS, &q, sizeof(q))) ||
            !q.NumQualityLevels)
            return 10 + i;
    }
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {8, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &image, rt, NULL, &IID_ID3D12Resource, (void **)&ms)) ||
        ID3D12Resource_GetDesc(ms).SampleDesc.Count != 8 || FAILED(target(&flat)) || FAILED(target(&check)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2, FALSE, &targets)) || FAILED(heap_of(views, 1, TRUE, &heap)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 32768, &out)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(triangle), &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 2;
    for (UINT i = 0; i < sizeof(triangle) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)triangle)[i];
    const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
    const D3D12_ROOT_PARAMETER param = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range}};
    const D3D12_ROOT_SIGNATURE_DESC sig = {1, &param, 0, NULL, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    if (FAILED(D3D12SerializeRootSignature(&sig, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
            &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.SampleDesc.Count = 8;
    desc.SampleMask = 0x88;
    desc.PS = (D3D12_SHADER_BYTECODE){paint8_ps, sizeof(paint8_ps)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&paint)))
        return 4;
    desc.SampleDesc.Count = 1;
    desc.SampleMask = UINT_MAX;
    desc.PS = (D3D12_SHADER_BYTECODE){eight_ps, sizeof(eight_ps)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&read)))
        return 5;
    const D3D12_CPU_DESCRIPTOR_HANDLE a = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0),
        b = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1);
    ID3D12Device_CreateRenderTargetView(dev, ms, NULL, a);
    ID3D12Device_CreateRenderTargetView(dev, check, NULL, b);
    ID3D12Device_CreateShaderResourceView(dev, ms, NULL, slot_of(heap, views, 0));
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(triangle), sizeof(*triangle)};
    view_all();
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, a, black, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &a, FALSE, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, paint);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    transition(list, ms, rt, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    transition(list, flat, rt, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, flat, 0, ms, 0, format);
    transition(list, flat, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(list, ms, D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &b, FALSE, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, read);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap));
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    read_target(check, out);
    const D3D12_TEXTURE_COPY_LOCATION from = {flat, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {out, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {16384, {format, 64, 64, 1, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    const UINT *pixels = finish(out);
    if (!pixels)
        return 6;
    for (UINT i = 0; i < 4096; ++i) {
        if (!close_to(pixels[i + 4096], 0x40004040))
            return UINT64_C(7) << 32 | pixels[i + 4096];
        if (!close_to(pixels[i], 0x708000ff))
            return UINT64_C(8) << 32 | pixels[i];
    }
    return 0x812;
}
