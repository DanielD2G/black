// Place buffers below, across and above the 32-bit offset boundary. Release
// the heap first so that all mappings depend on the resources' own lifetimes.
#include "resourcecases12.h"

enum { COUNT = 2048, STRIDE = 33 * PAGE, WORDS = PAGE / sizeof(UINT) };
static ID3D12Resource *placed[COUNT];

UINT entry(void) {
    if (!start()) return 1;
    D3D12_HEAP_DESC desc = {.SizeInBytes = (UINT64)STRIDE * COUNT,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3D12Heap *heap;
    if (FAILED(ID3D12Device_CreateHeap(device, &desc, &IID_ID3D12Heap, (void **)&heap))) return 2;
    if (ID3D12Heap_GetDesc(heap).SizeInBytes != desc.SizeInBytes) return 3;
    UINT64 base = 0;
    for (UINT i = 0; i < COUNT; ++i) {
        UINT64 off = (UINT64)STRIDE * i;
        if (FAILED(ID3D12Device_CreatePlacedResource(device, heap, off, &buffer,
            D3D12_RESOURCE_STATE_COPY_DEST, NULL, &IID_ID3D12Resource, (void **)&placed[i]))) return 0x10000 + i;
        UINT64 address = ID3D12Resource_GetGPUVirtualAddress(placed[i]);
        if (i == 0) base = address;
        if (!base || address != base + off) return 0x20000 + i;
    }
    if (ID3D12Heap_Release(heap)) return 4;
    ID3D12Resource *up, *down;
    if (!staging(D3D12_HEAP_TYPE_UPLOAD, 3, &up) || !staging(D3D12_HEAP_TYPE_READBACK, 3, &down))
        return 5;
    UINT *data;
    if (FAILED(ID3D12Resource_Map(up, 0, NULL, (void **)&data))) return 6;
    for (UINT j = 0; j < 3 * WORDS; ++j) data[j] = 0x51da0000u ^ j;
    ID3D12Resource_Unmap(up, 0, NULL);
    const UINT samples[] = {0, COUNT / 2, COUNT - 1};
    for (UINT i = 0; i < 3; ++i) {
        ID3D12Resource *r = placed[samples[i]];
        ID3D12GraphicsCommandList_CopyBufferRegion(list, r, 0, up, i * PAGE, PAGE);
        transition(r, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, down, i * PAGE, r, 0, PAGE);
    }
    if (!submit(1)) return 7;
    if (FAILED(ID3D12Resource_Map(down, 0, NULL, (void **)&data))) return 8;
    for (UINT j = 0; j < 3 * WORDS; ++j)
        if (data[j] != (0x51da0000u ^ j)) return 0x30000 + j;
    ID3D12Resource_Unmap(down, 0, NULL);
    for (UINT i = 0; i < COUNT; ++i)
        if (ID3D12Resource_Release(placed[i])) return 9;
    ID3D12Resource_Release(up);
    ID3D12Resource_Release(down);
    return finish(0x12100800);
}
