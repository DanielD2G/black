#include "resourcecases12.h"
#include "dxil/resourceviews.h"

enum { SIDE = 16, LAYERS = 4, STRIDE = SIDE * 256 };

static int attachment(int depth, ID3D12Resource **image, ID3D12DescriptorHeap **heap,
                      D3D12_CPU_DESCRIPTOR_HANDLE *handle) {
    D3D12_DESCRIPTOR_HEAP_DESC hd = {.Type = depth ? D3D12_DESCRIPTOR_HEAP_TYPE_DSV : D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
        .NumDescriptors = 2};
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = LAYERS, .MipLevels = 1, .Format = depth ? DXGI_FORMAT_D32_FLOAT : DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = depth ? D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL : D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &hd, &IID_ID3D12DescriptorHeap, (void **)heap)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &props, 0, &tex, depth ? D3D12_RESOURCE_STATE_DEPTH_WRITE :
            D3D12_RESOURCE_STATE_RENDER_TARGET, NULL, &IID_ID3D12Resource, (void **)image)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE all = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(*heap);
    handle->ptr = all.ptr + ID3D12Device_GetDescriptorHandleIncrementSize(device, hd.Type);
    if (depth) {
        D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = tex.Format, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = 1, .ArraySize = 2}};
        ID3D12Device_CreateDepthStencilView(device, *image, NULL, all);
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, all, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
        ID3D12Device_CreateDepthStencilView(device, *image, &view, *handle);
    } else {
        const float blue[4] = {0, 0, 1, 1};
        D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = tex.Format, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.FirstArraySlice = 1, .ArraySize = 2}};
        ID3D12Device_CreateRenderTargetView(device, *image, NULL, all);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, all, blue, 0, NULL);
        ID3D12Device_CreateRenderTargetView(device, *image, &view, *handle);
    }
    return 1;
}

uint64_t entry(void) {
    ID3D12Resource *color, *depth, *read;
    ID3D12DescriptorHeap *rtvs, *dsvs;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv, dsv;
    if (!start() || !staging(D3D12_HEAP_TYPE_READBACK, 1, &read) ||
        !attachment(0, &color, &rtvs, &rtv) || !attachment(1, &depth, &dsvs, &dsv))
        return 1;
    D3D12_ROOT_SIGNATURE_DESC signature = {.Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    ID3D12RootSignature *root = root_signature(&signature);
    D3D12_GRAPHICS_PIPELINE_STATE_DESC desc = {.pRootSignature = root,
        .VS = {layer_vs, sizeof(layer_vs)}, .PS = {layer_ps, sizeof(layer_ps)},
        .BlendState.RenderTarget[0] = {.SrcBlend = D3D12_BLEND_ONE, .DestBlend = D3D12_BLEND_ZERO,
            .BlendOp = D3D12_BLEND_OP_ADD, .SrcBlendAlpha = D3D12_BLEND_ONE, .DestBlendAlpha = D3D12_BLEND_ZERO,
            .BlendOpAlpha = D3D12_BLEND_OP_ADD, .LogicOp = D3D12_LOGIC_OP_NOOP,
            .RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL},
        .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = TRUE},
        .DepthStencilState = {.DepthEnable = TRUE, .DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL,
            .DepthFunc = D3D12_COMPARISON_FUNC_LESS},
        .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, .SampleMask = UINT_MAX,
        .NumRenderTargets = 1, .RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM, .DSVFormat = DXGI_FORMAT_D32_FLOAT,
        .SampleDesc = {1, 0}};
    ID3D12PipelineState *pso;
    if (!root || FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 2;
    ID3D12GraphicsCommandList_SetPipelineState(list, pso);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    D3D12_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    D3D12_RECT rect = {2, 3, 14, 13};
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 2, 0, 0);
    transition(color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
    for (UINT i = 0; i < 2 * LAYERS; i++) {
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = i < LAYERS ? color : depth, .SubresourceIndex = i % LAYERS};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {.Offset = STRIDE * i, .Footprint = {i < LAYERS ? desc.RTVFormats[0] : desc.DSVFormat, SIDE, SIDE, 1, 256}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
    UINT *p;
    if (!submit(1) || FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 3;
    for (UINT i = 0; i < LAYERS; i++)
        for (UINT y = 0; y < SIDE; y++)
            for (UINT x = 0; x < SIDE; x++) {
                UINT index = (i * SIDE + y) * 64 + x;
                int active = x >= 2 && y >= 3 && x < 14 && y < 13 && i >= 1 && i <= 2;
                if (p[index] != (!active ? 0xffff0000u : i == 1 ? 0xff0000ffu : 0xff00ff00u))
                    return 0xed000000u | index;
                if (p[index + LAYERS * STRIDE / 4] != (!active ? 0x3f800000u : i == 1 ? 0x3e800000u : 0x3f000000u))
                    return 0xee000000u | index;
            }
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(color);
    ID3D12Resource_Release(depth);
    ID3D12Resource_Release(read);
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(rtvs);
    ID3D12DescriptorHeap_Release(dsvs);
    return finish(0x1204a11e);
}
