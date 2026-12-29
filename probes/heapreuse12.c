#include "resourcecases12.h"

static ID3D12Resource *place(ID3D12Heap *heap, D3D12_HEAP_TYPE kind, UINT page, UINT count) {
    D3D12_RESOURCE_DESC desc = buffer;
    desc.Width *= count;
    ID3D12Resource *resource;
    D3D12_RESOURCE_STATES state = kind == D3D12_HEAP_TYPE_UPLOAD
        ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST;
    HRESULT hr = ID3D12Device_CreatePlacedResource(device, heap, page * PAGE, &desc, state, NULL,
        &IID_ID3D12Resource, (void **)&resource);
    return SUCCEEDED(hr) ? resource : NULL;
}

static ID3D12Heap *make(D3D12_HEAP_TYPE kind) {
    D3D12_HEAP_DESC desc = {.SizeInBytes = 128 << 20, .Properties.Type = kind,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3D12Heap *heap;
    return SUCCEEDED(ID3D12Device_CreateHeap(device, &desc, &IID_ID3D12Heap, (void **)&heap)) ? heap : NULL;
}

UINT entry(void) {
    (void)staging;
    if (!start()) return 1;
    const D3D12_HEAP_TYPE kinds[] = {D3D12_HEAP_TYPE_UPLOAD, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK};
    ID3D12Heap *heaps[3];
    ID3D12Resource *a[3], *b[3];
    for (UINT i = 0; i < 3; ++i) {
        heaps[i] = make(kinds[i]);
        if (!heaps[i]) return 2 + i;
        // Reuse offset zero, alternating a single page and 384 KiB.
        for (UINT n = 0; n < 512; ++n) {
            ID3D12Resource *r = place(heaps[i], kinds[i], 0, n % 2 ? 6 : 1);
            if (!r || ID3D12Resource_Release(r)) return 0x10000 + 0x1000 * i + n;
        }
        // Neither of these live buffers contains the other.
        a[i] = place(heaps[i], kinds[i], 0, 6);
        b[i] = place(heaps[i], kinds[i], 5, 3);
        if (!a[i] || !b[i]) return 5 + i;
    }
    UINT *input;
    if (FAILED(ID3D12Resource_Map(b[0], 0, NULL, (void **)&input))) return 8;
    input[0] = 0x1234abcd;
    ID3D12Resource_Unmap(b[0], 0, NULL);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, a[1], 5 * PAGE, a[0], 5 * PAGE, 4);
    D3D12_RESOURCE_BARRIER alias = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {a[1], b[1]}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &alias);
    transition(b[1], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, a[2], 5 * PAGE, b[1], 0, 4);
    if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 9;
    ID3D12CommandList *cmd = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
    // Place a larger alias before waiting. Do not overwrite the bytes in flight.
    ID3D12Resource *larger = place(heaps[1], kinds[1], 0, 12);
    ID3D12Resource *read = place(heaps[2], kinds[2], 0, 12);
    if (!read || !larger || FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL))) return 10;
    UINT *result;
    if (FAILED(ID3D12Resource_Map(b[2], 0, NULL, (void **)&result)) || result[0] != 0x1234abcd) return 11;
    ID3D12Resource_Unmap(b[2], 0, NULL);
    // The larger binding must also contain what the GPU wrote before it grew.
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL))) return 19;
    alias.Aliasing.pResourceBefore = b[1];
    alias.Aliasing.pResourceAfter = larger;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &alias);
    transition(larger, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 11 * PAGE, larger, 5 * PAGE, 4);
    if (!submit(2) || FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&result)) ||
        result[11 * PAGE / sizeof(UINT)] != 0x1234abcd) return 20;
    ID3D12Resource_Unmap(read, 0, NULL);
    if (ID3D12Resource_Release(larger) || ID3D12Resource_Release(read)) return 12;
    for (UINT i = 0; i < 3; ++i) {
        if (ID3D12Resource_Release(a[i]) || ID3D12Resource_Release(b[i]) ||
            ID3D12Heap_Release(heaps[i])) return 13 + i;
    }
    // Above the single allocation limit, grow across two live pieces.
    D3D12_HEAP_DESC huge = {.SizeInBytes = (UINT64)1 << 32, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3D12Heap *heap;
    if (FAILED(ID3D12Device_CreateHeap(device, &huge, &IID_ID3D12Heap, (void **)&heap))) return 16;
    for (UINT i = 0; i < 2; ++i) {
        a[i] = place(heap, huge.Properties.Type, i + 1, 1);
        if (!a[i]) return 17;
    }
    larger = place(heap, huge.Properties.Type, 0, 6);
    if (!larger || ID3D12Resource_GetGPUVirtualAddress(larger) + PAGE !=
        ID3D12Resource_GetGPUVirtualAddress(a[0]) || ID3D12Resource_Release(larger) ||
        ID3D12Resource_Release(a[0]) || ID3D12Resource_Release(a[1]) || ID3D12Heap_Release(heap)) return 18;
    return finish(0x12030600);
}
