#include "pipeline12.h"
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif
#ifdef BLACK_DEPTH_S8
#define DSV_FORMAT DXGI_FORMAT_D32_FLOAT_S8X24_UINT
#else
#define DSV_FORMAT DXGI_FORMAT_D32_FLOAT
#endif
#if defined(BLACK_DEPTH_OUTPUT) || defined(BLACK_DEPTH_CLAMP)
#include "depth_ps.h"
#endif

_Static_assert(sizeof(D3D12_DEPTH_STENCIL_VIEW_DESC) == 24 &&
                   offsetof(ID3D12DeviceVtbl, CreateDepthStencilView) == 21 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, OMSetStencilRef) == 24 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, ClearDepthStencilView) == 47 * 8,
               "D3D12 depth ABI");

#define LAYER(z, r, g, b) {{-1, 1, z, 1, r, g, b, 1}, {3, 1, z, 1, r, g, b, 1}, {-1, -3, z, 1, r, g, b, 1}}
enum { RED, GREEN, BLUE, YELLOW, WHITE, CYAN, BLACK, SAMPLE, BACK, SIDE = 64 };
static const float vertices[][3][8] = {
    [RED] = LAYER(0.625f, 1, 0, 0),
    [GREEN] = LAYER(0.25f, 0, 1, 0),
    [BLUE] = LAYER(0.5f, 0, 0, 1),
    [YELLOW] = LAYER(0.5f, 1, 1, 0),
    [WHITE] = LAYER(0.875f, 1, 1, 1),
    [CYAN] = LAYER(0.375f, 0, 1, 1),
#ifdef BLACK_DEPTH_CLAMP
    [SAMPLE] = LAYER(1.25f, 0, 0, 0),
    [BACK] = LAYER(-0.25f, 0, 0, 0),
#elif defined(BLACK_DEPTH_ONLY)
    [SAMPLE] = {{-1, 1, 0.3046875f, 1}, {3, 1, 0.8046875f, 1}, {-1, -3, 0.3046875f, 1}},
#endif
#ifdef BLACK_STENCIL
    [BACK] = {{-1, 1, 0.5f, 1, 1, 0, 0, 1}, {-1, -3, 0.5f, 1, 1, 0, 0, 1}, {3, 1, 0.5f, 1, 1, 0, 0, 1}},
#endif
#ifdef BLACK_DEPTH_SAMPLE
    [SAMPLE] = {{-1, 1, 0.25f, 1, 0, 0}, {3, 1, 0.25f, 1, 2, 0}, {-1, -3, 0.25f, 1, 0, 2}},
#endif
};
#ifdef BLACK_DEPTH_SAMPLE
enum { VIEWS = 2, TEST_MODE = 3 };
static const UINT rgba[] = {0xff00009f, 0xff000080, 0xff000040, 0xff000060, 0xff0000ff, 0xff000020, 0xff00ff00};
static const BYTE strips[] = {0, 1, 2, 2, 3, 6, 4, 5};
static const D3D12_DESCRIPTOR_RANGE range_srv = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {
    .ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range_srv}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
#elif defined(BLACK_VERTEX10)
enum { VIEWS = 1, TEST_MODE = 11, FORMATS = 4, OFFSET = 16 };
static const DXGI_FORMAT formats[FORMATS] = {
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM};
static const UINT values[FORMATS] = {0x000003ff, 0x400ffc00, 0xbff00000, 0xeaa557ff};
static const UINT rgba[] = {0x000000ff, 0x5500ff00, 0xaaff0000, 0xffaa55ff, 0xff000000};
static const BYTE strips[] = {0, 1, 2, 3, 4, 4, 4, 4};
#elif defined(BLACK_VERTEX16)
enum { VIEWS = 1, TEST_MODE = 10, FORMATS = 5, OFFSET = 18 };
static const DXGI_FORMAT formats[FORMATS] = {
    DXGI_FORMAT_R16_FLOAT, DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16_SNORM,
    DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8G8_SNORM};
