#include "small12.h"

// ClearUnorderedAccessView on typed buffers stores each value in the format of the view.
enum { WORDS = 8 };

uint64_t entry(void) {
    static const union { FLOAT f[4]; UINT u[4]; } half = {{0.5f, 1, 2, 1}}, out = {{2, -1, 0, -2}}, raw = {.u = {0x1234, 0x1abcd, 0x33, 0x41}};
    static const struct {
        DXGI_FORMAT format;
        const UINT *values;
        BOOL integer;
        UINT wanted[2];
    } cases[] = {
        {DXGI_FORMAT_R16G16_UNORM, half.u, FALSE, {0xffff8000, 0xffff8000}},
        {DXGI_FORMAT_R16G16_UNORM, out.u, FALSE, {0x0000ffff, 0x0000ffff}},
        {DXGI_FORMAT_R16G16_FLOAT, half.u, FALSE, {0x3c003800, 0x3c003800}},
        {DXGI_FORMAT_R16_FLOAT, half.u, FALSE, {0x38003800, 0x38003800}},
        {DXGI_FORMAT_R16G16B16A16_FLOAT, half.u, FALSE, {0x3c003800, 0x3c004000}},
        {DXGI_FORMAT_R8G8B8A8_SNORM, out.u, FALSE, {0x8100817f, 0x8100817f}},
        {DXGI_FORMAT_R11G11B10_FLOAT, half.u, FALSE, {0x801e0380, 0x801e0380}},
        {DXGI_FORMAT_R10G10B10A2_UNORM, half.u, FALSE, {0xfffffe00, 0xfffffe00}},
        {DXGI_FORMAT_R32_FLOAT, half.u, FALSE, {0x3f000000, 0x3f000000}},
        {DXGI_FORMAT_R16G16_UNORM, raw.u, TRUE, {0xabcd1234, 0xabcd1234}},
        {DXGI_FORMAT_R10G10B10A2_UINT, raw.u, TRUE, {0x433f3634, 0x433f3634}},
        {DXGI_FORMAT_R11G11B10_FLOAT, raw.u, TRUE, {0x0cde6a34, 0x0cde6a34}},
    };
    enum { COUNT = sizeof(cases) / sizeof(*cases) };
    const D3D12_DESCRIPTOR_HEAP_TYPE kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    ID3D12Resource *output, *read;
    ID3D12DescriptorHeap *visible, *plain;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, COUNT * WORDS * 4, &output)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, COUNT * WORDS * 4, &read)) ||
        FAILED(heap_of(kind, COUNT, TRUE, &visible)) || FAILED(heap_of(kind, COUNT, FALSE, &plain)))
        return 1;
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
    for (UINT i = 0; i < COUNT; ++i) {
        const UINT bytes = cases[i].format == DXGI_FORMAT_R16_FLOAT ? 2 : cases[i].format == DXGI_FORMAT_R16G16B16A16_FLOAT ? 8 : 4;
        const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = cases[i].format, .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
            .Buffer = {.FirstElement = i * WORDS * 4 / bytes, .NumElements = WORDS * 4 / bytes}};
        const D3D12_CPU_DESCRIPTOR_HANDLE cpu = slot_of(plain, kind, i);
        ID3D12Device_CreateUnorderedAccessView(dev, output, NULL, &view, slot_of(visible, kind, i));
        ID3D12Device_CreateUnorderedAccessView(dev, output, NULL, &view, cpu);
        if (cases[i].integer)
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, gpu, cpu, output, cases[i].values, 0, NULL);
        else
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu, cpu, output, (const FLOAT *)cases[i].values, 0, NULL);
        gpu.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, kind);
    }
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, output, 0, COUNT * WORDS * 4);
    const UINT *results = finish(read);
    if (!results)
        return 2;
    for (UINT i = 0; i < COUNT * WORDS; ++i)
        if (results[i] != cases[i / WORDS].wanted[i & 1])
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i];
    return 0x5120100b;
}
