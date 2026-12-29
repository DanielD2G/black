#include "pipeline12.h"
#include <dxgi1_5.h>

enum { WIDTH = 512, HEIGHT = 16 };
static const float quad[][6] = {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, .MaxAnisotropy = 1,
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER,
    .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back, *line, *vertices;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)))
        return 1;
    const D3D12_RESOURCE_DESC strip = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE1D, .Width = WIDTH,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_B8G8R8A8_TYPELESS,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(quad),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT}, cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &strip, rt, NULL,
                                                    &IID_ID3D12Resource, (void **)&line)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&vertices)))
        return 2;
    void *mapped;
    const D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Resource_Map(vertices, 0, &none, &mapped))) return 3;
    for (UINT i = 0; i < sizeof(quad); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)quad)[i];
    ID3D12Resource_Unmap(vertices, 0, NULL);
    const D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(quad), sizeof(quad[0])};

    ID3D12DescriptorHeap *rtvs, *views;
    const D3D12_DESCRIPTOR_HEAP_DESC outputs = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    const D3D12_DESCRIPTOR_HEAP_DESC inputs = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 1, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &outputs, &IID_ID3D12DescriptorHeap, (void **)&rtvs)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &inputs, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 4;
    const D3D12_CPU_DESCRIPTOR_HANDLE screen = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs);
    const D3D12_CPU_DESCRIPTOR_HANDLE row = {screen.ptr + ID3D12Device_GetDescriptorHandleIncrementSize(dev, outputs.Type)};
    const D3D12_RENDER_TARGET_VIEW_DESC rtv = {.Format = DXGI_FORMAT_B8G8R8A8_UNORM,
        .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1D};
    const D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = rtv.Format, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture1D.MipLevels = 1};
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, screen);
    ID3D12Device_CreateRenderTargetView(dev, line, &rtv, row);
    ID3D12Device_CreateShaderResourceView(dev, line, &srv, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views));

    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *paint, *sample;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root))) return 5;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){solid_ps, sizeof(solid_ps)};
    desc.RTVFormats[0] = rtv.Format;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&paint)))
        return 6;
    desc.PS = (D3D12_SHADER_BYTECODE){line_ps, sizeof(line_ps)};
    desc.RTVFormats[0] = display.Format;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&sample)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, paint,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list))) return 7;

    const float blue[] = {0, 0, 1, 1};
    const D3D12_VIEWPORT thin = {0, 0, WIDTH, 1, 0, 1}, full = {0, 0, WIDTH, HEIGHT, 0, 1};
    const D3D12_RECT clip = {87, 0, 399, 1}, all = {0, 0, WIDTH, HEIGHT};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &thin);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &row, FALSE, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, row, blue, 0, NULL);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    transition(list, line, rt, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    transition(list, back, D3D12_RESOURCE_STATE_PRESENT, rt);
    ID3D12GraphicsCommandList_SetPipelineState(list, sample);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &screen, FALSE, NULL);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0,
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views));
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &full);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &all);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    transition(list, back, rt, D3D12_RESOURCE_STATE_PRESENT);
    if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 8;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(IDXGISwapChain1_Present(swap, 1, 0)) ||
        FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL))) return 9;
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(sample);
    ID3D12PipelineState_Release(paint);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(views);
    ID3D12DescriptorHeap_Release(rtvs);
    ID3D12Resource_Release(vertices);
    ID3D12Resource_Release(line);
    ID3D12Resource_Release(back);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0x1d140001;
}
