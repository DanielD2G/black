#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
static DWORD WINAPI work(void *arg) {
    GROUP_AFFINITY g;
    if (!GetThreadGroupAffinity(GetCurrentThread(), &g) || g.Mask != 1 || g.Group) return 0;
    return GetCurrentThreadId() ^ (DWORD)(uintptr_t)arg;
}
uint64_t entry(void) {
    DWORD tid, status;
    HANDLE t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, work, (void *)123, CREATE_SUSPENDED, NULL, &tid);
    CHECK(t && tid != GetCurrentThreadId());
    GROUP_AFFINITY old, all, chosen = {.Mask = 1};
    CHECK(GetThreadGroupAffinity(t, &all) && all.Mask && !all.Group);
    CHECK(SetThreadGroupAffinity(t, &chosen, &old) && old.Mask == all.Mask);
    chosen.Group = 1;
    CHECK(!SetThreadGroupAffinity(t, &chosen, NULL) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(SetThreadIdealProcessor(t, 0) != MAXDWORD && SetThreadIdealProcessor(t, 0) == 0);
    CHECK(SetThreadIdealProcessor(t, 65) == MAXDWORD && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(ResumeThread(t) == 1 && WaitForSingleObject(t, 2000) == WAIT_OBJECT_0);
    CHECK(GetExitCodeThread(t, &status) && status == (tid ^ 123) && CloseHandle(t));
    CHECK(!CreateRemoteThreadEx(NULL, NULL, 0, work, NULL, 0, NULL, NULL) && GetLastError() == ERROR_INVALID_HANDLE);
    return 0x47525031;
}
