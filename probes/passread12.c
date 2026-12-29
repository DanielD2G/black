// A partial clear starts a pass. The next barrier makes the previous draw's target
// readable, then a blit samples it without changing the new target. The first
// read consumes a deferred full clear. The other seven read previous draws.
#include "small12.h"
#include "dxil/sample_vs.h"
#include "dxil/sample_ps.h"

enum { ROUNDS = 8, SIDE = 64, PIXELS = SIDE * SIDE };
static const float corners[][6] = {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {{"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, 0, 0},
                                                 {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, 0, 0}};
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 1, 0};
static const D3D12_ROOT_PARAMETER params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 0}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 1}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX}};
static const D3D12_STATIC_SAMPLER_DESC point = {.AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .RegisterSpace = 1,
    .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static UINT expected[2][PIXELS];

uint64_t entry(void) {
    ID3D12Resource *image[2], *vertices, *read;
    ID3D12DescriptorHeap *colors, *views;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[2];
    D3D12_GPU_DESCRIPTOR_HANDLE srv[2];
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    ID3DBlob *blob;
    void *mapped;
    if (FAILED(start()) || FAILED(target(&image[0])) || FAILED(target(&image[1])) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, sizeof(expected), &read)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 512, &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2, FALSE, &colors)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 2, TRUE, &views)))
        return 1;
    __builtin_memcpy(mapped, corners, sizeof(corners));
    // sample_vs reads tint.xy and uvScale[7].xy in two register spaces.
    static const float transform[32] = {[28] = 1, [29] = 1};
    __builtin_memcpy((BYTE *)mapped + 256, transform, sizeof(transform));
    ID3D12Resource_Unmap(vertices, 0, NULL);
    const D3D12_ROOT_SIGNATURE_DESC sig = {3, params, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    if (FAILED(D3D12SerializeRootSignature(&sig, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){sample_vs66, sizeof(sample_vs66)};
    desc.PS = (D3D12_SHADER_BYTECODE){sample_ps66, sizeof(sample_ps66)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 3;

    const D3D12_DESCRIPTOR_HEAP_TYPE type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    for (UINT i = 0; i < 2; ++i) {
        rtv[i] = slot_of(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, i);
        srv[i] = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
        srv[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, type);
        ID3D12Device_CreateRenderTargetView(dev, image[i], NULL, rtv[i]);
        ID3D12Device_CreateShaderResourceView(dev, image[i], NULL, slot_of(views, type, i));
        const float initial[] = {1 - i, 0, i, 1};
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[i], initial, 0, NULL);
        for (UINT p = 0; p < PIXELS; ++p)
            expected[i][p] = i ? 0xffff0000 : 0xff0000ff;
    }
    view_all();
    ID3D12GraphicsCommandList_SetPipelineState(list, pso);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    const D3D12_GPU_VIRTUAL_ADDRESS base = ID3D12Resource_GetGPUVirtualAddress(vertices);
    for (UINT i = 1; i <= 2; ++i)
        ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, i, base + 256);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    const D3D12_VERTEX_BUFFER_VIEW view = {base, sizeof(corners), sizeof(*corners)};
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &view);

    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    const D3D12_RESOURCE_STATES sample = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE |
                                         D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    for (UINT i = 0; i < ROUNDS; ++i) {
        const UINT src = i & 1, dst = src ^ 1;
        const LONG left = 16 * (i % 4), top = 16 + 16 * (i / 4);
        const D3D12_RECT clear = {left, top, left + 16, top + 16};
        const D3D12_RECT draw = {0, top + 4, left + 8, top + 12};
        const UINT green = 32 + i * 28;
        const float color[] = {0, green / 255.f, 0, 1};
        if (i)
            transition(list, image[dst], sample, rt);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[dst], color, 1, &clear);
        transition(list, image[src], rt, sample);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv[dst], FALSE, NULL);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &draw);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, srv[src]);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);

        // Copy earlier tiles and overwrite only part of the new clear.
        for (LONG y = clear.top; y < clear.bottom; ++y)
            for (LONG x = clear.left; x < clear.right; ++x)
                expected[dst][y * SIDE + x] = 0xff000000 | (green << 8);
        for (LONG y = draw.top; y < draw.bottom; ++y)
            for (LONG x = draw.left; x < draw.right; ++x)
                expected[dst][y * SIDE + x] = expected[src][y * SIDE + x];
    }
    for (UINT i = 0; i < 2; ++i) {
        transition(list, image[i], i == (ROUNDS & 1) ? rt : sample, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION from = {image[i], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {i * sizeof(expected[0]),
                {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, SIDE * 4}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    const UINT *pixels = finish(read);
    if (!pixels)
        return 4;
    for (UINT i = 0; i < 2 * PIXELS; ++i)
        if (pixels[i] != expected[i / PIXELS][i % PIXELS])
            return 0xbad0000000000000ull | ((uint64_t)i << 32) | pixels[i];
    return 2 * PIXELS;
}
