#include "small12.h"

// CheckFeatureSupport promises what Direct3D 12 requires of the common formats, and
// each target, depth or writable texture that it names can be created and cleared.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
#define RTV D3D12_DESCRIPTOR_HEAP_TYPE_RTV
#define DSV D3D12_DESCRIPTOR_HEAP_TYPE_DSV
enum {
    LAST = 115,
    READ = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURECUBE | D3D12_FORMAT_SUPPORT1_MIP |
           D3D12_FORMAT_SUPPORT1_SHADER_LOAD,
    FILTER = READ | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE | D3D12_FORMAT_SUPPORT1_SHADER_GATHER,
    DRAW = D3D12_FORMAT_SUPPORT1_RENDER_TARGET,
    BLENDED = DRAW | D3D12_FORMAT_SUPPORT1_BLENDABLE,
    WRITE = D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW,
    STORE = D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE,
    WORDS = STORE | D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD,
    ATOMIC = WORDS | D3D12_FORMAT_SUPPORT2_UAV_ATOMIC_ADD | D3D12_FORMAT_SUPPORT2_UAV_ATOMIC_EXCHANGE,
};

static HRESULT image(DXGI_FORMAT format, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 16, .Height = 16,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    static const struct { DXGI_FORMAT format; UINT one, two; } required[] = {
        {DXGI_FORMAT_R8G8B8A8_UNORM, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, FILTER | BLENDED, 0},
        {DXGI_FORMAT_B8G8R8A8_UNORM, FILTER | BLENDED, 0},
        {DXGI_FORMAT_R16G16B16A16_FLOAT, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R11G11B10_FLOAT, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R10G10B10A2_UNORM, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R16G16_FLOAT, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R8_UNORM, FILTER | BLENDED | WRITE, STORE},
        {DXGI_FORMAT_R32_FLOAT, READ | DRAW | WRITE, WORDS},
        {DXGI_FORMAT_R32_UINT, READ | DRAW | WRITE | D3D12_FORMAT_SUPPORT1_IA_INDEX_BUFFER, ATOMIC},
        {DXGI_FORMAT_R32G32_UINT, READ | DRAW | WRITE, STORE},
        {DXGI_FORMAT_R16_UINT, READ | DRAW | WRITE | D3D12_FORMAT_SUPPORT1_IA_INDEX_BUFFER, STORE},
        {DXGI_FORMAT_R8_UINT, READ | DRAW | WRITE, STORE},
        {DXGI_FORMAT_D32_FLOAT, D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL, 0},
        {DXGI_FORMAT_R8G8B8A8_TYPELESS, D3D12_FORMAT_SUPPORT1_TEXTURE2D, 0},
    };
    static const FLOAT color[4] = {1, 1, 1, 1};
    static const UINT words[4] = {1, 1, 1, 1};
    ID3D12DescriptorHeap *rtvs, *dsvs, *views, *plain;
    ID3D12Resource *read;
    UINT used = 0;
    (void)desc;
    if (FAILED(start()) || FAILED(heap_of(RTV, LAST + 1, FALSE, &rtvs)) || FAILED(heap_of(DSV, LAST + 1, FALSE, &dsvs)) ||
        FAILED(heap_of(VIEWS, LAST + 1, TRUE, &views)) || FAILED(heap_of(VIEWS, LAST + 1, FALSE, &plain)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &read)))
        return 1;
    for (UINT i = 0; i < sizeof(required) / sizeof(*required); ++i) {
        D3D12_FEATURE_DATA_FORMAT_SUPPORT has = {required[i].format, 0, 0};
        if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &has, sizeof(has))) ||
            (has.Support1 & required[i].one) != required[i].one || (has.Support2 & required[i].two) != required[i].two)
            return UINT64_C(0xbad) << 48 | (UINT64)required[i].format << 32 | has.Support1;
    }
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    for (UINT i = 1; i <= LAST; ++i) {
        D3D12_FEATURE_DATA_FORMAT_SUPPORT has = {(DXGI_FORMAT)i, 0, 0};
        ID3D12Resource *made;
        if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &has, sizeof(has))))
            continue;
        if (has.Support1 & DRAW) {
            if (FAILED(image(has.Format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET, &made)))
                return 0x1000 + i;
            ID3D12Device_CreateRenderTargetView(dev, made, NULL, slot_of(rtvs, RTV, i));
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, slot_of(rtvs, RTV, i), color, 0, NULL);
            ++used;
        }
        if (has.Support1 & D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL) {
            if (FAILED(image(has.Format, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE, &made)))
                return 0x2000 + i;
            ID3D12Device_CreateDepthStencilView(dev, made, NULL, slot_of(dsvs, DSV, i));
            ID3D12GraphicsCommandList_ClearDepthStencilView(list, slot_of(dsvs, DSV, i), D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
            ++used;
        }
        if (has.Support2 & STORE) {
            D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
            gpu.ptr += (UINT64)i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
            if (FAILED(image(has.Format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &made)))
                return 0x3000 + i;
            ID3D12Device_CreateUnorderedAccessView(dev, made, NULL, NULL, slot_of(views, VIEWS, i));
            ID3D12Device_CreateUnorderedAccessView(dev, made, NULL, NULL, slot_of(plain, VIEWS, i));
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, gpu, slot_of(plain, VIEWS, i), made, words, 0, NULL);
            ++used;
        }
    }
    return !finish(read) ? 2 : used < 60 ? 0x4000 + used : 0x5120101b;
}
