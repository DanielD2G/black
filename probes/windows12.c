#include "small12.h"

// Render target views of one part of an image: the mips of a chain, each drawn from
// the one before, the mips and faces of a cube, and the slices of a volume.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
#define TARGETS D3D12_DESCRIPTOR_HEAP_TYPE_RTV
enum { MIPS = 4, SIDE = 64, PART = 256 * SIDE };

static ID3D12DescriptorHeap *targets;
static ID3D12Resource *readback;
static UINT used;

static HRESULT image(D3D12_RESOURCE_DIMENSION dimension, UINT side, UINT slices, UINT mips, DXGI_FORMAT format,
                     ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = dimension, .Width = side, .Height = side, .DepthOrArraySize = slices,
        .MipLevels = mips, .Format = format, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    return ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

static D3D12_CPU_DESCRIPTOR_HANDLE view(ID3D12Resource *of, D3D12_RTV_DIMENSION dimension, UINT mip, UINT first, UINT count) {
    D3D12_RENDER_TARGET_VIEW_DESC what = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM, .ViewDimension = dimension};
    const D3D12_CPU_DESCRIPTOR_HANDLE at = slot_of(targets, TARGETS, used++);
    if (dimension == D3D12_RTV_DIMENSION_TEXTURE2D)
        what.Texture2D.MipSlice = mip;
    else if (dimension == D3D12_RTV_DIMENSION_TEXTURE3D)
        what.Texture3D = (D3D12_TEX3D_RTV){mip, first, count};
    else
        what.Texture2DArray = (D3D12_TEX2D_ARRAY_RTV){mip, first, count, 0};
    ID3D12Device_CreateRenderTargetView(dev, of, &what, at);
    return at;
}

static void clear(D3D12_CPU_DESCRIPTOR_HANDLE at, UINT value, UINT rects, const D3D12_RECT *rect) {
    const float x = (float)value / 255.0f, color[4] = {x, x, x, x};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, at, color, rects, rect);
}

// Adds the bound texture to the first columns of a target.
static void draw(D3D12_CPU_DESCRIPTOR_HANDLE at, UINT columns, UINT rows) {
    const D3D12_VIEWPORT viewport = {0, 0, (float)columns, (float)rows, 0, 1};
    const D3D12_RECT scissor = {0, 0, (LONG)columns, (LONG)rows};
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &at, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissor);
    ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
}

