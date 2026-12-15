#include "pipeline12.h"
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_5.h>
#endif

#ifdef BLACK_RGBA32_UAV
enum { W = 240, H = 135, HDR_PITCH = 4096, LDR_PITCH = 1024 };
#elif defined(BLACK_RG32_UAV)
enum { W = 240, H = 135, HDR_PITCH = 2048, LDR_PITCH = 1024 };
#else
enum { W = 48, H = 32, HDR_PITCH = 512, LDR_PITCH = 256 };
#endif
enum { OFFSET = HDR_PITCH * H,
       READ_BYTES = OFFSET + LDR_PITCH * H };
#ifdef BLACK_PACKED_HDR
#define HDR_VIEW DXGI_FORMAT_R11G11B10_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RGB10)
#define HDR_VIEW DXGI_FORMAT_R10G10B10A2_UNORM
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RG8)
#define HDR_VIEW DXGI_FORMAT_R8G8_UNORM
#define HDR_RESOURCE DXGI_FORMAT_R8G8_TYPELESS
#elif defined(BLACK_RG16)
#define HDR_VIEW DXGI_FORMAT_R16G16_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RGBA32_UAV)
#define HDR_VIEW DXGI_FORMAT_R32G32B32A32_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RG32_UAV)
#define HDR_VIEW DXGI_FORMAT_R32G32_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_R32_UAV)
#define HDR_VIEW DXGI_FORMAT_R32_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RGBA16_UAV)
#define HDR_VIEW DXGI_FORMAT_R16G16B16A16_FLOAT
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_RGBA16_UNORM)
#define HDR_VIEW DXGI_FORMAT_R16G16B16A16_UNORM
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_UNORM16)
#define HDR_VIEW DXGI_FORMAT_R16_UNORM
#define HDR_RESOURCE HDR_VIEW
#elif defined(BLACK_R16)
#define HDR_VIEW DXGI_FORMAT_R16_FLOAT
#define HDR_RESOURCE DXGI_FORMAT_R16_TYPELESS
#else
#define HDR_VIEW DXGI_FORMAT_R16G16B16A16_FLOAT
#define HDR_RESOURCE DXGI_FORMAT_R16G16B16A16_TYPELESS
#endif
static const D3D12_CLEAR_VALUE clear = {
    .Format = HDR_VIEW, .Color = {2, -0.5f, 0.25f, 0.75f}};
static const D3D12_RECT clips[] = {{4, 2, 28, 26}, {18, 12, 44, 30}, {0, 0, W, H}};
#define LAYER(r, g, b, a) {{-1, 1, 0, 1, r, g, b, a}, {3, 1, 0, 1, r, g, b, a}, {-1, -3, 0, 1, r, g, b, a}}
static const float vertices[][3][8] = {
    LAYER(0.125f, 1.5f, -1, 0.625f),
    LAYER(-0.25f, 0.875f, 4, 0.375f),
    {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}},
};

static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {
    .ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .Filter = D3D12_FILTER_MIN_MAG_MIP_POINT,
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};

static HRESULT resource(ID3D12Device *dev, D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info,
                        D3D12_RESOURCE_STATES state, const D3D12_CLEAR_VALUE *value, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, value,
                                              &IID_ID3D12Resource, (void **)out);
}

static int supports(ID3D12Device *dev, DXGI_FORMAT fmt, UINT required) {
    D3D12_FEATURE_DATA_FORMAT_SUPPORT info = {.Format = fmt};
    return SUCCEEDED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &info, sizeof(info))) &&
           (info.Support1 & required) == required;
}

static void copy(ID3D12GraphicsCommandList *list, ID3D12Resource *texture, ID3D12Resource *read,
                 DXGI_FORMAT format, UINT offset, UINT pitch) {
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = texture};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {offset, {format, W, H, 1, pitch}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
}

