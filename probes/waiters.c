#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

enum { PARKED = 14, ROUNDS = 16000 };
static HANDLE ping, pong, quit[3];
static volatile LONG ready;
static volatile DWORD hits;

static DWORD WINAPI parked(void *arg) {
    DWORD i = (DWORD)(uintptr_t)arg;
    InterlockedIncrement(&ready);
    if (i & 1)
        return WaitForMultipleObjects(3, quit, FALSE, 60000) == WAIT_OBJECT_0 + 1 ? i + 1 : 0;
    return WaitForSingleObject(quit[1], 60000) == WAIT_OBJECT_0 ? i + 1 : 0;
}

static DWORD WINAPI other(void *arg) {
    (void)arg;
    for (DWORD i = 0; i < ROUNDS; ++i) {
        if (WaitForSingleObject(ping, INFINITE) != WAIT_OBJECT_0)
            return 1;
        hits += i + 1;
        if (!SetEvent(pong))
            return 2;
    }
    return 0;
}

uint64_t entry(void) {
    HANDLE jobs[PARKED + 1];
    ping = CreateEventW(NULL, FALSE, FALSE, NULL);
    pong = CreateEventW(NULL, FALSE, FALSE, NULL);
    for (DWORD i = 0; i < 3; ++i)
        quit[i] = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!ping || !pong || !quit[0] || !quit[1] || !quit[2])
        return 1;
    for (DWORD i = 0; i <= PARKED; ++i) {
        jobs[i] = CreateThread(NULL, 0, i == PARKED ? other : parked, (void *)(uintptr_t)i, 0, NULL);
        if (!jobs[i])
            return 2;
    }
    for (DWORD i = 0; i < ROUNDS; ++i) {
        if (!SetEvent(ping) || WaitForSingleObject(pong, INFINITE) != WAIT_OBJECT_0)
            return 3;
        if (hits != (i + 1) * (i + 2) / 2)
            return 4;
    }
    if (ready != PARKED || !SetEvent(quit[1]))
        return 5;
    if (WaitForMultipleObjects(PARKED + 1, jobs, TRUE, 1000) != WAIT_OBJECT_0)
        return 6;
    for (DWORD i = 0; i <= PARKED; ++i) {
        DWORD status;
        if (!GetExitCodeThread(jobs[i], &status) || status != (i == PARKED ? 0 : i + 1))
            return 7;
        CloseHandle(jobs[i]);
    }
    CloseHandle(ping);
    CloseHandle(pong);
    for (DWORD i = 0; i < 3; ++i)
        CloseHandle(quit[i]);
    return 0x51420000 + PARKED;
}