static const uint16_t values[FORMATS] = {0x3600, 0x4000, 0x6000, 0xd025, 0xe020};
static const UINT rgba[] = {0xff000060, 0xff000040, 0xff0000bf, 0xff00d025, 0xff000040, 0xff000000};
static const BYTE strips[] = {0, 1, 2, 3, 4, 5, 5, 5};
#else
static const UINT rgba[] = {
    [RED] = 0xff0000ff, [GREEN] = 0xff00ff00, [BLUE] = 0xffff0000, [YELLOW] = 0xff00ffff,
    [WHITE] = 0xffffffff, [CYAN] = 0xffffff00, [BLACK] = 0xff000000};
#ifdef BLACK_DEPTH_READ
enum { VIEWS = 2, TEST_MODE = 1 };
static const BYTE strips[] = {RED, YELLOW, CYAN, CYAN, CYAN, GREEN, WHITE, BLACK};
#elif defined(BLACK_STENCIL)
enum { VIEWS = 1, TEST_MODE = 4 };
static const BYTE strips[] = {RED, RED, GREEN, GREEN, BLUE, YELLOW, CYAN, WHITE};
#elif defined(BLACK_DEPTH_ONLY)
enum { VIEWS = 1, TEST_MODE = 9 };
static const BYTE strips[] = {BLACK, BLUE, BLACK, BLUE, BLACK, CYAN, BLACK, BLUE};
#elif defined(BLACK_DEPTH_OUTPUT)
enum { VIEWS = 1, TEST_MODE = 2 };
// SV_Depth puts blue (0.125) in front of red (0.25), and green (0.5) behind both.
static const BYTE strips[] = {RED, BLUE, BLUE, BLUE, RED, RED, RED, BLACK};
#else
enum { VIEWS = 1, TEST_MODE = 0 };
static const BYTE strips[] = {RED, BLUE, GREEN, GREEN, GREEN, GREEN, RED, BLACK};
#endif
#endif

static void draw(ID3D12GraphicsCommandList *list, UINT layer, LONG left, LONG right) {
    D3D12_RECT rect = {left, 0, right, SIDE};
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 3 * layer, 0);
}

static UINT64 serial;

#if defined(BLACK_SPLIT) || defined(BLACK_TILE_INPUT)
// Finishes what the list holds, so that a clear and the draws after it are apart.
static int split(ID3D12CommandQueue *queue, ID3D12Fence *fence, ID3D12CommandAllocator *allocator,
                 ID3D12GraphicsCommandList *list, ID3D12PipelineState *state) {
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, ++serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) &&
           SUCCEEDED(ID3D12CommandAllocator_Reset(allocator)) &&
           SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, allocator, state));
}
#endif

static HRESULT resource(ID3D12Device *dev, D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info,
                        D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                              &IID_ID3D12Resource, (void **)out);
}

#if defined(BLACK_DEPTH_S8) && !defined(BLACK_STENCIL)
static int placed_depth(ID3D12Device *dev, D3D12_RESOURCE_DESC texture) {
    texture.Width = 1920;
    texture.Height = 1080;
    D3D12_RESOURCE_ALLOCATION_INFO size = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (size.SizeInBytes < 254 * 65536 || size.Alignment != 65536)
        return 0;
    D3D12_HEAP_DESC heap = {.SizeInBytes = size.SizeInBytes, .Alignment = size.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *block;
    if (FAILED(ID3D12Device_CreateHeap(dev, &heap, &IID_ID3D12Heap, (void **)&block)))
        return 0;
    ID3D12Resource *depth = (ID3D12Resource *)(uintptr_t)1;
    const D3D12_RESOURCE_STATES write = D3D12_RESOURCE_STATE_DEPTH_WRITE;
    D3D12_CLEAR_VALUE clear = {.Format = DXGI_FORMAT_D32_FLOAT, .DepthStencil = {0.75f, 17}};
    if (ID3D12Device_CreatePlacedResource(dev, block, 0, &texture, write, &clear,
                                          &IID_ID3D12Resource, (void **)&depth) != E_INVALIDARG || depth)
        return 0;
    clear.Format = DSV_FORMAT;
    if (ID3D12Device_CreatePlacedResource(dev, block, 0, &texture, write, &clear,
                                          &IID_ID3D12Resource, (void **)&depth) != S_OK || !depth ||
        ID3D12Heap_Release(block) != 0)
        return 0;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(depth);
    return actual.Format == texture.Format && actual.Width == texture.Width &&
           actual.Height == texture.Height && ID3D12Resource_Release(depth) == 0;
}
#endif

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                   (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    ID3D12Resource *color, *depth, *upload, *readback;
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE,
        .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
#ifdef BLACK_MSAA4
    ID3D12Resource *resolved;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_RESOLVE_DEST, &resolved)))
        return 91;
    texture.SampleDesc.Count = 4;
