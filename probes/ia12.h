#pragma once

enum { PAGE_SIZE12 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, VB_OFFSET = 48, IB_OFFSET = 20 };
static ID3D12Resource *vertices, *indices;

static int place_geometry(ID3D12Device *device, D3D12_RESOURCE_DESC *desc,
                          D3D12_VERTEX_BUFFER_VIEW *vb, D3D12_INDEX_BUFFER_VIEW *ib) {
    D3D12_HEAP_DESC memory = {.SizeInBytes = 3 * PAGE_SIZE12,
                              .Properties = local,
                              .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3D12Heap *pool;
    if (FAILED(ID3D12Device_CreateHeap(device, &memory, &IID_ID3D12Heap, (void **)&pool)) ||
        FAILED(ID3D12Device_CreatePlacedResource(device, pool, PAGE_SIZE12, desc,
                                                 D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                 &IID_ID3D12Resource, (void **)&vertices)) ||
        FAILED(ID3D12Device_CreatePlacedResource(device, pool, 2 * PAGE_SIZE12, desc,
                                                 D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                 &IID_ID3D12Resource, (void **)&indices)))
        return 0;
    ID3D12Heap_Release(pool);
    vb->BufferLocation = ID3D12Resource_GetGPUVirtualAddress(vertices) + VB_OFFSET;
    ib->BufferLocation = ID3D12Resource_GetGPUVirtualAddress(indices) + IB_OFFSET;
    return 1;
}

static void upload_geometry(ID3D12GraphicsCommandList *list, ID3D12Resource *src, UINT start,
                            unsigned frame) {
    if (frame < 2) {
        ID3D12GraphicsCommandList_CopyBufferRegion(list, vertices, VB_OFFSET, src, start,
                                                   offsetof(Geometry, index));
#ifndef BLACK_IA_STATE
        transition(list, vertices, D3D12_RESOURCE_STATE_COPY_DEST,
                   D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER);
#endif
    }
    if (!frame) {
        ID3D12GraphicsCommandList_CopyBufferRegion(list, indices, IB_OFFSET, src,
                                                   start + offsetof(Geometry, index),
                                                   sizeof(geometry.index));
        transition(list, indices, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDEX_BUFFER);
    }
#ifdef BLACK_IA_PARTIAL
    // Rewrites two of the indices with the values that they already had.
    if (frame == 1) {
        transition(list, indices, D3D12_RESOURCE_STATE_INDEX_BUFFER, D3D12_RESOURCE_STATE_COPY_DEST);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, indices, IB_OFFSET + 4, src,
                                                   start + offsetof(Geometry, index) + 4, 4);
        transition(list, indices, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDEX_BUFFER);
    }
#endif
}
