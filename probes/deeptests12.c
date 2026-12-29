// Draws that only test a depth of several samples take turns with those that write it. The
// guest denies that shaders read the depth, so that all of them fit in one pass. The suite
// counts the draws of each pass.
#include "small12.h"
#include <dxgi1_4.h>

enum { SAMPLES = 4, DRAWS = 16 };
static const float corners[3][6] = {{-1, 1, .5f, 1, 0, 0}, {3, 1, .5f, 1, 2, 0}, {-1, -3, .5f, 1, 0, 2}};
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {.AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {{"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, 0, 0},
                                                  {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, 0, 0}};

static HRESULT image(DXGI_FORMAT format, UINT samples, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state,
                     ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {samples, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    static const float red[4] = {1, 0, 0, 1}, black[4] = {0, 0, 0, 1};
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *color, *depth, *texture, *flat, *back, *read, *vertices;
    ID3D12DescriptorHeap *colors, *depths, *views;
    ID3D12RootSignature *root;
    ID3D12PipelineState *writes, *tests;
    ID3DBlob *blob;
    void *mapped;
    if (FAILED(start()) || FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &display, NULL,
                                                    NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)))
        return 1;
    if (FAILED(image(DXGI_FORMAT_R8G8B8A8_UNORM, SAMPLES, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                     D3D12_RESOURCE_STATE_RENDER_TARGET, &color)) ||
        FAILED(image(DXGI_FORMAT_D32_FLOAT, SAMPLES,
                     D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
                     D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(target(&texture)) || FAILED(target(&flat)) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256 * 64, &read)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(corners), &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 3, FALSE, &colors)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, FALSE, &depths)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1, TRUE, &views)))
        return 2;
    __builtin_memcpy(mapped, corners, sizeof(corners));
    const D3D12_CPU_DESCRIPTOR_HANDLE scene = slot_of(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0),
        source = slot_of(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1), shown = slot_of(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2),
        dsv = slot_of(depths, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0);
    ID3D12Device_CreateRenderTargetView(dev, color, NULL, scene);
    ID3D12Device_CreateRenderTargetView(dev, texture, NULL, source);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, shown);
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, dsv);
    ID3D12Device_CreateShaderResourceView(dev, texture, NULL, slot_of(views, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 0));

    D3D12_ROOT_SIGNATURE_DESC one = root_desc;
    one.NumParameters = one.NumStaticSamplers = 1;
    one.pParameters = &table;
    one.pStaticSamplers = &point;
    if (FAILED(D3D12SerializeRootSignature(&one, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RasterizerState.MultisampleEnable = TRUE;
    desc.SampleDesc.Count = SAMPLES;
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS_EQUAL;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&writes)))
        return 4;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ZERO;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&tests)))
        return 5;

    ID3D12GraphicsCommandList_ClearRenderTargetView(list, source, red, 0, NULL);
    transition(list, texture, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, scene, black, 0, NULL);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &scene, FALSE, &dsv);
    view_all();
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views));
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    const D3D12_VERTEX_BUFFER_VIEW view = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(corners), sizeof(*corners)};
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &view);
    for (UINT i = 0; i < DRAWS; ++i) {
        ID3D12GraphicsCommandList_SetPipelineState(list, i % 2 ? tests : writes);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    }
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    transition(list, flat, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, flat, 0, color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    transition(list, flat, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
    read_target(flat, read);
    transition(list, back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, shown, red, 0, NULL);
    transition(list, back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    const UINT *results = finish(read);
    if (!results || FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 6;
    return results[0] == 0xff0000ff && results[64 * 63 + 63] == 0xff0000ff ? 0x5120101f : results[0];
}