#endif
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = SIDE, .Height = SIDE, .Format = texture.Format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)))
        return 92;
#endif
#if defined(BLACK_REMOTE_BLIT) && !defined(BLACK_MSAA4)
    color = back;
#else
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_RENDER_TARGET, &color)))
        return 2;
#endif
#ifdef BLACK_DEPTH_SAMPLE
    texture.Format = DXGI_FORMAT_R32_TYPELESS;
#elif defined(BLACK_DEPTH_S8) && defined(BLACK_DEPTH_READ)
    texture.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
#else
    texture.Format = DSV_FORMAT;
#endif
    texture.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
#ifdef BLACK_DEPTH_READ
    texture.Flags |= D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
#endif
#if defined(BLACK_DEPTH_S8) && !defined(BLACK_STENCIL)
    if (!placed_depth(dev, texture))
        return 23;
#endif
#ifdef DEPTH_WINDOW
    texture.Width = texture.Height = 2 * SIDE;
    texture.MipLevels = texture.DepthOrArraySize = 2;
#endif
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        !depth || color == depth)
        return 3;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(depth);
    if (actual.Format != texture.Format || actual.Width != texture.Width || actual.Height != texture.Height ||
        actual.MipLevels != texture.MipLevels || actual.DepthOrArraySize != texture.DepthOrArraySize ||
        actual.SampleDesc.Count != texture.SampleDesc.Count ||
        actual.SampleDesc.Quality || actual.Flags != texture.Flags)
        return 4;
    ID3D12DescriptorHeap *rt_heap, *ds_heap;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&rt_heap)))
        return 5;
    heap.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV;
    heap.NumDescriptors = VIEWS;
#ifdef BLACK_TILE_SCOPE
    heap.NumDescriptors++;
#endif
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&ds_heap)))
        return 6;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt_heap);
    D3D12_CPU_DESCRIPTOR_HANDLE dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(ds_heap);
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = DSV_FORMAT,
                                          .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
#ifdef DEPTH_WINDOW
    view.ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DARRAY;
    view.Texture2DArray = (D3D12_TEX2D_ARRAY_DSV){1, 1, 1};
#endif
#ifdef BLACK_MSAA4
    view.ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DMS;
#endif
    ID3D12Device_CreateRenderTargetView(dev, color, NULL, rtv);
#ifdef BLACK_S8_BAD_VIEW
    view.Format = DXGI_FORMAT_D32_FLOAT;
#elif defined(BLACK_S8_BAD_CLEAR)
    view.Flags = D3D12_DSV_FLAG_READ_ONLY_STENCIL;
#endif
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv);
#ifdef BLACK_TILE_SCOPE
    ID3D12Resource *spare;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_DEPTH_WRITE, &spare)))
        return 25;
    D3D12_CPU_DESCRIPTOR_HANDLE other = {dsv.ptr +
        ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_DSV)};
    ID3D12Device_CreateDepthStencilView(dev, spare, &view, other);
