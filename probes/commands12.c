#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include <stddef.h>

_Static_assert(offsetof(ID3D12GraphicsCommandList7Vtbl, Barrier) == 80 * 8 &&
               offsetof(ID3D12Fence1Vtbl, GetCreationFlags) == 11 * 8, "D3D12 list ABI");

uint64_t entry(void) {
    ID3D12Device *d;
    ID3D12CommandQueue *q = (void *)1;
    ID3D12CommandAllocator *a[2];
    ID3D12GraphicsCommandList7 *l[2];
    ID3D12Fence1 *f;
    D3D12_COMMAND_QUEUE_DESC desc = {0};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&d)))
        return 1;
    if (ID3D12Device_CreateCommandQueue(d, &desc, &IID_ID3D12Fence, (void **)&q) != E_NOINTERFACE ||
        q || ID3D12Device_CreateCommandQueue(d, &desc, &IID_ID3D12CommandQueue, NULL) != S_FALSE ||
        FAILED(ID3D12Device_CreateCommandQueue(d, &desc, &IID_ID3D12CommandQueue, (void **)&q)))
        return 2;
    if (FAILED(ID3D12Device_CreateFence(d, 2, D3D12_FENCE_FLAG_NON_MONITORED, &IID_ID3D12Fence1,
                                        (void **)&f)) ||
        ID3D12Fence1_GetCreationFlags(f) != D3D12_FENCE_FLAG_NON_MONITORED)
        return 3;
    for (unsigned i = 0; i < 2; ++i) {
        if (FAILED(ID3D12Device_CreateCommandAllocator(d, 0, &IID_ID3D12CommandAllocator,
                                                       (void **)&a[i])) ||
            FAILED(ID3D12Device_CreateCommandList(d, 0, 0, a[i], NULL, &IID_ID3D12GraphicsCommandList7,
                                                  (void **)&l[i])))
            return 4;
        ID3D12GraphicsCommandList6 *six;
        if (FAILED(ID3D12GraphicsCommandList7_QueryInterface(l[i], &IID_ID3D12GraphicsCommandList6,
                                                             (void **)&six)) || (void *)six != l[i])
            return 5;
        ID3D12GraphicsCommandList6_Release(six);
    }
    ID3D12CommandQueue_BeginEvent(q, 0, "test", 4);
    for (unsigned i = 0; i < 2; ++i) {
        if (ID3D12CommandAllocator_Reset(a[i]) != E_FAIL ||
            ID3D12GraphicsCommandList7_Reset(l[i], a[i], NULL) != E_FAIL)
            return 6;
        ID3D12GraphicsCommandList7_ClearState(l[i], NULL);
        ID3D12GraphicsCommandList7_SetMarker(l[i], 0, "test", 4);
        ID3D12GraphicsCommandList7_RSSetShadingRate(l[i], D3D12_SHADING_RATE_1X1, NULL);
        ID3D12GraphicsCommandList7_RSSetShadingRateImage(l[i], NULL);
        ID3D12GraphicsCommandList7_Barrier(l[i], 0, NULL);
        if (FAILED(ID3D12GraphicsCommandList7_Close(l[i])) ||
            ID3D12GraphicsCommandList7_Close(l[i]) != E_FAIL)
            return 7;
    }
    ID3D12CommandQueue_ExecuteCommandLists(q, 2, (ID3D12CommandList *const *)l);
    ID3D12CommandQueue_EndEvent(q);
    if (FAILED(ID3D12CommandQueue_Signal(q, (ID3D12Fence *)f, 7)) ||
        ID3D12Fence1_GetCompletedValue(f) != 7 || ID3D12Device_Release(d) != 6)
        return 8;
    for (unsigned i = 0; i < 2; ++i) {
        ID3D12GraphicsCommandList7_Release(l[i]);
        ID3D12CommandAllocator_Release(a[i]);
    }
    ID3D12CommandQueue_Release(q);
    ID3D12Fence1_Release(f);
    return 0xc0120007;
}
