#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

__declspec(dllimport) HRESULT WINAPI DXGIGetDebugInterface1(UINT, const GUID *, void **);

uint64_t entry(void) {
    static const GUID iid = {0};
    const GUID *inputs[] = {&iid, (const GUID *)(uintptr_t)1};
    for (unsigned i = 0; i < 2; i++) {
        void *out = (void *)(uintptr_t)123;
        HRESULT hr = DXGIGetDebugInterface1(0, inputs[i], &out);
        if ((uint32_t)hr != 0x887a002d || out)
            return 1 + i;
    }
    return 0x44424731;
}