#endif
#if defined(BLACK_DEPTH_READ) || defined(BLACK_DEPTH_SAMPLE)
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_DSV);
    if (!stride)
        return 7;
    D3D12_CPU_DESCRIPTOR_HANDLE read_dsv = {dsv.ptr + stride};
    view.Flags = D3D12_DSV_FLAG_READ_ONLY_DEPTH;
#ifdef BLACK_DEPTH_S8
    view.Flags |= D3D12_DSV_FLAG_READ_ONLY_STENCIL;
#endif
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, read_dsv);
#endif

    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *less;
    D3D12_ROOT_SIGNATURE_DESC signature = root_desc;
#ifdef BLACK_DEPTH_SAMPLE
    ID3D12DescriptorHeap *srv_heap;
    heap = (D3D12_DESCRIPTOR_HEAP_DESC){D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1,
                                      D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 0};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&srv_heap)))
        return 19;
    D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = DXGI_FORMAT_R32_FLOAT,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
    ID3D12Device_CreateShaderResourceView(dev, depth, &srv,
        ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(srv_heap));
    signature.NumParameters = signature.NumStaticSamplers = 1;
    signature.pParameters = &table;
    signature.pStaticSamplers = &point;
#endif
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 8;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
#ifdef BLACK_DEPTH_OUTPUT
    desc.PS = (D3D12_SHADER_BYTECODE){depth_ps66, sizeof(depth_ps66)};
#else
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
#endif
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.DSVFormat = DSV_FORMAT;
#ifdef BLACK_S8_BAD_PIPELINE
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
#endif
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
#ifdef BLACK_DEPTH_ONLY
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS_EQUAL;
#endif
#ifdef BLACK_STENCIL
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = 0;
    desc.DepthStencilState.StencilEnable = TRUE;
    desc.DepthStencilState.StencilReadMask = 0xf0;
    desc.DepthStencilState.StencilWriteMask = 0x0f;
    desc.DepthStencilState.FrontFace = (D3D12_DEPTH_STENCILOP_DESC){
        D3D12_STENCIL_OP_ZERO, D3D12_STENCIL_OP_INVERT, D3D12_STENCIL_OP_REPLACE, D3D12_COMPARISON_FUNC_EQUAL};
    desc.DepthStencilState.BackFace = (D3D12_DEPTH_STENCILOP_DESC){
        D3D12_STENCIL_OP_REPLACE, D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP, D3D12_COMPARISON_FUNC_NEVER};
#endif
#if defined(BLACK_MS_VARIANT) || defined(BLACK_MS_MISMATCH) || defined(BLACK_MSAA4)
    desc.RasterizerState.MultisampleEnable = TRUE;
    desc.SampleDesc.Count = 4;
#ifdef BLACK_MS_VARIANT
    ID3D12PipelineState *variant;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&variant)))
        return 90;
    ID3D12PipelineState_Release(variant);
    desc.SampleDesc.Count = 1;
#endif
#endif
#if defined(BLACK_VERTEX16) || defined(BLACK_VERTEX10)
    D3D12_INPUT_ELEMENT_DESC elements[] = {input[0], input[1]};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){elements, 2};
    ID3D12PipelineState *layouts[FORMATS];
    for (UINT i = 0; i < FORMATS; ++i) {
        elements[1].Format = formats[i];
        elements[1].AlignedByteOffset = OFFSET + i * sizeof(values[0]);
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&layouts[i])))
            return 30 + i;
    }
    less = layouts[0];
    for (UINT i = 0; i < 2; ++i) {
        ID3D12PipelineState *bad = less;
        elements[1].Format = i ? DXGI_FORMAT_D16_UNORM : formats[0];
        elements[1].AlignedByteOffset = i ? OFFSET : OFFSET + 1;
        if (ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                     (void **)&bad) != E_INVALIDARG || bad)
            return 35 + i;
    }
#else
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&less)))
        return 9;