static uint64_t verify(const BYTE *data) {
#ifdef BLACK_PACKED_HDR
    static const UINT packed[] = {0x400u | (0x1a0u << 22), 0x300u | (0x3e0u << 11),
                                  (0x3b0u << 11) | (0x220u << 22)};
    static const UINT rgba[] = {0xff4000ff, 0xff00ff20, 0xffffdf00};
#elif defined(BLACK_RGBA32_UAV)
    static const UINT words[][4] = {
        {0x40000000, 0xbf000000, 0x3e800000, 0x3f400000},
        {0x3e000000, 0x3fc00000, 0xbf800000, 0x3f200000},
        {0xbe800000, 0x3f600000, 0x40800000, 0x3ec00000}};
    static const UINT rgba[] = {0xbf4000ff, 0x9f00ff20, 0x60ffdf00};
#elif defined(BLACK_RG32_UAV)
    static const UINT pair[][2] = {{0x40000000, 0xbf000000}, {0x3e000000, 0x3fc00000},
                                   {0xbe800000, 0x3f600000}};
    static const UINT rgba[] = {0xff0000ff, 0xff00ff20, 0xff00df00};
#elif defined(BLACK_R32_UAV)
    static const UINT packed[] = {0x40000000, 0x3e000000, 0xbe800000};
    static const UINT rgba[] = {0xff0000ff, 0xff000020, 0xff000000};
#elif defined(BLACK_RGB10)
    static const UINT packed[] = {1023u | (256u << 20) | (2u << 30), 128u | (1023u << 10) | (2u << 30),
                                  (895u << 10) | (1023u << 20) | (1u << 30)};
    static const UINT rgba[] = {0xaa4000ff, 0xaa00ff20, 0x55ffdf00};
#elif defined(BLACK_RG8) || defined(BLACK_RG16)
#ifdef BLACK_RG8
    static const uint16_t packed[] = {0x00ff, 0xff20, 0xdf00};
#else
    static const UINT packed[] = {0xb8004000, 0x3e003000, 0x3b00b400};
#endif
    static const UINT rgba[] = {0xff0000ff, 0xff00ff20, 0xff00df00};
#elif defined(BLACK_R16) || defined(BLACK_UNORM16)
#ifdef BLACK_UNORM16
    static const uint16_t red[] = {65535, 8192, 0};
#else
    static const uint16_t red[] = {0x4000, 0x3000, 0xb400};
#endif
    static const UINT rgba[] = {0xff0000ff, 0xff000020, 0xff000000};
#else
#ifdef BLACK_RGBA16_UNORM
    static const uint16_t half[][4] = {
        {65535, 0, 16384, 49151},
        {8192, 65535, 0, 40959},
        {0, 57343, 65535, 24576}};
#else
    static const uint16_t half[][4] = {
        {0x4000, 0xb800, 0x3400, 0x3a00},
        {0x3000, 0x3e00, 0xbc00, 0x3900},
        {0xb400, 0x3b00, 0x4400, 0x3600}};
#endif
    static const UINT rgba[] = {0xbf4000ff, 0x9f00ff20, 0x60ffdf00};
#endif
    for (UINT y = 0; y < H; ++y) {
        const BYTE *hdr = data + y * HDR_PITCH;
        const UINT *ldr = (const UINT *)(data + OFFSET + y * LDR_PITCH);
        for (UINT x = 0; x < W; ++x) {
            UINT i = x >= 18 && x < 44 && y >= 12 && y < 30 ? 2 :
                     x >= 4 && x < 28 && y >= 2 && y < 26 ? 1 : 0;
#if defined(BLACK_PACKED_HDR) || defined(BLACK_RGB10) || defined(BLACK_RG16) || defined(BLACK_R32_UAV)
            if (((const UINT *)hdr)[x] != packed[i])
                return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | ((const UINT *)hdr)[x];
#elif defined(BLACK_RGBA32_UAV)
            for (UINT c = 0; c < 4; ++c)
                if (((const UINT *)hdr)[4 * x + c] != words[i][c])
                    return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) |
                           ((const UINT *)hdr)[4 * x + c];
#elif defined(BLACK_RG32_UAV)
            for (UINT c = 0; c < 2; ++c)
                if (((const UINT *)hdr)[2 * x + c] != pair[i][c])
                    return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) |
                           ((const UINT *)hdr)[2 * x + c];
#elif defined(BLACK_RG8)
            if (((const uint16_t *)hdr)[x] != packed[i])
                return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | ((const uint16_t *)hdr)[x];
#elif defined(BLACK_R16) || defined(BLACK_UNORM16)
            if (((const uint16_t *)hdr)[x] != red[i])
                return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | ((const uint16_t *)hdr)[x];
#else
            const uint16_t *half_pixel = (const uint16_t *)hdr + 4 * x;
            for (UINT c = 0; c < 4; ++c)
                if (half_pixel[c] != half[i][c])
                    return (0xefull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) |
                           (c << 16) | half_pixel[c];
#endif
            if (ldr[x] != rgba[i])
                return (0xeeull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | ldr[x];
        }
    }
    return 0xf1600000 | (W * H * 2);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)))
        return 1;

    ID3D12Resource *ldr, *hdr, *upload, *read;
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W,
        .Height = H, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64, .Height = 64, .Format = tex.Format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)))
        return 92;
#endif
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, rt, NULL, &ldr)))
        return 2;
    tex.Format = HDR_RESOURCE;
#if defined(BLACK_PACKED_HDR) || defined(BLACK_RGB10) || defined(BLACK_RGBA16_UNORM) || defined(BLACK_RGBA16_UAV) || defined(BLACK_R32_UAV) || defined(BLACK_RG32_UAV) || defined(BLACK_RGBA32_UAV)
    tex.Flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
