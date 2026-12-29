#include "small12.h"

// Thousands of blocks of memory at once: upload buffers of the smallest size and
// pages of the program. Each keeps its own contents, and all can go away.
enum { COUNT = 1500 };
static ID3D12Resource *uploads[COUNT];
static volatile UINT *pages[COUNT];

uint64_t entry(void) {
    ID3D12Resource *read;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, COUNT * 4, &read)))
        return 1;
    for (UINT i = 0; i < COUNT; ++i) {
        void *mapped;
        if (FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 256, &uploads[i])) ||
            FAILED(ID3D12Resource_Map(uploads[i], 0, NULL, &mapped)))
            return UINT64_C(0xb0f) << 32 | i;
        *(volatile UINT *)mapped = 0x10000 + i;
        pages[i] = VirtualAlloc(NULL, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (!pages[i])
            return UINT64_C(0xa11) << 32 | i;
        *pages[i] = 0x20000 + i;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 4 * i, uploads[i], 0, 4);
    }
    const UINT *words = finish(read);
    if (!words)
        return 2;
    for (UINT i = 0; i < COUNT; ++i) {
        if (words[i] != 0x10000 + i || *pages[i] != 0x20000 + i)
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | words[i];
        ID3D12Resource_Release(uploads[i]);
        if (!VirtualFree((void *)pages[i], 0, MEM_RELEASE))
            return 3;
    }
    return 0x51201017;
}
