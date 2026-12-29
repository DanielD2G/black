#include "pipeline12.h"

// Render passes with several attachments: one that the pass only keeps, both
// planes of a depth image, a pass in two parts, a view that only reads under a
// pipeline that writes, and a resolve when the pass ends.
enum { SIDE = 64, PITCH = 256, BYTES = SIDE * PITCH, TARGETS = 4, READS = 5 };
static const float vertices[][8] = {
    {-1, 1, .5f, 1}, {3, 1, .5f, 1}, {-1, -3, .5f, 1}, {-1, 1, .6f, 1}, {3, 1, .6f, 1}, {-1, -3, .6f, 1}};

static ID3D12Device *dev;
static ID3D12Resource *color[TARGETS], *depth, *read[READS];

static HRESULT resource(D3D12_HEAP_TYPE type, D3D12_RESOURCE_DESC what, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static D3D12_RENDER_PASS_RENDER_TARGET_DESC attach(D3D12_CPU_DESCRIPTOR_HANDLE view, D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE begin, const float *value) {
    D3D12_RENDER_PASS_RENDER_TARGET_DESC a = {.cpuDescriptor = view, .BeginningAccess.Type = begin,
        .EndingAccess.Type = D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE};
    a.BeginningAccess.Clear.ClearValue.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    for (UINT i = 0; value && i < 4; ++i)
        a.BeginningAccess.Clear.ClearValue.Color[i] = value[i];
    return a;
}

static int close_to(UINT value, UINT wanted) {
    for (UINT i = 0; i < 32; i += 8)
        if ((value >> i & 255) + 1 - (wanted >> i & 255) > 2)
            return 0;
    return 1;
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList4 *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtvs, *dsvs;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC colors = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = TARGETS},
                                     depths = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 2};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &colors, &IID_ID3D12DescriptorHeap, (void **)&rtvs)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &depths, &IID_ID3D12DescriptorHeap, (void **)&dsvs)))
        return 1;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    const D3D12_DEPTH_STENCILOP_DESC replace = {D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_REPLACE,
                                                D3D12_COMPARISON_FUNC_ALWAYS};
    ID3D12PipelineState *pipeline;
    desc.pRootSignature = root;
    desc.PS = (D3D12_SHADER_BYTECODE){mrt12_ps, sizeof(mrt12_ps)};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.NumRenderTargets = 2;
    desc.RTVFormats[1] = desc.RTVFormats[0];
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
    desc.DepthStencilState = (D3D12_DEPTH_STENCIL_DESC){.DepthEnable = TRUE, .DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL,
        .DepthFunc = D3D12_COMPARISON_FUNC_LESS, .StencilEnable = TRUE, .StencilReadMask = 0xff, .StencilWriteMask = 0xff,
        .FrontFace = replace, .BackFace = replace};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 3;

    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET, source = D3D12_RESOURCE_STATE_COPY_SOURCE;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[TARGETS] = {ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs)}, dsv[2];
    // The last color has four samples and resolves into the one before it.
    for (UINT i = 0; i < TARGETS; ++i) {
        image.SampleDesc.Count = i == 3 ? 4 : 1;
        if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &color[i])))
            return 4;
        rtv[i].ptr = rtv[0].ptr + i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, colors.Type);
        ID3D12Device_CreateRenderTargetView(dev, color[i], NULL, rtv[i]);
    }
    image.SampleDesc.Count = 1;
    image.Format = desc.DSVFormat;
    image.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    ID3D12Resource *upload;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(resource(D3D12_HEAP_TYPE_UPLOAD, buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)))
        return 5;
    for (UINT i = 0; i < READS; ++i)
        if (FAILED(resource(D3D12_HEAP_TYPE_READBACK, buffer, D3D12_RESOURCE_STATE_COPY_DEST, &read[i])))
            return 6;
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = desc.DSVFormat, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
    dsv[0] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(dsvs);
    dsv[1].ptr = dsv[0].ptr + ID3D12Device_GetDescriptorHandleIncrementSize(dev, depths.Type);
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv[0]);
    view.Flags = D3D12_DSV_FLAG_READ_ONLY_DEPTH | D3D12_DSV_FLAG_READ_ONLY_STENCIL;
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv[1]);
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 7;
    for (UINT i = 0; i < sizeof(vertices) / 4; ++i)
        ((volatile UINT *)mapped)[i] = ((const UINT *)vertices)[i];

    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, pipeline,
                                              &IID_ID3D12GraphicsCommandList4, (void **)&list)))
        return 8;
    static const float kept[] = {1, 1, 1, 1}, first[] = {.2f, .4f, .6f, .8f}, wrong[] = {1, 0, 1, 0};
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices), 32};
    const D3D12_RECT left = {0, 0, SIDE / 2, SIDE}, top = {0, 0, SIDE, SIDE / 2};
    ID3D12GraphicsCommandList4_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList4_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList4_IASetVertexBuffers(list, 0, 1, &stream);
    ID3D12GraphicsCommandList4_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList4_ClearRenderTargetView(list, rtv[2], kept, 0, NULL);

    const D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE KEEP = D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE,
        CLEAR = D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_CLEAR, NONE = D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_NO_ACCESS;
    // The shader's first color goes to the first attachment that the pass uses.
    D3D12_RENDER_PASS_RENDER_TARGET_DESC pass[] = {attach(rtv[2], NONE, NULL), attach(rtv[0], CLEAR, first), attach(rtv[1], CLEAR, first)};
    D3D12_RENDER_PASS_DEPTH_STENCIL_DESC planes = {.cpuDescriptor = dsv[0],
        .DepthBeginningAccess = {CLEAR, {{{desc.DSVFormat, {.DepthStencil = {.75f, 0}}}}}},
        .StencilBeginningAccess = {CLEAR, {{{desc.DSVFormat, {.DepthStencil = {0, 7}}}}}},
        .DepthEndingAccess.Type = D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE,
        .StencilEndingAccess.Type = D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE};
    pass[0].EndingAccess.Type = D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_NO_ACCESS;
    ID3D12GraphicsCommandList4_BeginRenderPass(list, 3, pass, &planes, D3D12_RENDER_PASS_FLAG_SUSPENDING_PASS);
    ID3D12GraphicsCommandList4_EndRenderPass(list);
    // The second part starts with what the first one left.
    pass[1] = attach(rtv[0], CLEAR, wrong), pass[2] = attach(rtv[1], CLEAR, wrong);
    planes.DepthBeginningAccess.Clear.ClearValue.DepthStencil.Depth = 0;
    ID3D12GraphicsCommandList4_BeginRenderPass(list, 3, pass, &planes, D3D12_RENDER_PASS_FLAG_RESUMING_PASS);
    ID3D12GraphicsCommandList4_RSSetScissorRects(list, 1, &left);
    ID3D12GraphicsCommandList4_OMSetStencilRef(list, 9);
    ID3D12GraphicsCommandList4_DrawInstanced(list, 3, 1, 0, 0);
    ID3D12GraphicsCommandList4_EndRenderPass(list);
    pass[1] = attach(rtv[0], KEEP, NULL), pass[2] = attach(rtv[1], KEEP, NULL);
    planes.cpuDescriptor = dsv[1];
    planes.DepthBeginningAccess.Type = planes.StencilBeginningAccess.Type = KEEP;
    ID3D12GraphicsCommandList4_BeginRenderPass(list, 2, pass + 1, &planes, D3D12_RENDER_PASS_FLAG_NONE);
    ID3D12GraphicsCommandList4_RSSetScissorRects(list, 1, &top);
    ID3D12GraphicsCommandList4_OMSetStencilRef(list, 11);
    ID3D12GraphicsCommandList4_DrawInstanced(list, 3, 1, 3, 0);
    ID3D12GraphicsCommandList4_EndRenderPass(list);
    // Only a part of the image resolves.
    transition((ID3D12GraphicsCommandList *)list, color[2], rt, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    const D3D12_RENDER_PASS_ENDING_ACCESS_RESOLVE_SUBRESOURCE_PARAMETERS region = {0, 0, 16, 8, {0, 0, 32, 32}};
    D3D12_RENDER_PASS_RENDER_TARGET_DESC samples = attach(rtv[3], CLEAR, first);
    samples.EndingAccess = (D3D12_RENDER_PASS_ENDING_ACCESS){D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_RESOLVE,
        {{color[3], color[2], 1, &region, desc.RTVFormats[0], D3D12_RESOLVE_MODE_AVERAGE, FALSE}}};
    ID3D12GraphicsCommandList4_BeginRenderPass(list, 1, &samples, NULL, D3D12_RENDER_PASS_FLAG_NONE);
    ID3D12GraphicsCommandList4_EndRenderPass(list);

    transition((ID3D12GraphicsCommandList *)list, color[0], rt, source);
    transition((ID3D12GraphicsCommandList *)list, color[1], rt, source);
    transition((ID3D12GraphicsCommandList *)list, color[2], D3D12_RESOURCE_STATE_RESOLVE_DEST, source);
    transition((ID3D12GraphicsCommandList *)list, depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, source);
    for (UINT i = 0; i < READS; ++i) {
        const DXGI_FORMAT format = i < 3 ? desc.RTVFormats[0] : i == 3 ? DXGI_FORMAT_R32_TYPELESS : DXGI_FORMAT_R8_TYPELESS;
        const D3D12_TEXTURE_COPY_LOCATION from = {i < 3 ? color[i] : depth, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                                  {.SubresourceIndex = i == 4}},
            to = {read[i], D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0, {format, SIDE, SIDE, 1, PITCH}}}};
        ID3D12GraphicsCommandList4_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList4_Close(list)))
        return 9;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)))
        return 10;
    for (UINT i = 0; i < READS; ++i) {
        if (FAILED(ID3D12Resource_Map(read[i], 0, NULL, &mapped)))
            return 11;
        for (UINT y = 0; y < SIDE; ++y)
            for (UINT x = 0; x < SIDE; ++x) {
                const int inside = x < SIDE / 2, drawn = inside || y < SIDE / 2, square = x >= 16 && x < 48 && y >= 8 && y < 40;
                const UINT value = i == 4 ? ((const BYTE *)mapped)[y * PITCH + x] : ((const UINT *)mapped)[y * PITCH / 4 + x];
                const UINT cleared = 0xcc996633;
                const int good = i == 4 ? value == (inside ? 9 : 7) : i == 3 ? value == (inside ? 0x3f000000 : 0x3f400000) :
                                 close_to(value, i == 2 ? square ? cleared : UINT_MAX : !drawn ? cleared : i ? 0xff00ff00 : 0xff0000ff);
                if (!good)
                    return UINT64_C(0xbad0) << 48 | (UINT64)i << 48 | (UINT64)y << 40 | (UINT64)x << 32 | value;
            }
        ID3D12Resource_Unmap(read[i], 0, NULL);
    }
    // A clear has no place inside a pass, and Close reports it.
    pass[1].BeginningAccess.Type = KEEP;
    if (FAILED(ID3D12GraphicsCommandList4_Reset(list, pool, NULL)))
        return 12;
    transition((ID3D12GraphicsCommandList *)list, color[0], source, rt);
    ID3D12GraphicsCommandList4_BeginRenderPass(list, 1, pass + 1, NULL, D3D12_RENDER_PASS_FLAG_NONE);
    ID3D12GraphicsCommandList4_ClearRenderTargetView(list, rtv[0], kept, 0, NULL);
    ID3D12GraphicsCommandList4_EndRenderPass(list);
    return SUCCEEDED(ID3D12GraphicsCommandList4_Close(list)) ? 13 : 0x51201005;
}
