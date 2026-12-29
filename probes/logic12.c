#include "small12.h"

// XOR 0x5a onto 0x3c. Without OutputMergerLogicOp, check the uncombined source.
uint64_t entry(void) {
    static const float triangle[3][8] = {{-1, 3, 0, 1}, {3, -1, 0, 1}, {-1, -1, 0, 1}};
    const DXGI_FORMAT format = DXGI_FORMAT_R8_UINT;
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_FEATURE_DATA_D3D12_OPTIONS options;
    D3D12_FEATURE_DATA_FORMAT_SUPPORT support = {.Format = format};
    ID3D12DescriptorHeap *targets;
    ID3D12Resource *color, *out, *vertices;
    ID3D12PipelineState *paint;
    void *mapped;
    if (FAILED(start()) || FAILED(signature(&desc.pRootSignature)) ||
        FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_D3D12_OPTIONS, &options, sizeof(options))) ||
        FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &support, sizeof(support))) ||
        !!(support.Support2 & D3D12_FORMAT_SUPPORT2_OUTPUT_MERGER_LOGIC_OP) != !!options.OutputMergerLogicOp)
        return 1;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RTVFormats[0] = format;
    desc.BlendState.RenderTarget[0].LogicOpEnable = TRUE;
    desc.BlendState.RenderTarget[0].LogicOp = D3D12_LOGIC_OP_XOR;
    desc.PS = (D3D12_SHADER_BYTECODE){logic_ps, sizeof(logic_ps)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&paint)))
        return 2;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &image, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                    NULL, &IID_ID3D12Resource, (void **)&color)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &targets)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 16384, &out)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(triangle), &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 3;
    for (UINT i = 0; i < sizeof(triangle) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)triangle)[i];
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    ID3D12Device_CreateRenderTargetView(dev, color, NULL, rtv);
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(triangle), sizeof(*triangle)};
    view_all();
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, desc.pRootSignature);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, ((float[4]){0x3c}), 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, paint);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {color, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {out, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0, {format, 64, 64, 1, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    const BYTE *pixels = (const BYTE *)finish(out);
    if (!pixels)
        return 4;
    for (UINT y = 0; y < 64; ++y)
        for (UINT x = 0; x < 64; ++x)
            if (pixels[256 * y + x] != (options.OutputMergerLogicOp ? 0x66 : 0x5a))
                return 0xbad00 | pixels[256 * y + x];
    return 0x1061c;
}
