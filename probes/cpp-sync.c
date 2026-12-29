// The x64 ABI used by Microsoft's std::mutex, condition_variable and call_once.
// MinGW's own C++ headers would exercise a different runtime.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define CRT __declspec(dllimport)
struct xtime { long long seconds; int nanoseconds; };
CRT void _Mtx_init_in_situ(void *, int);
CRT int _Mtx_lock(void *);
CRT int _Mtx_unlock(void *);
CRT void _Mtx_destroy_in_situ(void *);
CRT void _Cnd_init_in_situ(void *);
CRT int _Cnd_wait(void *, void *);
CRT int _Cnd_timedwait(void *, void *, const struct xtime *);
CRT int _Cnd_signal(void *);
CRT void _Cnd_destroy_in_situ(void *);
CRT BOOL __crtInitOnceExecuteOnce(PINIT_ONCE, PINIT_ONCE_FN, void *, void **);

static ULONG64 mutex[10], condition[9];
static INIT_ONCE once;
static SRWLOCK shared;
static int ready, calls;

static BOOL CALLBACK start(PINIT_ONCE flag, void *arg, void **out) {
    (void)flag, (void)arg, (void)out;
    ++calls;
    return TRUE;
}

static DWORD WINAPI worker(void *unused) {
    (void)unused;
    CHECK(!_Mtx_lock(mutex));
    CHECK(__crtInitOnceExecuteOnce(&once, start, NULL, NULL));
    CHECK(TryAcquireSRWLockShared(&shared));
    CHECK(!TryAcquireSRWLockExclusive(&shared));
    ReleaseSRWLockShared(&shared);
    ready = 1;
    CHECK(!_Cnd_signal(condition));
    CHECK(!_Mtx_unlock(mutex));
    return 0;
}

int entry(void) {
    _Mtx_init_in_situ(mutex, 2);
    _Cnd_init_in_situ(condition);
    CHECK(!_Mtx_lock(mutex));
    HMODULE crt = GetModuleHandleA("msvcp140.dll");
    CHECK(crt);
    if (GetProcAddress(crt, "_Cnd_wait")) {
        // A deadline in the past times out and returns with the mutex held.
        const struct xtime past = {1, 0};
        CHECK(_Cnd_timedwait(condition, mutex, &past) == 2);
        CHECK(__crtInitOnceExecuteOnce(&once, start, NULL, NULL));
        // std::shared_mutex is an SRW lock.
        AcquireSRWLockShared(&shared);
        HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
        CHECK(thread);
        while (!ready)
            CHECK(!_Cnd_wait(condition, mutex));
        ReleaseSRWLockShared(&shared);
        CHECK(TryAcquireSRWLockExclusive(&shared));
        ReleaseSRWLockExclusive(&shared);
        CHECK(WaitForSingleObject(thread, 5000) == WAIT_OBJECT_0);
        DWORD result;
        CHECK(GetExitCodeThread(thread, &result) && !result && calls == 1);
        CloseHandle(thread);
    }
    CHECK(!_Mtx_unlock(mutex));
    _Cnd_destroy_in_situ(condition);
    _Mtx_destroy_in_situ(mutex);
    return 0x51cc14;
}
