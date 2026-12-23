#include "pipeline12.h"
#include <dxgi1_4.h>
#include <string.h>
#include "frame_timer.h"
#include "sprite_grid.h"
#include "textured12.h"

static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {
    .ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static const DXGI_SWAP_CHAIN_DESC1 display = {
    .Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
    .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
static const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};

static int textures(ID3D12DescriptorHeap *bindings, UINT stride) {
    ID3D12Resource *upload;
    void *mapped;
    if (FAILED(upload_buffer(512 * TEXTURES, &upload)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 0;
    for (UINT i = 0; i < TEXTURES; ++i)
        for (UINT y = 0; y < 2; ++y)
            for (UINT x = 0; x < 2; ++x)
                ((UINT *)mapped)[128*i + 64*y + x] = sprite_texel(i, x, y);
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_RESOURCE_DESC t = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 2, .Height = 2,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = display.Format, .SampleDesc = {1, 0}};
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(bindings);
    for (UINT i = 0; i < TEXTURES; ++i) {
        ID3D12Resource *tex;
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &t, D3D12_RESOURCE_STATE_COPY_DEST,
                                                        NULL, &IID_ID3D12Resource, (void **)&tex)))
            return 0;
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {512 * i, {t.Format, 2, 2, 1, 256}}};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = tex, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        transition(list, tex, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = t.Format, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
        ID3D12Device_CreateShaderResourceView(dev, tex, &srv, slot);
        slot.ptr += stride;
    }
    return submit_frames(NULL, 0);
}

uint64_t entry(void) {
    FrameTimer timer = {0};
    begin_probe(&timer);
    prepare();
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    IDXGISwapChain3 *swap;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)))
        return 2;
    IDXGISwapChain1_Release(base);
    ID3D12Resource *back[2], *color, *depth, *verts;
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&back[i])))
            return 3;
    D3D12_RESOURCE_DESC t = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = WIDTH, .Height = HEIGHT,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = display.Format, .SampleDesc = {4, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &t, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                     NULL, &IID_ID3D12Resource, (void **)&color)))
        return 4;
    t.Format = DXGI_FORMAT_D32_FLOAT;
    t.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &t, D3D12_RESOURCE_STATE_DEPTH_WRITE,
                                                     NULL, &IID_ID3D12Resource, (void **)&depth)))
        return 5;
    ID3D12DescriptorHeap *rt, *ds, *bindings;
    D3D12_DESCRIPTOR_HEAP_DESC h = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&rt)))
        return 9;
    h.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&ds)))
        return 10;
    h.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    h.NumDescriptors = TEXTURES;
    h.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&bindings)))
        return 11;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt);
    D3D12_CPU_DESCRIPTOR_HANDLE dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(ds);
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = t.Format, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DMS};
    ID3D12Device_CreateRenderTargetView(dev, color, NULL, rtv);
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv);
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 5;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.MultisampleEnable = TRUE;
    desc.SampleDesc.Count = 4;
    desc.DSVFormat = t.Format;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    D3D12_RENDER_TARGET_BLEND_DESC *blend = &desc.BlendState.RenderTarget[0];
    blend->BlendEnable = TRUE;
    blend->SrcBlend = D3D12_BLEND_SRC_ALPHA;
    blend->DestBlend = blend->DestBlendAlpha = D3D12_BLEND_INV_SRC_ALPHA;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 12;
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, h.Type);
    D3D12_GPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(bindings);
    if (!textures(bindings, stride) || FAILED(upload_buffer(sizeof(poses[0]), &verts)))
        return 13;
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(verts), sizeof(poses[0]), sizeof(Vertex)};
    D3D12_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
    D3D12_RECT clip = {0, 0, WIDTH, HEIGHT};
    const float black[] = {0, 0, 0, 1};
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        void *mapped;
        if (!reset(pso) || FAILED(ID3D12Resource_Map(verts, 0, NULL, &mapped)))
            return 14;
        memcpy(mapped, poses[frame & 1], sizeof(poses[0]));
        ID3D12Resource_Unmap(verts, 0, NULL);
        ID3D12Resource *target = back[IDXGISwapChain3_GetCurrentBackBufferIndex(swap)];
        transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RESOLVE_DEST);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &bindings);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
        for (UINT i = 0; i < DRAWS; ++i) {
            D3D12_GPU_DESCRIPTOR_HANDLE slot = {first.ptr + ((frame + i) % TEXTURES) * stride};
            ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, slot);
            ID3D12GraphicsCommandList_DrawInstanced(list, VERTS, 1, i * VERTS, 0);
        }
        transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
        ID3D12GraphicsCommandList_ResolveSubresource(list, target, 0, color, 0, display.Format);
        transition(list, target, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_PRESENT);
        transition(list, color, D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        if (!submit_frames(swap, 0))
            return 15;
        if (!frame)
            first_present(&timer);
    }
    return finish_probe(&timer, (IDXGISwapChain *)swap);
}
