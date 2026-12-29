#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

static const volatile uint32_t values[8] = { 2, 3, 5, 7, 11, 13, 17, 19 };
static uint32_t results[2];

static DWORD WINAPI add(void *context) {
    uint32_t acc = 0;
    for (uint32_t i = 0; i < (1u << 22); ++i)
        acc += values[i & 7];
    *(uint32_t *)context = acc;
    return 0;
}

static DWORD WINAPI mix(void *context) {
    uint32_t acc = 0x12345678;
    for (uint32_t i = 0; i < (1u << 22); ++i)
        acc = (acc * 33) ^ values[(i + 3) & 7];
    *(uint32_t *)context = acc;
    return 0;
}

uint64_t entry(void) {
    HANDLE jobs[2];
    jobs[0] = CreateThread(NULL, 0, add, results, 0, NULL);
    jobs[1] = CreateThread(NULL, 0, mix, results + 1, 0, NULL);
    if (!jobs[0] || !jobs[1]) return 1;
    if (WaitForMultipleObjects(2, jobs, TRUE, INFINITE) != WAIT_OBJECT_0) return 2;
    if (!CloseHandle(jobs[0]) || !CloseHandle(jobs[1])) return 3;
    return ((uint64_t)results[0] << 32) | results[1];
}
