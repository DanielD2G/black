// Packed sprite data, three independent constants and a BGRA8 flip chain.
// The second draw uses a DSV and must occlude the final green triangle.
#include "pipeline12.h"
#include "dxil/resourceviews.h"
#include <dxgi1_4.h>

enum { SIDE = 64 };
#if defined(BLACK_D24)
#define RESOURCE_DEPTH DXGI_FORMAT_R24G8_TYPELESS
#define VIEW_DEPTH DXGI_FORMAT_D24_UNORM_S8_UINT
#elif defined(BLACK_D16)
#define RESOURCE_DEPTH DXGI_FORMAT_R16_TYPELESS
#define VIEW_DEPTH DXGI_FORMAT_D16_UNORM
#else
#define RESOURCE_DEPTH DXGI_FORMAT_R32_TYPELESS
#define VIEW_DEPTH DXGI_FORMAT_D32_FLOAT
#endif
typedef struct {
    float position[4];
    uint8_t rgba[4];
    float uv[2], scale[3];
} Sprite;
static const D3D12_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, offsetof(Sprite, position), 0, 0},
    {"COLOR", 0, DXGI_FORMAT_R8G8B8A8_UNORM, 0, offsetof(Sprite, rgba), 0, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, offsetof(Sprite, uv), 0, 0},
    {"NORMAL", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, offsetof(Sprite, scale), 0, 0},
};
#define VERTEX(x, y, z, r, g, b) {{x, y, z, 1}, {r, g, b, 255}, {x, y}, {1, 1, 1}}
#define TRIANGLE(z, r, g, b) VERTEX(-1, 1, z, r, g, b), VERTEX(3, 1, z, r, g, b), VERTEX(-1, -3, z, r, g, b)
static const Sprite vertices[] = {
    TRIANGLE(0, 255, 0, 0),
    TRIANGLE(0.25f, 0, 0, 255),
    TRIANGLE(0.75f, 0, 255, 0),
};
#undef TRIANGLE
#undef VERTEX

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *chain;
    ID3D12Resource *target, *depth, *upload;
    ID3D12DescriptorHeap *colors, *depths;
    const D3D12_COMMAND_QUEUE_DESC direct = {0};
    const DXGI_SWAP_CHAIN_DESC1 display = {
        .Width = SIDE, .Height = SIDE, .Format = DXGI_FORMAT_B8G8R8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 3, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)))
        return 1;
#ifdef BLACK_EARLY_TARGET
    // A render target that exists before the swap chain has nothing to do with it.
    const D3D12_HEAP_PROPERTIES early = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC offscreen = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = 2 * SIDE, .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    ID3D12Resource *other;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &early, 0, &offscreen, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                    NULL, &IID_ID3D12Resource, (void **)&other)))
        return 1;
#endif
    if (FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &chain)) ||
        FAILED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D12Resource, (void **)&target)))
        return 1;

    const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_DESC ds = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = SIDE, .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = RESOURCE_DEPTH, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_DESCRIPTOR_HEAP_DESC rt = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    const D3D12_DESCRIPTOR_HEAP_DESC z = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 1};
    void *mapped;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &rt, &IID_ID3D12DescriptorHeap, (void **)&colors)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &z, &IID_ID3D12DescriptorHeap, (void **)&depths)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &gpu, 0, &ds, D3D12_RESOURCE_STATE_DEPTH_WRITE,
                                                    NULL, &IID_ID3D12Resource, (void **)&depth)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 2;
    __builtin_memcpy(mapped, vertices, sizeof(vertices));
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(colors);
    D3D12_CPU_DESCRIPTOR_HANDLE dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depths);
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = VIEW_DEPTH, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);
    ID3D12Device_CreateDepthStencilView(device, depth, &view, dsv);

    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *blend, *test;
    D3D12_ROOT_PARAMETER params[3] = {0};
    for (unsigned i = 0; i < 3; ++i) {
        params[i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        params[i].Constants = (D3D12_ROOT_CONSTANTS){i, 0, 4};
        params[i].ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX;
    }
    D3D12_ROOT_SIGNATURE_DESC signature = root_desc;
    signature.NumParameters = 3;
    signature.pParameters = params;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.RTVFormats[0] = display.Format;
    desc.VS = (D3D12_SHADER_BYTECODE){sprite_vs, sizeof(sprite_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){sprite_ps, sizeof(sprite_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){elements, 4};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RasterizerState.FrontCounterClockwise = TRUE;
    desc.BlendState.IndependentBlendEnable = TRUE;
#if defined(BLACK_D24) || defined(BLACK_D16)
    desc.BlendState.RenderTarget[0].BlendEnable = TRUE;
    desc.BlendState.RenderTarget[0].DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
    desc.BlendState.RenderTarget[0].DestBlendAlpha = D3D12_BLEND_INV_SRC_ALPHA;
#endif
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&blend)))
        return 4;
    desc.BlendState.RenderTarget[0].BlendEnable = FALSE;
    desc.DSVFormat = view.Format;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&test)))
        return 5;

    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices), sizeof(vertices[0])};
    const D3D12_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT left = {0, 0, SIDE / 2, SIDE}, right = {SIDE / 2, 0, SIDE, SIDE};
    const float clear[4] = {0, 1, 0, 1};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    const float zero[4] = {0}, one[4] = {1, 1, 1, 1};
    for (unsigned i = 0; i < 3; ++i)
        ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, i, 4, i == 2 ? one : zero, 0);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, blend);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &left);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, test);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &right);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 3, 0);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 6, 0);
    transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 6;
    ID3D12CommandList *commands = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &commands);
    if (FAILED(IDXGISwapChain1_Present(chain, 0, 0)) || FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)))
        return 7;
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12PipelineState_Release(test);
    ID3D12PipelineState_Release(blend);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(depths);
    ID3D12DescriptorHeap_Release(colors);
    ID3D12Resource_Release(depth);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(target);
#ifdef BLACK_EARLY_TARGET
    ID3D12Resource_Release(other);
#endif
    IDXGISwapChain1_Release(chain);
    IDXGIFactory2_Release(factory);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    return ID3D12Device_Release(device) ? 8 : 0xb6121000;
}
