// Each fragment atomically adds one to its texel. Only the two UAV barriers
// between groups should end a pass. tools/tests/queue12 counts the passes.
#include "resourcecases12.h"
#include "dxil/matrix.h"

#define CHECK(call) if (FAILED(call)) return 0xbad0000 + __LINE__
enum { SIDE = 16, PITCH = 256, GROUPS = 3, DRAWS = 8 };

uint64_t entry(void) {
    ID3D12Resource *image, *upload, *read;
    ID3D12DescriptorHeap *heap;
    ID3D12PipelineState *pipeline;
    if (!start() || !staging(D3D12_HEAP_TYPE_UPLOAD, 1, &upload) || !staging(D3D12_HEAP_TYPE_READBACK, 1, &read))
        return 1;
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = SIDE, .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R32_UINT,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    CHECK(ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                &IID_ID3D12Resource, (void **)&image));
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 16,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    CHECK(ID3D12Device_CreateDescriptorHeap(device, &views, &IID_ID3D12DescriptorHeap, (void **)&heap));
    D3D12_CPU_DESCRIPTOR_HANDLE uav = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    // The table of matrix.hlsl starts with ten SRVs. paint writes u3.
    uav.ptr += (10 + 3) * ID3D12Device_GetDescriptorHandleIncrementSize(device, views.Type);
    ID3D12Device_CreateUnorderedAccessView(device, image, NULL, NULL, uav);
    ID3D12RootSignature *root;
    CHECK(ID3D12Device_CreateRootSignature(device, 0, corner_vs, sizeof(corner_vs), &IID_ID3D12RootSignature, (void **)&root));
    static D3D12_GRAPHICS_PIPELINE_STATE_DESC state = {
        .VS = {corner_vs, sizeof(corner_vs)}, .PS = {paint_ps, sizeof(paint_ps)},
        .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = TRUE},
        .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, .SampleMask = UINT_MAX, .SampleDesc = {1, 0}};
    state.pRootSignature = root;
    CHECK(ID3D12Device_CreateGraphicsPipelineState(device, &state, &IID_ID3D12PipelineState, (void **)&pipeline));

    UINT *data;
    CHECK(ID3D12Resource_Map(upload, 0, NULL, (void **)&data));
    const float triangle[12] = {-1, 1, 0, 1, -1, -3, 0, 1, 3, 1, 0, 1};
    for (UINT i = 0; i < 12; ++i)
        ((float *)data)[SIDE * PITCH / 4 + i] = triangle[i];
    for (UINT i = 0; i < SIDE * SIDE; ++i)
        data[i / SIDE * (PITCH / 4) + i % SIDE] = i;
    ID3D12Resource_Unmap(upload, 0, NULL);
    const D3D12_TEXTURE_COPY_LOCATION texels = {.pResource = image};
    D3D12_TEXTURE_COPY_LOCATION bytes = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {desc.Format, SIDE, SIDE, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &texels, 0, 0, 0, &bytes, NULL);
    transition(image, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    const D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT rect = {0, 0, SIDE, SIDE};
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    static const UINT constants[16];
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 0, 16, constants, 0);
    ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(list, 1, ID3D12Resource_GetGPUVirtualAddress(upload) + SIDE * PITCH);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 3, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap));
    for (UINT group = 0; group < GROUPS; ++group) {
        if (group) {
            const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV,
                .UAV.pResource = group == 1 ? image : NULL};
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        }
        for (UINT i = 0; i < DRAWS; ++i)
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    }
    transition(image, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    bytes.pResource = read;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &bytes, 0, 0, 0, &texels, NULL);
    if (!submit(1))
        return 3;
    CHECK(ID3D12Resource_Map(read, 0, NULL, (void **)&data));
    for (UINT i = 0; i < SIDE * SIDE; ++i)
        if (data[i / SIDE * (PITCH / 4) + i % SIDE] != i + GROUPS * DRAWS)
            return 0xbad00000u | i;
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Resource_Release(image);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    return finish(0x12000000 | (GROUPS * DRAWS * SIDE * SIDE));
}