static void fetch(ID3D12Resource *from, UINT subresource, UINT side, UINT slices, UINT part) {
    const D3D12_TEXTURE_COPY_LOCATION source = {from, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = subresource}},
        to = {readback, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {(UINT64)part * PART,
            {DXGI_FORMAT_R8G8B8A8_UNORM, side, side, slices, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &source, NULL);
}

uint64_t entry(void) {
    static const float quad[][6] = {{-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
                                    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    static const D3D12_INPUT_ELEMENT_DESC corner[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
    static const D3D12_DESCRIPTOR_RANGE one = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
    static const D3D12_ROOT_PARAMETER table = {D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, {{1, &one}}, D3D12_SHADER_VISIBILITY_PIXEL};
    static const D3D12_STATIC_SAMPLER_DESC nearest = {.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxLOD = D3D12_FLOAT32_MAX};
    static const D3D12_ROOT_SIGNATURE_DESC what = {1, &table, 1, &nearest,
        D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    ID3D12DescriptorHeap *views;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3D12Resource *vertices, *chain, *cube, *volume;
    ID3DBlob *blob;
    void *mapped;
    if (FAILED(start()) || FAILED(heap_of(TARGETS, 32, FALSE, &targets)) || FAILED(heap_of(VIEWS, MIPS, TRUE, &views)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 16 * PART, &readback)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(quad), &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < sizeof(quad) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)quad)[i];
    if (FAILED(image(D3D12_RESOURCE_DIMENSION_TEXTURE2D, SIDE, 1, MIPS, DXGI_FORMAT_R8G8B8A8_UNORM, &chain)) ||
        FAILED(image(D3D12_RESOURCE_DIMENSION_TEXTURE2D, 32, 6, 3, DXGI_FORMAT_R8G8B8A8_TYPELESS, &cube)) ||
        FAILED(image(D3D12_RESOURCE_DIMENSION_TEXTURE3D, 16, 8, 2, DXGI_FORMAT_R8G8B8A8_UNORM, &volume)))
        return 2;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){corner, 2};
    desc.BlendState.RenderTarget[0].BlendEnable = TRUE;
    desc.BlendState.RenderTarget[0].DestBlend = desc.BlendState.RenderTarget[0].DestBlendAlpha = D3D12_BLEND_ONE;
    if (FAILED(D3D12SerializeRootSignature(&what, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 4;
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(quad), sizeof(*quad)};
    const D3D12_GPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);

    // Each mip starts at 16 times its number and adds the mip before in its left half.
    D3D12_CPU_DESCRIPTOR_HANDLE mips[MIPS];
    for (UINT i = 0; i < MIPS; ++i) {
        const D3D12_SHADER_RESOURCE_VIEW_DESC in = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
            .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Texture2D = {.MostDetailedMip = i, .MipLevels = 1}};
        ID3D12Device_CreateShaderResourceView(dev, chain, &in, slot_of(views, VIEWS, i));
        mips[i] = view(chain, D3D12_RTV_DIMENSION_TEXTURE2D, i, 0, 1);
        clear(mips[i], i ? 16 * i : 32, 0, NULL);
    }
    for (UINT i = 1; i < MIPS; ++i) {
        const D3D12_RESOURCE_BARRIER drawn = {.Transition = {chain, i - 1, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                             D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &drawn);
        const D3D12_GPU_DESCRIPTOR_HANDLE at = {first.ptr + (i - 1) * step};
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, at);
        draw(mips[i], SIDE >> i >> 1, SIDE >> i);
    }
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, first);

    // Every face, one mip of a face, and half of another mip that gets a draw later.
    static const D3D12_RECT half = {0, 0, 4, 8};
    const D3D12_CPU_DESCRIPTOR_HANDLE face = view(cube, D3D12_RTV_DIMENSION_TEXTURE2DARRAY, 2, 4, 1);
    clear(view(cube, D3D12_RTV_DIMENSION_TEXTURE2DARRAY, 0, 0, 6), 0x20, 0, NULL);
    clear(view(cube, D3D12_RTV_DIMENSION_TEXTURE2DARRAY, 1, 3, 1), 0x40, 0, NULL);
    clear(face, 0x10, 1, &half);
    draw(face, 8, 8);

    const D3D12_CPU_DESCRIPTOR_HANDLE slice = view(volume, D3D12_RTV_DIMENSION_TEXTURE3D, 0, 5, 1);
    clear(view(volume, D3D12_RTV_DIMENSION_TEXTURE3D, 0, 0, UINT32_MAX), 0x08, 0, NULL);
    clear(view(volume, D3D12_RTV_DIMENSION_TEXTURE3D, 0, 2, 2), 0x60, 0, NULL);
    clear(view(volume, D3D12_RTV_DIMENSION_TEXTURE3D, 1, 0, 4), 0x50, 0, NULL);
    clear(view(volume, D3D12_RTV_DIMENSION_TEXTURE3D, 1, 1, 1), 0x70, 0, NULL);
    draw(slice, 8, 16);

    for (UINT i = 0; i < MIPS; ++i) {
        const D3D12_RESOURCE_BARRIER read = {.Transition = {chain, i, i == MIPS - 1 ? D3D12_RESOURCE_STATE_RENDER_TARGET :
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_SOURCE}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &read);
        fetch(chain, i, SIDE >> i, 1, i);
    }
    transition(list, cube, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    fetch(cube, 5 * 3, 32, 1, 4);
    fetch(cube, 3 * 3 + 1, 16, 1, 5);
    fetch(cube, 4 * 3 + 2, 8, 1, 6);
    transition(list, volume, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    fetch(volume, 0, 16, 8, 8);
    fetch(volume, 1, 8, 4, 12);

    static const struct {
        UINT part, slice, x, y, wanted;
    } checks[] = {
        {0, 0, 63, 63, 32},
        {1, 0, 0, 31, 48}, {1, 0, 15, 0, 48}, {1, 0, 16, 0, 16}, {1, 0, 31, 31, 16},
        {2, 0, 3, 15, 80}, {2, 0, 4, 0, 48}, {2, 0, 8, 0, 32},
        {3, 0, 0, 7, 128}, {3, 0, 1, 0, 96}, {3, 0, 2, 0, 80}, {3, 0, 4, 7, 48},
        {4, 0, 31, 31, 0x20}, {5, 0, 0, 15, 0x40}, {6, 0, 3, 7, 0x30},
        {8, 0, 0, 0, 0x08}, {8, 1, 15, 15, 0x08}, {8, 2, 0, 0, 0x60}, {8, 3, 15, 15, 0x60}, {8, 4, 7, 7, 0x08},
        {8, 5, 7, 15, 0x28}, {8, 5, 8, 0, 0x08}, {8, 6, 0, 0, 0x08}, {8, 7, 15, 15, 0x08},
        {12, 0, 0, 0, 0x50}, {12, 1, 7, 7, 0x70}, {12, 2, 0, 0, 0x50}, {12, 3, 7, 7, 0x50},
    };
    const UINT *texels = finish(readback);
    if (!texels)
        return 5;
    for (UINT i = 0; i < sizeof(checks) / sizeof(*checks); ++i) {
        const UINT rows = checks[i].part < 12 ? 16 : 8;
        const UINT value = texels[checks[i].part * PART / 4 + (checks[i].slice * rows + checks[i].y) * 64 + checks[i].x];
        if (!close_to(value, checks[i].wanted * 0x01010101))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | value;
    }
    return 0x51201013;
}