#endif
#ifdef BLACK_DEPTH_ONLY
    ID3D12PipelineState *always, *plain, *offset;
    desc.PS = (D3D12_SHADER_BYTECODE){0};
    desc.NumRenderTargets = 0;
    desc.RTVFormats[0] = DXGI_FORMAT_UNKNOWN;
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = 0;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_ALWAYS;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&always)))
        return 26;
#ifdef BLACK_DEPTH_CLAMP
    desc.RasterizerState.DepthClipEnable = FALSE;
#else
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_GREATER_EQUAL;
#endif
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&plain)))
        return 27;
#ifdef BLACK_DEPTH_CLAMP
    desc.PS = (D3D12_SHADER_BYTECODE){depth_ps66, sizeof(depth_ps66)};
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_GREATER_EQUAL;
#endif
    desc.RasterizerState.DepthBias = -1000;
    desc.RasterizerState.SlopeScaledDepthBias = -6.25f;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&offset)))
        return 28;
#endif
#ifdef BLACK_STENCIL
    ID3D12PipelineState *compare;
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
    desc.DepthStencilState.DepthEnable = FALSE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ZERO;
    desc.DepthStencilState.StencilReadMask = 0xff;
    desc.DepthStencilState.StencilWriteMask = 0;
    desc.DepthStencilState.FrontFace = desc.DepthStencilState.BackFace = (D3D12_DEPTH_STENCILOP_DESC){
        D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP, D3D12_STENCIL_OP_KEEP, D3D12_COMPARISON_FUNC_EQUAL};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&compare)))
        return 25;
#endif
#ifdef BLACK_DEPTH_READ
    ID3D12PipelineState *greater_equal;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ZERO;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_GREATER_EQUAL;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&greater_equal)))
        return 10;
#endif
#ifdef BLACK_DEPTH_SAMPLE
    ID3D12PipelineState *sample, *sample_test, *test_only;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ZERO;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&test_only)))
        return 23;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&sample_test)))
        return 20;
    desc.DepthStencilState.DepthEnable = FALSE;
    desc.DSVFormat = DXGI_FORMAT_UNKNOWN;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&sample)))
        return 21;
#endif
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)))
        return 11;
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 12;
    for (UINT i = 0; i < sizeof(vertices); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)vertices)[i];
#if defined(BLACK_VERTEX16) || defined(BLACK_VERTEX10)
    for (UINT v = 0; v < 3; ++v)
        __builtin_memcpy((BYTE *)mapped + v * sizeof(vertices[0][0]) + OFFSET, values, sizeof(values));
#endif
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices),
                                   sizeof(vertices[0][0])};
    buffer.Width = SIDE * SIDE * 4;
#ifdef BLACK_TILE_COPY
    ID3D12Resource *scratch;
    buffer.Width = sizeof(vertices);
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &scratch)))
        return 94;
    buffer.Width = SIDE * SIDE * 4 + sizeof(vertices);
#endif
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &readback)))
        return 13;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, allocator, less,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 14;
#ifdef BLACK_TILE_INPUT
    // One transfer batch, then two draws that each first read a different buffer.
    ID3D12Resource *inputs[2];
    buffer.Width = sizeof(vertices);
    for (UINT i = 0; i < 2; ++i) {
        if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &inputs[i])))
            return 96;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, inputs[i], 0, upload, 0, sizeof(vertices));
        transition(list, inputs[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER);
    }
    buffer.Width = SIDE * SIDE * 4;
    if (!split(queue, fence, allocator, list, less))
        return 97;
    vb.BufferLocation = ID3D12Resource_GetGPUVirtualAddress(inputs[0]);
#endif
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    static const FLOAT black[4] = {0, 0, 0, 1};
#if defined(BLACK_REMOTE_BLIT) && !defined(BLACK_MSAA4)
    transition(list, color, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
#ifdef BLACK_DEPTH_S8
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv,
        D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, 0.25f, 17, 0, NULL);
