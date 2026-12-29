#include "small12.h"

// An upload buffer larger than most, and descriptor copies whose ranges have
// different sizes, start in a visible heap or end early.
uint64_t entry(void) {
    const D3D12_DESCRIPTOR_HEAP_TYPE VIEWS = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    const UINT64 large = UINT64_C(96) << 20;
    ID3D12Resource *upload, *read, *work[2];
    ID3D12DescriptorHeap *visible, *hidden;
    void *mapped;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, large, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &read)) || FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &work[0])) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &work[1])) || FAILED(heap_of(VIEWS, 8, TRUE, &visible)) ||
        FAILED(heap_of(VIEWS, 8, FALSE, &hidden)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 1;
    *(volatile UINT *)mapped = 0x11111111;
    *(volatile UINT *)((char *)mapped + large - 4) = 0x22222222;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, upload, 0, 4);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 4, upload, large - 4, 4);
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_UINT,
            .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer = {.NumElements = 64}};
        ID3D12Device_CreateUnorderedAccessView(dev, work[i], NULL, &view, slot_of(visible, VIEWS, i));
    }
    ID3D12Device_CopyDescriptorsSimple(dev, 1, slot_of(hidden, VIEWS, 2), slot_of(visible, VIEWS, 0), VIEWS);
    // Two sources for three places: the last one keeps what it had.
    const D3D12_CPU_DESCRIPTOR_HANDLE to[] = {slot_of(hidden, VIEWS, 0), slot_of(hidden, VIEWS, 1)},
                                      from[] = {slot_of(visible, VIEWS, 0), slot_of(visible, VIEWS, 1)};
    const UINT to_sizes[] = {1, 2}, from_sizes[] = {1, 1};
    ID3D12Device_CopyDescriptors(dev, 2, to, to_sizes, 2, from, from_sizes, VIEWS);
    // And back, from three sources to two places.
    const D3D12_CPU_DESCRIPTOR_HANDLE back = slot_of(visible, VIEWS, 4), first = slot_of(hidden, VIEWS, 1);
    const UINT two = 2, three = 3;
    ID3D12Device_CopyDescriptors(dev, 1, &back, &two, 1, &first, &three, VIEWS);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    // Slot 4 is the second buffer and slot 5, through the entry that stayed, the first.
    for (UINT i = 0; i < 2; ++i) {
        const UINT value[4] = {0x33333333 + i * 0x11111111};
        D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
        gpu.ptr += (UINT64)(4 + i) * ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, gpu, slot_of(hidden, VIEWS, 1 + i), work[1 - i],
                                                               value, 0, NULL);
    }
    for (UINT i = 0; i < 2; ++i) {
        transition(list, work[i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 8 + 4 * i, work[i], 252, 4);
    }
    const UINT *words = finish(read);
    if (!words)
        return 2;
    static const UINT wanted[] = {0x11111111, 0x22222222, 0x44444444, 0x33333333};
    for (UINT i = 0; i < 4; ++i)
        if (words[i] != wanted[i])
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | words[i];
    return 0x51201008;
}
