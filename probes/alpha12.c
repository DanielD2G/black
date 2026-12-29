#include "small12.h"

// A8 writes only alpha. The blend uses destination alpha and the alpha of
// the blend constant, with a different operation and factors for RGB.
uint64_t entry(void) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    ID3D12DescriptorHeap *views;
    ID3D12Resource *image, *read, *upload;
    const float clear[] = {.1f, .2f, .3f, .4f}, factors[] = {.125f, 1, 0, .5f};
    static const float points[3][8] = {
        {-1, 1, 0, 1, .125f, .25f, .5f, .75f},
        {3, 1, 0, 1, .125f, .25f, .5f, .75f},
        {-1, -3, 0, 1, .125f, .25f, .5f, .75f},
    };
    if (FAILED(start()) || FAILED(signature(&desc.pRootSignature)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, D3D12_RESOURCE_STATE_RENDER_TARGET,
            NULL, &IID_ID3D12Resource, (void **)&image)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &views)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 256, &read)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(points), &upload)))
        return 1;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 2;
    __builtin_memcpy(mapped, points, sizeof(points));
    ID3D12Resource_Unmap(upload, 0, NULL);
    const D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(points), sizeof(points[0])};
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_OMSetBlendFactor(list, factors);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, desc.pRootSignature);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    view_all();
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RTVFormats[0] = info.Format;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    for (LONG i = 0; i < 3; ++i) {
        D3D12_RENDER_TARGET_BLEND_DESC *rt = &desc.BlendState.RenderTarget[0];
        rt->RenderTargetWriteMask = i == 1 ? D3D12_COLOR_WRITE_ENABLE_RED : D3D12_COLOR_WRITE_ENABLE_ALPHA;
        rt->BlendEnable = i == 2;
        rt->SrcBlendAlpha = D3D12_BLEND_DEST_ALPHA;
        rt->DestBlendAlpha = D3D12_BLEND_BLEND_FACTOR;
        rt->BlendOpAlpha = D3D12_BLEND_OP_SUBTRACT;
        ID3D12PipelineState *pso;
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
            return 3 + i;
        const D3D12_RECT part = {16 * i, 0, 16 * (i + 1), 64};
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &part);
        ID3D12GraphicsCommandList_SetPipelineState(list, pso);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    }
    transition(list, image, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = image},
        to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
              .PlacedFootprint = {0, {DXGI_FORMAT_A8_UNORM, 64, 64, 1, 256}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    const BYTE *data = (const BYTE *)finish(read);
    if (!data)
        return 6;
    for (UINT y = 0; y < 64; ++y)
        for (UINT x = 0; x < 64; ++x) {
            UINT got = data[y * 256 + x];
            if (x < 16 ? got != 191 : x >= 32 && x < 48 ? got != 25 && got != 26 : got != 102)
                return 0xbad00000 | x << 8 | got;
        }
    return 0xa8121000;
}