#endif
#ifdef BLACK_TILE_STENCIL
    // The first draw fails depth, inverting 0x11 to 0x1e only on the right.
    // A transfer closes the pass. Clearing depth must preserve both stencil values.
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x12);
    draw(list, RED, 56, SIDE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 0, upload, 0, 4);
#endif
#ifdef BLACK_TILE_SCOPE
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.125f, 0, 0, NULL);
    draw(list, GREEN, 0, SIDE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 0, upload, 0, 4);
#endif
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.75f, 0, 0, NULL);
#ifdef BLACK_SPLIT
    if (!split(queue, fence, allocator, list, less))
        return 40;
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
#endif
#ifdef BLACK_DEPTH_ONLY
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 0, NULL, FALSE, &dsv);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.25f, 0, 0, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, always);
#ifdef BLACK_DEPTH_CLAMP
    draw(list, SAMPLE, 0, 8);
    ID3D12GraphicsCommandList_SetPipelineState(list, plain);
    draw(list, SAMPLE, 8, 32);
    draw(list, BACK, 16, 24);
    ID3D12GraphicsCommandList_SetPipelineState(list, always);
    draw(list, BACK, 24, 32);
    ID3D12GraphicsCommandList_SetPipelineState(list, offset);
    // SV_Depth changes red from 0.625 to 0.25 and blue from 0.5 to 0.125 without an RTV.
    draw(list, RED, 32, 40);
    draw(list, CYAN, 40, 48);
    draw(list, BLUE, 48, 56);
    draw(list, WHITE, 56, 64);
#else
    draw(list, RED, 8, 24);
    draw(list, GREEN, 16, 24);
    ID3D12GraphicsCommandList_SetPipelineState(list, plain);
    draw(list, BLUE, 24, 32);
    ID3D12GraphicsCommandList_SetPipelineState(list, offset);
    draw(list, BLUE, 32, 48);
    // z = 0.3046875 + (x + 0.5)/256. The slope term moves the 0.5 crossing from x=50 to x=56.
    draw(list, SAMPLE, 48, 64);
#endif
    ID3D12GraphicsCommandList_SetPipelineState(list, less);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    draw(list, BLUE, 0, SIDE);
    draw(list, CYAN, 40, 48);
#elif defined(BLACK_VERTEX16) || defined(BLACK_VERTEX10)
    for (UINT i = 0; i < FORMATS; ++i) {
        ID3D12GraphicsCommandList_SetPipelineState(list, layouts[i]);
        draw(list, RED, 8 * i, 8 * (i + 1));
    }
#elif defined(BLACK_STENCIL)
#ifdef BLACK_TILE_STENCIL
    // Invert the low nibble again. The comparison draws below check it.
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x12);
    draw(list, WHITE, 56, SIDE);
#endif
    // The depth-only clear must preserve 0x11. Only the low nibble may change on any outcome.
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x12);
    draw(list, RED, 0, 16);
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x13);
    draw(list, GREEN, 16, 32);
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x14);
    draw(list, WHITE, 32, 40); // Fails depth, INVERT produces 0x1e.
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x25);
    draw(list, BLUE, 40, 48); // Fails stencil, ZERO produces 0x10.
    ID3D12GraphicsCommandList_OMSetStencilRef(list, 0x26);
    draw(list, BACK, 48, 56); // Back-face REPLACE produces 0x16.
    ID3D12GraphicsCommandList_SetPipelineState(list, compare);
    static const BYTE refs[] = {0x12, 0x13, 0x1e, 0x10, 0x16, 0x11};
    static const BYTE colors[] = {RED, GREEN, BLUE, YELLOW, CYAN, WHITE};
    for (UINT i = 0; i < sizeof(refs); ++i) {
        ID3D12GraphicsCommandList_OMSetStencilRef(list, refs[i]);
        draw(list, colors[i], 0, SIDE);
    }
#ifdef BLACK_TILE_STENCIL
    ID3D12GraphicsCommandList_DiscardResource(list, depth, NULL);
