#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

// SetName publishes the terminating WCHAR under WKPDID_D3DDebugObjectNameW.
static const GUID tag = {0x4cca5fd8, 0x921f, 0x42c8, {0x85,0x66,0x70,0xca,0xf2,0xa9,0xb7,0x41}};

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandAllocator *alloc;
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) ||
        ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator,
                                             (void **)&alloc))
        return 1;
#ifdef BLACK_TIMES
    LARGE_INTEGER start, end;
    QueryPerformanceCounter(&start);
#endif
    for (unsigned i = 0; i < 20000; ++i) {
        WCHAR name[12] = {65 + (i & 15), 66, 67, 68, 69, 70, 71, 72, 0};
        WCHAR got[12];
        UINT n = sizeof(got);
        if (ID3D12CommandAllocator_SetName(alloc, name) ||
            ID3D12CommandAllocator_GetPrivateData(alloc, &tag, &n, got) ||
            n != 18 || got[0] != name[0] || got[8])
            return 2;
    }
#ifdef BLACK_TIMES
    QueryPerformanceCounter(&end);
#endif
    ID3D12CommandAllocator_Release(alloc);
    ID3D12Device_Release(dev);
#ifdef BLACK_TIMES
    return UINT64_C(0x1200000000000000) | (end.QuadPart - start.QuadPart);
#else
    return 0x12004e41;
#endif
}
