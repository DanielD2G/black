#include "small12.h"

// Views whose format or stride is not the one of the resource or of the shader:
// 1. An sRGB texture read as UNORM, stored through a half-float view.
// 2. A UNORM texture read as sRGB, stored through a half-float view.
// 3. A typeless texture of 32 bits written through R32_FLOAT.
// 4. The same with a render target that has more than one level.
// 5. An unbounded table that passes over a buffer with another stride.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
enum { SIDE = 8 };

static HRESULT image(DXGI_FORMAT format, UINT16 levels, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = levels, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT program(const D3D12_ROOT_SIGNATURE_DESC *what, const void *code, SIZE_T bytes,
                       ID3D12RootSignature **root, ID3D12PipelineState **out) {
    ID3DBlob *blob;
    HRESULT hr = D3D12SerializeRootSignature(what, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL);
    if (FAILED(hr) || FAILED(hr = ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)root)))
        return hr;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = *root, .CS = {code, bytes}};
    return ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)out);
}

static D3D12_TEXTURE_COPY_LOCATION placed(ID3D12Resource *b, UINT64 at, DXGI_FORMAT format) {
    return (D3D12_TEXTURE_COPY_LOCATION){b, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        {.PlacedFootprint = {at, {format, SIDE, SIDE, 1, 256}}}};
}

uint64_t entry(void) {
    static const struct {
        DXGI_FORMAT texture, srv, target, uav;
        UINT16 levels; D3D12_RESOURCE_FLAGS flags; // of the target
        UINT wanted; // of the first texel, where all the bytes of the texture are 0x80
    } cases[] = {
        {DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_R8G8B8A8_UNORM,
         DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, 1, 0, 0x38043804},
        {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
         DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, 1, 0, 0x32e832e8},
        {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
         DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R32_FLOAT, 1, 0, 0x3f008081},
        {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
         DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R32_FLOAT, 3, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 0x3f008081},
    };
    enum { COUNT = sizeof(cases) / sizeof(*cases), SPAN = 2 * COUNT, WORDS = 3, PART = 256 * SIDE };
    ID3D12Resource *up, *read, *data, *output, *from[COUNT], *to[COUNT];
    ID3D12DescriptorHeap *heap;
    ID3D12RootSignature *roots[2];
    ID3D12PipelineState *pipelines[2];
    volatile UINT *bytes; // keeps the compiler from calling memset
    static const D3D12_DESCRIPTOR_RANGE both[] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0},
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 1}}, all = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, UINT32_MAX, 0, 0, 0};
    static const D3D12_ROOT_PARAMETER pair = {D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, {{2, both}}, 0},
        span[] = {{D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, {{1, &all}}, 0}, {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV}};
    static const D3D12_ROOT_SIGNATURE_DESC pair_desc = {1, &pair, 0, NULL, 0}, span_desc = {2, span, 0, NULL, 0};
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, PART, &up)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &data)) || FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &output)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, (COUNT + 1) * PART, &read)) || FAILED(heap_of(VIEWS, SPAN + WORDS, TRUE, &heap)))
        return 1;
    if (FAILED(program(&pair_desc, load_cs, sizeof(load_cs), &roots[0], &pipelines[0])) ||
        FAILED(program(&span_desc, span_cs, sizeof(span_cs), &roots[1], &pipelines[1])))
        return 2;
    if (FAILED(ID3D12Resource_Map(up, 0, NULL, (void **)&bytes)))
        return 3;
    for (UINT i = 0; i < PART / 4; ++i)
        bytes[i] = 0x80808080;
    for (UINT i = 0; i < 48; ++i)
        bytes[i + 16] = i + 100; // between two rows of the texture
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, roots[0]);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[0]);
    const D3D12_GPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
    for (UINT i = 0; i < COUNT; ++i) {
        const D3D12_SHADER_RESOURCE_VIEW_DESC in = {.Format = cases[i].srv, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D = {.MipLevels = 1}};
        const D3D12_UNORDERED_ACCESS_VIEW_DESC out = {.Format = cases[i].uav, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
        if (FAILED(image(cases[i].texture, 1, 0, D3D12_RESOURCE_STATE_COPY_DEST, &from[i])) ||
            FAILED(image(cases[i].target, cases[i].levels, cases[i].flags | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                         D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &to[i])))
            return 0x40 + i;
        const D3D12_TEXTURE_COPY_LOCATION whole = {from[i], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            texels = placed(up, 0, cases[i].texture);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &whole, 0, 0, 0, &texels, NULL);
        transition(list, from[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        ID3D12Device_CreateShaderResourceView(dev, from[i], &in, slot_of(heap, VIEWS, 2 * i));
        ID3D12Device_CreateUnorderedAccessView(dev, to[i], NULL, &out, slot_of(heap, VIEWS, 2 * i + 1));
        const D3D12_GPU_DESCRIPTOR_HANDLE at = {first.ptr + 2 * i * step};
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, at);
        ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
        transition(list, to[i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION source = {to[i], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            result = placed(read, i * PART, cases[i].target);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &result, 0, 0, 0, &source, NULL);
    }
    // Two buffers of 16 bytes per element around one of 4, where every device can start.
    ID3D12GraphicsCommandList_CopyBufferRegion(list, data, 0, up, 64, 192);
    transition(list, data, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    for (UINT i = 0; i < WORDS; ++i) {
        const D3D12_SHADER_RESOURCE_VIEW_DESC in = {.ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {.FirstElement = i == 1 ? 16 : 4 * i, .NumElements = 1, .StructureByteStride = i == 1 ? 4 : 16}};
        ID3D12Device_CreateShaderResourceView(dev, data, &in, slot_of(heap, VIEWS, SPAN + i));
    }
    const D3D12_GPU_DESCRIPTOR_HANDLE at = {first.ptr + SPAN * step};
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, roots[1]);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[1]);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, at);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 1, ID3D12Resource_GetGPUVirtualAddress(output));
    ID3D12GraphicsCommandList_Dispatch(list, 2, 1, 1);
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, COUNT * PART, output, 0, 8);
    const UINT *results = finish(read);
    if (!results)
        return 5;
    for (UINT i = 0; i < COUNT; ++i)
        if (results[i * PART / 4] != cases[i].wanted)
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i * PART / 4];
    if (results[COUNT * PART / 4] != 101 || results[COUNT * PART / 4 + 1] != 133)
        return UINT64_C(0xbae) << 48 | (UINT64)results[COUNT * PART / 4 + 1] << 32 | results[COUNT * PART / 4];
    return 0x51201012;
}