#endif
#else
    draw(list, RED, 0, 56);
#ifdef BLACK_TILE_INPUT
    vb.BufferLocation = ID3D12Resource_GetGPUVirtualAddress(inputs[1]);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
#endif
#ifdef BLACK_TILE_SCOPE
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, other, D3D12_CLEAR_FLAG_DEPTH, 0.125f, 0, 0, NULL);
#endif
#ifdef BLACK_TILE_COPY
    ID3D12GraphicsCommandList_CopyBufferRegion(list, scratch, 0, upload, 0, sizeof(vertices));
    transition(list, scratch, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, SIDE * SIDE * 4, scratch, 0, sizeof(vertices));
#endif
#ifdef BLACK_TILE_RESOLVE
    // Reuse the resolve destination in the same command list. The red
    // pixels outside the next draws must survive in the multisample source.
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    ID3D12GraphicsCommandList_ResolveSubresource(list, resolved, 0, color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    transition(list, color, D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
#ifdef BLACK_DEPTH_S8
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_STENCIL, 0.f, 33, 0, NULL);
#endif
    draw(list, GREEN, 16, 48);
    draw(list, BLUE, 8, 32);
    draw(list, YELLOW, 8, 32);
    draw(list, WHITE, 0, SIDE);
#ifdef BLACK_TILE_SCOPE
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &other);
    draw(list, GREEN, 0, SIDE); // Fails everywhere only if the delayed clear survived.
#endif
#endif
#ifdef BLACK_DEPTH_SAMPLE
    const D3D12_RESOURCE_STATES write = D3D12_RESOURCE_STATE_DEPTH_WRITE;
    const D3D12_RESOURCE_STATES read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    const D3D12_RESOURCE_STATES both = read | D3D12_RESOURCE_STATE_DEPTH_READ;
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &srv_heap);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0,
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(srv_heap));
    ID3D12GraphicsCommandList_SetPipelineState(list, sample);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    transition(list, depth, write, read);
    draw(list, SAMPLE, 0, 32);
    transition(list, depth, read, write);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.375f, 0, 0, NULL);
    transition(list, depth, write, both);
    ID3D12GraphicsCommandList_SetPipelineState(list, sample_test);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &read_dsv);
    draw(list, SAMPLE, 32, 48);
    // Stop sampling but keep testing against 0.375. Green passes and blue
    // fails. Resampling at the same Z as green must still see 0.375.
    ID3D12GraphicsCommandList_SetPipelineState(list, test_only);
    draw(list, GREEN, 32, 48);
    draw(list, BLUE, 32, 48);
    ID3D12GraphicsCommandList_SetPipelineState(list, sample_test);
    draw(list, SAMPLE, 32, 40);
    transition(list, depth, both, write);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.125f, 0, 0, NULL);
    transition(list, depth, write, both);
    draw(list, SAMPLE, 48, 56); // 0.25 now fails the depth test, preserving red.
    transition(list, depth, both, read);
    ID3D12GraphicsCommandList_SetPipelineState(list, sample);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    draw(list, SAMPLE, 56, SIDE);
#endif
#ifdef BLACK_DEPTH_READ
    transition(list, depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_DEPTH_READ);
    ID3D12GraphicsCommandList_SetPipelineState(list, greater_equal);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &read_dsv);
    draw(list, YELLOW, 0, 24);
    draw(list, CYAN, 16, 40); // This passes at x=16 only if yellow did not update Z.
    draw(list, WHITE, 48, 56);
