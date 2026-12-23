#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>

enum { THREADS = 8, ROUNDS = 4096 };
static CRITICAL_SECTION cs;
static SRWLOCK srw;
static volatile DWORD sum, count, mirror;
static DWORD tls, fls, pid;
typedef void (WINAPI *SrwOp)(PSRWLOCK);
static SrwOp take, drop, read_lock, read_unlock;

static DWORD WINAPI worker(void *arg) {
    DWORD tid = GetCurrentThreadId();
    uintptr_t id = (uintptr_t)arg;
    if (!tid || GetCurrentProcessId() != pid || TlsGetValue(tls) || FlsGetValue(fls)) return 1;
    for (unsigned i = 0; i < ROUNDS; ++i) {
        uintptr_t value = (id << 32) | i;
        if (!TlsSetValue(tls, (void *)value) || !FlsSetValue(fls, (void *)~value)) return 2;
        EnterCriticalSection(&cs);
        if (!TryEnterCriticalSection(&cs) || cs.RecursionCount != 2 ||
            (uintptr_t)cs.OwningThread != tid) return 3;
        sum += id;
        LeaveCriticalSection(&cs);
        LeaveCriticalSection(&cs);
        // MinGW emits direct calls to SRW import thunks. Cross the same
        // lock between those thunks and resolved indirect calls.
        if (i == 0) AcquireSRWLockExclusive(&srw);
        else take(&srw);
        ++count;
        mirror = count * 7;
        if (i == 1) ReleaseSRWLockExclusive(&srw);
        else drop(&srw);
        if (i == 0) AcquireSRWLockShared(&srw);
        else read_lock(&srw);
        if (count * 7 != mirror || TryAcquireSRWLockExclusive(&srw)) return 4;
        if (i == 1) ReleaseSRWLockShared(&srw);
        else read_unlock(&srw);
        SetLastError(123);
        if (GetLastError() != 123 || TlsGetValue(tls) != (void *)value || GetLastError()) return 5;
        SetLastError(321);
        if (FlsGetValue(fls) != (void *)~value || GetLastError() || GetCurrentThreadId() != tid) return 6;
    }
    return 0;
}

uint64_t entry(void) {
    HANDLE jobs[THREADS];
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
    take = (SrwOp)(uintptr_t)GetProcAddress(k, "AcquireSRWLockExclusive");
    drop = (SrwOp)(uintptr_t)GetProcAddress(k, "ReleaseSRWLockExclusive");
    read_lock = (SrwOp)(uintptr_t)GetProcAddress(k, "AcquireSRWLockShared");
    read_unlock = (SrwOp)(uintptr_t)GetProcAddress(k, "ReleaseSRWLockShared");
    if (!take || !drop || !read_lock || !read_unlock) return 17;
    InitializeCriticalSection(&cs);
    pid = GetCurrentProcessId();
    tls = TlsAlloc();
    fls = FlsAlloc(NULL);
    if (!pid || tls == TLS_OUT_OF_INDEXES || fls == FLS_OUT_OF_INDEXES) return 10;
    for (uintptr_t i = 0; i < THREADS; ++i) {
        jobs[i] = CreateThread(NULL, 0, worker, (void *)(i+1), 0, NULL);
        if (!jobs[i]) return 11;
    }
    if (WaitForMultipleObjects(THREADS, jobs, TRUE, 10000) != WAIT_OBJECT_0) return 12;
    for (unsigned i = 0; i < THREADS; ++i) {
        DWORD result;
        if (!GetExitCodeThread(jobs[i], &result) || !CloseHandle(jobs[i])) return 13;
        if (result) return result;
    }
    if (cs.LockCount != -1 || cs.RecursionCount || cs.OwningThread || srw.Ptr) return 14;
    if (TlsGetValue(tls) || FlsGetValue(fls) || !TlsFree(tls) || !FlsFree(fls)) return 15;
    DeleteCriticalSection(&cs);
    return sum == ROUNDS * THREADS * (THREADS + 1) / 2 &&
           count == ROUNDS * THREADS && mirror == count * 7 ? 42 : 16;
}
