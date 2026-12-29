#include "small12.h"

// Resolves other than the average of one color format: sRGB averages of other
// images, the lowest and highest sample, integers, depth and whole samples.
enum { SIDE = 8, WIDE = 64, PART = 256 * SIDE };
static ID3D12GraphicsCommandList1 *more;
static ID3D12Resource *readback;

static HRESULT image(DXGI_FORMAT format, UINT side, UINT samples, D3D12_RESOURCE_FLAGS flags,
                     D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = side, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {samples, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static void part(ID3D12Resource *to, UINT x, ID3D12Resource *from, DXGI_FORMAT format, D3D12_RESOLVE_MODE mode) {
    ID3D12GraphicsCommandList1_ResolveSubresourceRegion(more, to, 0, x, 0, from, 0, NULL, format, mode);
}

static void fetch(ID3D12Resource *from, UINT side, DXGI_FORMAT format, D3D12_RESOURCE_STATES before, UINT to_part) {
    const D3D12_TEXTURE_COPY_LOCATION source = {from, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {readback, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {(UINT64)to_part * PART,
            {format, side, SIDE, 1, 256}}}};
    transition(list, from, before, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &source, NULL);
}

uint64_t entry(void) {
    static const float corners[3][8] = {{-1, 3, 0.25f, 1}, {3, -1, 0.25f, 1}, {-1, -1, 0.25f, 1}};
    static const float none[4] = {0}, five[4] = {5, 5, 5, 5};
    const DXGI_FORMAT unorm = DXGI_FORMAT_R8G8B8A8_UNORM, srgb = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, r32 = DXGI_FORMAT_R32_FLOAT;
    const D3D12_RESOURCE_FLAGS drawn = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, deep = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    const D3D12_RESOURCE_STATES in = D3D12_RESOURCE_STATE_RESOLVE_SOURCE, out = D3D12_RESOURCE_STATE_RESOLVE_DEST;
    ID3D12DescriptorHeap *targets, *depths;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3D12Resource *vertices, *color, *twin, *words, *depth, *plain, *typed, *flat_depth, *flat_words, *floats;
    void *mapped;
    if (FAILED(start()) || FAILED(ID3D12GraphicsCommandList_QueryInterface(list, &IID_ID3D12GraphicsCommandList1, (void **)&more)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2, FALSE, &targets)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, FALSE, &depths)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 8 * PART, &readback)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(corners), &vertices)) || FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < sizeof(corners) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)corners)[i];
    if (FAILED(image(DXGI_FORMAT_R8G8B8A8_TYPELESS, SIDE, 4, drawn, D3D12_RESOURCE_STATE_RENDER_TARGET, &color)) ||
        FAILED(image(DXGI_FORMAT_R8G8B8A8_TYPELESS, SIDE, 4, drawn, out, &twin)) ||
        FAILED(image(DXGI_FORMAT_R32_UINT, SIDE, 4, drawn, D3D12_RESOURCE_STATE_RENDER_TARGET, &words)) ||
        FAILED(image(DXGI_FORMAT_R32_TYPELESS, SIDE, 4, deep | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
                     D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)))
        return 2;
    if (FAILED(image(DXGI_FORMAT_R8G8B8A8_TYPELESS, WIDE, 1, 0, out, &plain)) || FAILED(image(unorm, SIDE, 1, drawn, out, &typed)) ||
        FAILED(image(DXGI_FORMAT_R32_TYPELESS, WIDE, 1, deep, out, &flat_depth)) ||
        FAILED(image(DXGI_FORMAT_R32_UINT, SIDE, 1, drawn, out, &flat_words)) || FAILED(image(r32, SIDE, 1, drawn, out, &floats)))
        return 3;
    desc.PS = (D3D12_SHADER_BYTECODE){mrt12_ps, sizeof(mrt12_ps)};
    desc.SampleMask = 1;
    desc.SampleDesc.Count = 4;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState = (D3D12_DEPTH_STENCIL_DESC){.DepthEnable = TRUE, .DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL,
                                                        .DepthFunc = D3D12_COMPARISON_FUNC_LESS};
    if (FAILED(signature(&root)))
        return 4;
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 5;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0),
        integers = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1), dsv = slot_of(depths, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0);
    ID3D12Device_CreateRenderTargetView(dev, color, &(D3D12_RENDER_TARGET_VIEW_DESC){.Format = unorm,
        .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DMS}, rtv);
    ID3D12Device_CreateRenderTargetView(dev, words, NULL, integers);
    ID3D12Device_CreateDepthStencilView(dev, depth, &(D3D12_DEPTH_STENCIL_VIEW_DESC){.Format = DXGI_FORMAT_D32_FLOAT,
        .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DMS}, dsv);

    // One sample of four is red and near.
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(corners), sizeof(*corners)};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, none, 0, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, integers, five, 0, NULL);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &(D3D12_VIEWPORT){0, 0, SIDE, SIDE, 0, 1});
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &(D3D12_RECT){0, 0, SIDE, SIDE});
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, in);
    transition(list, words, D3D12_RESOURCE_STATE_RENDER_TARGET, in);
    transition(list, depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, in);

    part(plain, 0, color, unorm, D3D12_RESOLVE_MODE_AVERAGE);
    part(plain, 8, color, srgb, D3D12_RESOLVE_MODE_AVERAGE);
    part(plain, 16, color, unorm, D3D12_RESOLVE_MODE_MIN);
    part(plain, 24, color, unorm, D3D12_RESOLVE_MODE_MAX);
    part(twin, 0, color, unorm, D3D12_RESOLVE_MODE_DECOMPRESS);
    transition(list, twin, out, in);
    part(plain, 32, twin, unorm, D3D12_RESOLVE_MODE_AVERAGE);
    ID3D12GraphicsCommandList_ResolveSubresource(list, typed, 0, color, 0, srgb);
    ID3D12GraphicsCommandList_ResolveSubresource(list, floats, 0, depth, 0, r32);
    part(flat_words, 0, words, DXGI_FORMAT_R32_UINT, D3D12_RESOLVE_MODE_MAX);
    part(flat_depth, 0, depth, r32, D3D12_RESOLVE_MODE_AVERAGE);
    part(flat_depth, 8, depth, r32, D3D12_RESOLVE_MODE_MIN);
    part(flat_depth, 16, depth, r32, D3D12_RESOLVE_MODE_MAX);
    fetch(plain, WIDE, unorm, out, 0);
    fetch(typed, SIDE, unorm, out, 1);
    fetch(flat_words, SIDE, DXGI_FORMAT_R32_UINT, out, 2);
    fetch(flat_depth, WIDE, r32, out, 3);
    fetch(floats, SIDE, r32, out, 4);

    static const struct {
        UINT part, x, wanted, exact;
    } checks[] = {
        {0, 0, 0x40000040, 0}, {0, 15, 0x40000089, 0}, {0, 16, 0, 0}, {0, 31, 0xff0000ff, 0}, {0, 39, 0x40000040, 0},
        {0, 40, 0, 0}, {1, 7, 0x40000089, 0}, {2, 3, 5, 1}, {3, 0, 0x3f500000, 1}, {3, 15, 0x3e800000, 1}, {3, 16, 0x3f800000, 1},
        {4, 7, 0x3f500000, 1},
    };
    const UINT *texels = finish(readback);
    if (!texels)
        return 6;
    for (UINT i = 0; i < sizeof(checks) / sizeof(*checks); ++i) {
        const UINT value = texels[checks[i].part * PART / 4 + (SIDE - 1) * 64 + checks[i].x];
        if (checks[i].exact ? value != checks[i].wanted : !close_to(value, checks[i].wanted))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | value;
    }
    return 0x51201014;
}