#endif
#ifdef BLACK_MSAA4
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    ID3D12GraphicsCommandList_ResolveSubresource(list, resolved, 0, color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    transition(list, resolved, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
#ifdef BLACK_REMOTE_BLIT
    transition(list, back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, back, 0, color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    transition(list, back, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_PRESENT);
#endif
#else
    ID3D12Resource *resolved = color;
    transition(list, color, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
#endif
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = resolved, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint.Footprint = {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, SIDE * 4}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#if defined(BLACK_REMOTE_BLIT) && !defined(BLACK_MSAA4)
    transition(list, color, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 15;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 93;
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, ++serial)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != serial)
        return 16;
    const D3D12_RANGE range = {0, buffer.Width};
    if (FAILED(ID3D12Resource_Map(readback, 0, &range, &mapped)))
        return 17;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)mapped + y * SIDE;
        for (UINT x = 0; x < SIDE; ++x)
            if (row[x] != rgba[strips[x / 8]])
                return (0xeeull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | row[x];
    }
#ifdef BLACK_TILE_COPY
    for (UINT i = 0; i < sizeof(vertices); ++i)
        if (((const BYTE *)mapped)[SIDE * SIDE * 4 + i] != ((const BYTE *)vertices)[i])
            return 95;
    ID3D12Resource_Release(scratch);
#endif
#ifdef BLACK_TILE_SCOPE
    ID3D12Resource_Release(spare);
#endif
#ifdef BLACK_TILE_INPUT
    ID3D12Resource_Release(inputs[0]);
    ID3D12Resource_Release(inputs[1]);
#endif
    ID3D12Resource_Unmap(readback, 0, &none);
    D3D12_FEATURE_DATA_FORMAT_SUPPORT support = {.Format = DSV_FORMAT};
    UINT required = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL;
    if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &support, sizeof(support))) ||
        (support.Support1 & required) != required)
        return 18;
#ifdef BLACK_DEPTH_S8
    D3D12_FEATURE_DATA_FORMAT_INFO planes = {.Format = DSV_FORMAT};
    support.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_INFO, &planes, sizeof(planes))) ||
        planes.PlaneCount != 2 ||
        FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &support, sizeof(support))) ||
        !(support.Support1 & D3D12_FORMAT_SUPPORT1_TEXTURE2D) ||
        (support.Support1 & (D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL | D3D12_FORMAT_SUPPORT1_RENDER_TARGET |
                             D3D12_FORMAT_SUPPORT1_SHADER_LOAD | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE)))
        return 24;
#endif
    ID3D12GraphicsCommandList_Release(list);
#ifdef BLACK_DEPTH_SAMPLE
    support.Format = DXGI_FORMAT_R32_FLOAT;
    required = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
    if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &support, sizeof(support))) ||
        (support.Support1 & required) != required)
        return 22;
    ID3D12PipelineState_Release(test_only);
    ID3D12PipelineState_Release(sample_test);
    ID3D12PipelineState_Release(sample);
    ID3D12DescriptorHeap_Release(srv_heap);
#endif
#ifdef BLACK_DEPTH_READ
    ID3D12PipelineState_Release(greater_equal);
#endif
#ifdef BLACK_STENCIL
    ID3D12PipelineState_Release(compare);
#endif
#ifdef BLACK_DEPTH_ONLY
    ID3D12PipelineState_Release(offset);
    ID3D12PipelineState_Release(plain);
    ID3D12PipelineState_Release(always);
#endif
#if defined(BLACK_VERTEX16) || defined(BLACK_VERTEX10)
    for (UINT i = 1; i < FORMATS; ++i)
        ID3D12PipelineState_Release(layouts[i]);
#endif
    ID3D12PipelineState_Release(less);
    ID3D12RootSignature_Release(root);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(depth);
#if !defined(BLACK_REMOTE_BLIT) || defined(BLACK_MSAA4)
    ID3D12Resource_Release(color);
#endif
#ifdef BLACK_MSAA4
    ID3D12Resource_Release(resolved);
#endif
    ID3D12DescriptorHeap_Release(ds_heap);
    ID3D12DescriptorHeap_Release(rt_heap);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xd1200000 | ((TEST_MODE + 4 * (DSV_FORMAT == DXGI_FORMAT_D32_FLOAT_S8X24_UINT)) << 16) |
           (SIDE * SIDE);
}
