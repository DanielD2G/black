#include "small12.h"

// A clear to a finite color that a small float cannot hold stores the largest
// finite value, as every narrowing of Direct3D does. Infinities stay. A clear of a
// UAV to integers stores their low bits.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
#define RTV D3D12_DESCRIPTOR_HEAP_TYPE_RTV
#define LARGE 3.0e38f
#define ENDLESS __builtin_inff()
enum { SIDE = 16, PART = 256 * SIDE };
enum { TARGET, STORE, STORE_BITS };

uint64_t entry(void) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    static const struct {
        DXGI_FORMAT format;
        union {
            FLOAT f[4];
            UINT u[4];
        } color;
        UINT value, how, corner;
    } tests[] = {
        {DXGI_FORMAT_R16G16_FLOAT, {{LARGE, -LARGE}}, 0xfbff7bff, TARGET, 0},
        {DXGI_FORMAT_R16G16_FLOAT, {{ENDLESS, -ENDLESS}}, 0xfc007c00, TARGET, 0},
        {DXGI_FORMAT_R11G11B10_FLOAT, {{LARGE, -LARGE, LARGE}}, 0xf7c007bf, TARGET, 0},
        {DXGI_FORMAT_R16G16_FLOAT, {{1.0e6f, 1}}, 0x3c007bff, TARGET, 1},
        {DXGI_FORMAT_R16G16_FLOAT, {{LARGE, -LARGE}}, 0xfbff7bff, STORE, 0},
        {DXGI_FORMAT_R16G16_FLOAT, {{ENDLESS, 1.0e6f}}, 0x7bff7c00, STORE, 1},
        {DXGI_FORMAT_R16G16_UINT, {.u = {0x12345, 0xffffffff}}, 0xffff2345, STORE_BITS, 0},
        {DXGI_FORMAT_R8G8B8A8_UINT, {.u = {0x123, 0x100, 0xff, 7}}, 0x07ff0023, STORE_BITS, 1},
        {DXGI_FORMAT_R16G16_SINT, {.u = {0x18001, 0xffffffff}}, 0xffff8001, STORE_BITS, 0},
        {DXGI_FORMAT_R8G8B8A8_SNORM, {.u = {0x7f, 0x81, 0x100, 0x40}}, 0x4000817f, STORE_BITS, 0},
    };
    enum { TESTS = sizeof(tests) / sizeof(*tests) };
    const D3D12_RECT corner = {0, 0, 2, 2};
    ID3D12Resource *images[TESTS], *read;
    ID3D12DescriptorHeap *targets, *plain, *visible;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, TESTS * PART, &read)) ||
        FAILED(heap_of(RTV, TESTS, FALSE, &targets)) || FAILED(heap_of(VIEWS, TESTS, FALSE, &plain)) ||
        FAILED(heap_of(VIEWS, TESTS, TRUE, &visible)))
        return 1;
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    for (UINT i = 0; i < TESTS; ++i) {
        const UINT how = tests[i].how;
        const D3D12_RESOURCE_STATES state = how ? D3D12_RESOURCE_STATE_UNORDERED_ACCESS : D3D12_RESOURCE_STATE_RENDER_TARGET;
        const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
            .DepthOrArraySize = 1, .MipLevels = 1, .Format = tests[i].format, .SampleDesc = {1, 0},
            .Flags = how ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, state, NULL,
                                                        &IID_ID3D12Resource, (void **)&images[i])))
            return 2;
        const D3D12_CPU_DESCRIPTOR_HANDLE cpu = slot_of(plain, VIEWS, i);
        if (how) {
            ID3D12Device_CreateUnorderedAccessView(dev, images[i], NULL, NULL, cpu);
            ID3D12Device_CreateUnorderedAccessView(dev, images[i], NULL, NULL, slot_of(visible, VIEWS, i));
        } else {
            ID3D12Device_CreateRenderTargetView(dev, images[i], NULL, slot_of(targets, RTV, i));
        }
        if (how == TARGET)
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, slot_of(targets, RTV, i), tests[i].color.f, tests[i].corner, &corner);
        else if (how == STORE)
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu, cpu, images[i], tests[i].color.f, tests[i].corner, &corner);
        else
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, gpu, cpu, images[i], tests[i].color.u, tests[i].corner, &corner);
        gpu.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
        transition(list, images[i], state, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION from = {images[i], D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {(UINT64)i * PART,
                {tests[i].format, SIDE, SIDE, 1, 256}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    const UINT *texels = finish(read);
    if (!texels)
        return 3;
    for (UINT i = 0; i < TESTS; ++i)
        if (texels[i * PART / 4] != tests[i].value)
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | texels[i * PART / 4];
    return 0x51201018;
}
