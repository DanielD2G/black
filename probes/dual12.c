#include "small12.h"

// Blending with the second color of the pixel shader as both factors.
uint64_t entry(void) {
    ID3D12Resource *image, *upload, *read;
    ID3D12DescriptorHeap *rtvs;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    void *mapped;
    static const float triangle[][8] = {{-1, 1, .5f, 1}, {3, 1, .5f, 1}, {-1, -3, .5f, 1}};
    if (FAILED(start()) || FAILED(target(&image)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(triangle), &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 256, &read)) || FAILED(signature(&root)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &rtvs)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < sizeof(triangle) / 4; ++i)
        ((volatile UINT *)mapped)[i] = ((const UINT *)triangle)[i];
    desc.pRootSignature = root;
    desc.PS = (D3D12_SHADER_BYTECODE){dual12_ps, sizeof(dual12_ps)};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    D3D12_RENDER_TARGET_BLEND_DESC *blend = desc.BlendState.RenderTarget;
    blend->BlendEnable = TRUE;
    blend->SrcBlend = D3D12_BLEND_SRC1_COLOR;
    blend->DestBlend = D3D12_BLEND_INV_SRC1_ALPHA;
    blend->SrcBlendAlpha = D3D12_BLEND_INV_SRC1_ALPHA;
    blend->DestBlendAlpha = D3D12_BLEND_SRC1_ALPHA;
    // The second source leaves no place for a second target.
    desc.NumRenderTargets = 2;
    desc.RTVFormats[1] = DXGI_FORMAT_R8G8B8A8_UNORM;
    if (ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline) != E_INVALIDARG)
        return 2;
    desc.NumRenderTargets = 1;
    desc.RTVFormats[1] = DXGI_FORMAT_UNKNOWN;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 3;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(triangle), 32};
    const float under[] = {.5f, .25f, .75f, .5f};
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, under, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);
    view_all();
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    read_target(image, read);
    const UINT *pixels = finish(read);
    if (!pixels)
        return 4;
    // (1, .5, .25, 1) over the clear, with (0, 1, .5, .25) as the factors.
    for (UINT i = 0; i < 64 * 64; ++i)
        if (!close_to(pixels[i], 0xdfafaf60))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | pixels[i];
    return 0x51201006;
}
