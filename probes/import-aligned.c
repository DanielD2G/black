#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <malloc.h>
#include <stdint.h>

DWORD entry(void) {
    CONDITION_VARIABLE cv = CONDITION_VARIABLE_INIT;
    CRITICAL_SECTION cs;
    InitializeCriticalSection(&cs);
    uint32_t sum = 0;
    for (uint32_t i = 0; i < 20000; ++i) {
        const size_t alignment = (i & 1) ? 64 : 16;
        uint32_t *p = _aligned_malloc(128, alignment);
        if (!p || ((uintptr_t)p & (alignment - 1))) return 1;
        for (uint32_t j = 0; j < 32; ++j)
            p[j] = i + 3 * j;
        if ((i & 3) == 0) {
            p = _aligned_realloc(p, 256, 128);
            if (!p || ((uintptr_t)p & 127)) return 2;
        }
        for (uint32_t j = 0; j < 32; ++j)
            sum += p[j];
        _aligned_free(p);
        if ((i & 7) == 0) {
            EnterCriticalSection(&cs);
            if (SleepConditionVariableCS(&cv, &cs, 0) || GetLastError() != ERROR_TIMEOUT)
                return 3;
            LeaveCriticalSection(&cs);
        }
    }
    DeleteCriticalSection(&cs);
    return sum;
}
