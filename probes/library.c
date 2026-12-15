#include <stdint.h>
#include <windows.h>

static DWORD marker = 17;
static DWORD *volatile relocated = &marker;
static DWORD state;
static DWORD attached;
static DWORD detached;
static volatile DWORD *events;
static HINSTANCE module;
static DWORD initial_tls = 23;
static DWORD tls_index;

static DWORD *local(void) {
    uintptr_t *slots;
    __asm__("movq %%gs:0x58, %0" : "=r"(slots));
    return (DWORD *) slots[tls_index];
}

static void NTAPI callback(void *instance, DWORD reason, void *reserved) {
    if (reason == DLL_PROCESS_ATTACH || reason == DLL_THREAD_ATTACH) {
        DWORD *slot = local();
        if (*slot == 23 && slot[1] == 0) *slot = GetCurrentThreadId() + 100;
    } else if (events) {
        *events = (*events << 4) | (reason == DLL_THREAD_DETACH ? 2 : 4);
    }
}

static PIMAGE_TLS_CALLBACK callbacks[] = { callback, NULL };

const IMAGE_TLS_DIRECTORY64 _tls_used = {
    (uintptr_t)&initial_tls,
    (uintptr_t)(&initial_tls + 1),
    (uintptr_t)&tls_index,
    (uintptr_t)callbacks,
    sizeof(DWORD),
    0
};

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, void *reserved) {
    switch (reason) {
        case DLL_PROCESS_ATTACH:
            if (*relocated != 17 || *local() != 101) return FALSE;
            module = instance;
            state = 7;
            break;
        case DLL_THREAD_ATTACH:
            if (*local() == 100 + GetCurrentThreadId()) attached++;
            break;
        case DLL_THREAD_DETACH:
            if (*local() == 100 + GetCurrentThreadId()) detached++;
            if (events) *events = (*events << 4) | 1;
            break;
        case DLL_PROCESS_DETACH:
            if (events) *events = (*events << 4) | 3;
            break;
    }
    return TRUE;
}

__declspec(dllexport) DWORD WINAPI evaluate(DWORD a, DWORD b, DWORD c, DWORD d, DWORD e) {
    if (module != GetModuleHandleW(L"Check.dll") || *local() != 100 + GetCurrentThreadId()) return 0;
    return state + attached + detached + a + b + c + d + e;
}

__declspec(dllexport) DWORD WINAPI leave(void *arg) {
    events = arg;
    FreeLibraryAndExitThread(module, 0x81234567);
}
