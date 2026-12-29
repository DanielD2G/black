#include "small12.h"

// A program can release an allocator before the list that was just reset on it.
// The first rounds go through the dispatcher, the others record without it.
uint64_t entry(void) {
    enum { ROUNDS = 20 };
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *late;
    (void)desc;
    if (FAILED(start()) || FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 1;
    for (UINT turn = 0; turn < 3; ++turn) {
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
            FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&late)))
            return 2;
        for (UINT i = 0; i < ROUNDS; ++i)
            if (FAILED(ID3D12GraphicsCommandList_Close(late)) || FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(late, pool, NULL)))
                return 0x100 + i;
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(late, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        if (ID3D12CommandAllocator_Release(pool) || ID3D12GraphicsCommandList_Release(late))
            return 3;
    }
    return 0x5120101c;
}
