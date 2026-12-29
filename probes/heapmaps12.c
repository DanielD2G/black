// The last page belongs to both buffers. Keep the first mapping across growth and heap release.
#include "resourcecases12.h"

typedef struct {
    ID3D12Resource *both, *last;
    UINT *whole, *tail;
} Pair;

static int place(Pair *p, D3D12_HEAP_TYPE type, UINT64 bytes) {
    D3D12_HEAP_DESC desc = {.SizeInBytes = bytes, .Properties.Type = type,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    D3D12_RESOURCE_STATES state = type == D3D12_HEAP_TYPE_UPLOAD
        ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST;
    D3D12_RESOURCE_DESC two = buffer;
    two.Width *= 2;
    ID3D12Heap *heap;
    if (FAILED(ID3D12Device_CreateHeap(device, &desc, &IID_ID3D12Heap, (void **)&heap))) return 1;
    if (FAILED(ID3D12Device_CreatePlacedResource(device, heap, bytes - PAGE, &buffer,
        state, NULL, &IID_ID3D12Resource, (void **)&p->last))) return 3;
    if (FAILED(ID3D12Resource_Map(p->last, 0, NULL, (void **)&p->tail)) || !p->tail) return 6;
    if (type == D3D12_HEAP_TYPE_UPLOAD) p->tail[0] = 0x12345678;
    if (FAILED(ID3D12Device_CreatePlacedResource(device, heap, bytes - two.Width, &two,
        state, NULL, &IID_ID3D12Resource, (void **)&p->both))) return 2;
    if (ID3D12Heap_Release(heap)) return 4;
    if (FAILED(ID3D12Resource_Map(p->both, 0, NULL, (void **)&p->whole)) || !p->whole) return 5;
    if (type == D3D12_HEAP_TYPE_UPLOAD && p->whole[PAGE / sizeof(UINT)] != 0x12345678) return 7;
    return 0;
}

static int release(Pair *p) {
    ID3D12Resource_Unmap(p->both, 0, NULL);
    if (ID3D12Resource_Release(p->both)) return 0;
    ID3D12Resource_Unmap(p->last, 0, NULL);
    return ID3D12Resource_Release(p->last) == 0;
}

UINT entry(void) {
    (void)staging;
    (void)transition;
    const UINT64 sizes[] = {64 << 20, (64 << 20) + PAGE, 128 << 20, 1 << 30};
    if (!start()) return 1;
    for (UINT i = 0; i < 4; ++i) {
        Pair up, down;
        UINT tag = 0x12040000 + i * 256;
        if (i && (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                  FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))) return tag + 1;
        int rc = place(&up, D3D12_HEAP_TYPE_UPLOAD, sizes[i]);
        if (rc) return tag + 0x10 + rc;
        rc = place(&down, D3D12_HEAP_TYPE_READBACK, sizes[i]);
        if (rc) return tag + 0x20 + rc;
        up.whole[0] = tag;
        up.tail[0] = ~tag;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, down.both, 0, up.both, 0, 2 * PAGE);
        if (!submit(i + 1)) return tag + 2;
        if (down.whole[0] != tag || down.whole[PAGE / sizeof(UINT)] != ~tag ||
            down.tail[0] != ~tag) return tag + 3;
        if (!release(&up) || !release(&down)) return tag + 4;
    }
    return finish(0x12040008);
}