#endif
    tex.SampleDesc.Count = 0;
    hdr = (ID3D12Resource *)(uintptr_t)1;
    if (resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, rt, &clear, &hdr) != E_INVALIDARG || hdr)
        return 3;
    tex.SampleDesc.Count = 1;
#ifdef BLACK_MSAA4
    ID3D12Resource *multisample;
    tex.SampleDesc.Count = 4;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, rt, &clear, &multisample)))
        return 19;
    tex.SampleDesc.Count = 1;
#endif
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, rt, &clear, &hdr)) || !hdr || hdr == ldr)
        return 4;
    D3D12_RESOURCE_DESC info = ID3D12Resource_GetDesc(hdr);
    if (info.Width != W || info.Height != H || info.Format != tex.Format ||
        info.SampleDesc.Count != 1 || info.Flags != tex.Flags)
        return 5;
    if (!supports(dev, tex.Format, D3D12_FORMAT_SUPPORT1_TEXTURE2D) ||
        !supports(dev, clear.Format, D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_RENDER_TARGET |
                                      D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE))
        return 6;
    ID3D12DescriptorHeap *rt_heap, *srv_heap;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&rt_heap)))
        return 7;
    D3D12_CPU_DESCRIPTOR_HANDLE output = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt_heap);
    D3D12_CPU_DESCRIPTOR_HANDLE color = {output.ptr + ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type)};
    D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = clear.Format, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateRenderTargetView(dev, ldr, NULL, output);
#ifdef BLACK_MSAA4
    view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DMS;
    ID3D12Device_CreateRenderTargetView(dev, multisample, &view, color);
#else
    ID3D12Device_CreateRenderTargetView(dev, hdr, &view, color);
#endif
    heap.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    heap.NumDescriptors = 1;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&srv_heap)))
        return 8;
#if defined(BLACK_RGBA16_UAV) || defined(BLACK_R32_UAV) || defined(BLACK_RG32_UAV) || defined(BLACK_RGBA32_UAV)
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {
        .Format = HDR_VIEW, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateUnorderedAccessView(dev, hdr, NULL, &uav,
        ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(srv_heap));
#endif
    D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = clear.Format,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
    ID3D12Device_CreateShaderResourceView(dev, hdr, &srv,
        ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(srv_heap));

    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *paint, *sample;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 9;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RTVFormats[0] = clear.Format;
#ifdef BLACK_MSAA4
    desc.SampleDesc.Count = 4;
    desc.RasterizerState.MultisampleEnable = TRUE;
#endif
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&paint)))
        return 10;
    desc.SampleDesc.Count = 1;
    desc.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&sample)))
        return 11;
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, NULL, &upload)))
        return 12;
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 13;
    for (UINT i = 0; i < sizeof(vertices); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)vertices)[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices),
                                   sizeof(vertices[0][0])};
    buffer.Width = READ_BYTES;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, NULL, &read)))
        return 14;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, paint,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 15;

    const D3D12_VIEWPORT viewport = {0, 0, W, H, 0, 1};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &color, FALSE, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, color, clear.Color, 0, NULL);
    for (UINT i = 0; i < 2; ++i) {
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clips[i]);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 3 * i, 0);
    }
    const D3D12_RESOURCE_STATES psr = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
#ifdef BLACK_MSAA4
    transition(list, multisample, rt, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    transition(list, hdr, rt, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, hdr, 0, multisample, 0, clear.Format);
    transition(list, hdr, D3D12_RESOURCE_STATE_RESOLVE_DEST, psr);
#else
    transition(list, hdr, rt, psr);
#endif
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &output, FALSE, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, sample);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &srv_heap);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0,
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(srv_heap));
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clips[2]);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 6, 0);
    transition(list, hdr, psr, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(list, ldr, rt, D3D12_RESOURCE_STATE_COPY_SOURCE);
    copy(list, hdr, read, tex.Format, 0, HDR_PITCH);
    copy(list, ldr, read, DXGI_FORMAT_R8G8B8A8_UNORM, OFFSET, LDR_PITCH);

#ifdef BLACK_REMOTE_BLIT
    D3D12_CPU_DESCRIPTOR_HANDLE back_view = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt_heap);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, back_view);
    transition(list, back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, back_view, clear.Color, 0, NULL);
    transition(list, back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 16;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 93;
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) || ID3D12Fence_GetCompletedValue(fence) != 1)
        return 17;
    const D3D12_RANGE read_range = {0, READ_BYTES};
    if (FAILED(ID3D12Resource_Map(read, 0, &read_range, &mapped)))
        return 18;
    uint64_t result = verify(mapped);
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(sample);
    ID3D12PipelineState_Release(paint);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(srv_heap);
    ID3D12DescriptorHeap_Release(rt_heap);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(hdr);
#ifdef BLACK_MSAA4
    ID3D12Resource_Release(multisample);
#endif
    ID3D12Resource_Release(ldr);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
