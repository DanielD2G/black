#define _WIN32_WINNT 0x0601
#include <windows.h>

DWORD entry(void) {
#ifdef SPARSE
    for (unsigned i = 0; i < 256; ++i) {
        if (!VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE))
            return 3;
    }
#endif
    HANDLE batch[36];
    DWORD closed = 0;
    for (unsigned frame = 0; frame < 1024; ++frame) {
        for (unsigned i = 0; i < 36; ++i) {
            batch[i] = CreateSemaphoreExW(NULL, 0, 1, NULL, 0, SEMAPHORE_ALL_ACCESS);
            if (!batch[i])
                return 1;
        }
        for (unsigned i = 0; i < 36; ++i) {
            if (!CloseHandle(batch[i]))
                return 2;
            ++closed;
        }
    }
    return closed;
}
