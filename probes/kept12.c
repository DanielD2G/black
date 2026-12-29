#include "small12.h"

// What stays after a draw or a clear:
// 1. A read of every mip fills the ones that nothing wrote and keeps the first.
// 2. A draw through a depth view that only reads tests the depth and leaves it.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
enum { SIDE = 64, PART = 256 * SIDE };

static HRESULT image(DXGI_FORMAT format, UINT side, UINT mips, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state,
                     ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = side, .Height = side,
        .DepthOrArraySize = 1, .MipLevels = (UINT16)mips, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    static const float mesh[2][4][8] = {
        {{-1, 1, .25f, 1, 1, 0, 0, 1}, {1, 1, .25f, 1, 1, 0, 0, 1}, {-1, -1, .25f, 1, 1, 0, 0, 1}, {1, -1, .25f, 1, 1, 0, 0, 1}},
        {{-1, 1, .5f, 1, 0, 1, 0, 1}, {1, 1, .5f, 1, 0, 1, 0, 1}, {-1, -1, .5f, 1, 0, 1, 0, 1}, {1, -1, .5f, 1, 0, 1, 0, 1}},
    };
    static const float color[] = {0.2f, 0.4f, 0.6f, 1}, black[] = {0, 0, 0, 1};
    static const D3D12_DESCRIPTOR_RANGE both[] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0},
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 1}};
    static const D3D12_ROOT_PARAMETER pair = {D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, {{2, both}}, 0};
    static const D3D12_ROOT_SIGNATURE_DESC pair_desc = {1, &pair, 0, NULL, 0};
    ID3D12Resource *mips, *copy, *drawn, *depth, *vertices, *read;
    ID3D12DescriptorHeap *rtvs, *dsvs, *views;
    ID3D12RootSignature *root, *tables;
    ID3D12PipelineState *draw, *load;
    ID3DBlob *blob;
    volatile float *data;
    if (FAILED(start()) || FAILED(signature(&root)) || FAILED(target(&drawn)) ||
        FAILED(image(DXGI_FORMAT_R8G8B8A8_UNORM, 8, 4, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET, &mips)) ||
        FAILED(image(DXGI_FORMAT_R8G8B8A8_UNORM, 8, 1, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &copy)) ||
        FAILED(image(DXGI_FORMAT_D32_FLOAT, SIDE, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(mesh), &vertices)) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 2 * PART, &read)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2, FALSE, &rtvs)) || FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 2, FALSE, &dsvs)) ||
        FAILED(heap_of(VIEWS, 2, TRUE, &views)) || FAILED(ID3D12Resource_Map(vertices, 0, NULL, (void **)&data)))
        return 1;
    for (UINT i = 0; i < sizeof(mesh) / 4; ++i)
        data[i] = ((const float *)mesh)[i];
    if (FAILED(D3D12SerializeRootSignature(&pair_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&tables)))
        return 2;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = tables, .CS = {load_cs, sizeof(load_cs)}};
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&draw)) ||
        FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&load)))
        return 3;
    const D3D12_CPU_DESCRIPTOR_HANDLE first = slot_of(rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0),
        color_at = slot_of(rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1), writes = slot_of(dsvs, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0),
        reads = slot_of(dsvs, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1);
    const D3D12_DEPTH_STENCIL_VIEW_DESC only = {.Format = DXGI_FORMAT_D32_FLOAT, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D,
        .Flags = D3D12_DSV_FLAG_READ_ONLY_DEPTH};
    ID3D12Device_CreateRenderTargetView(dev, mips, NULL, first);
    ID3D12Device_CreateRenderTargetView(dev, drawn, NULL, color_at);
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, writes);
    ID3D12Device_CreateDepthStencilView(dev, depth, &only, reads);
    ID3D12Device_CreateShaderResourceView(dev, mips, NULL, slot_of(views, VIEWS, 0));
    ID3D12Device_CreateUnorderedAccessView(dev, copy, NULL, NULL, slot_of(views, VIEWS, 1));

    ID3D12GraphicsCommandList_ClearRenderTargetView(list, first, color, 0, NULL);
    transition(list, mips, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, tables);
    ID3D12GraphicsCommandList_SetPipelineState(list, load);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views));
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    transition(list, copy, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {copy, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {PART,
            {DXGI_FORMAT_R8G8B8A8_UNORM, 8, 8, 1, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);

    // Red at 0.25 through the view that only reads, then green at 0.5 over it.
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, color_at, black, 0, NULL);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, writes, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, draw);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    view_all();
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_VERTEX_BUFFER_VIEW view = {ID3D12Resource_GetGPUVirtualAddress(vertices) + i * sizeof(mesh[0]), sizeof(mesh[0]), 32};
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &view);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &color_at, FALSE, i ? &writes : &reads);
        ID3D12GraphicsCommandList_DrawInstanced(list, 4, 1, 0, 0);
    }
    read_target(drawn, read);
    const UINT *texels = finish(read);
    if (!texels)
        return 4;
    // The pixel shader gives (1 + 6r) / 8, (1 + 2g) / 4 and b.
    if (!close_to(texels[32 * 64 + 32], 0xff00bf20))
        return UINT64_C(0xbad) << 48 | texels[32 * 64 + 32];
    for (UINT y = 0; y < 8; ++y)
        for (UINT x = 0; x < 8; ++x)
            if (!close_to(texels[PART / 4 + 64 * y + x], 0xff996633))
                return UINT64_C(0xbae) << 48 | (UINT64)(y << 4 | x) << 32 | texels[PART / 4 + 64 * y + x];
    return 0x5120101a;
}
