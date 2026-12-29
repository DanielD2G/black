#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
static HANDLE changed, consumed;
static volatile BYTE *code;
enum { rounds = 512 };

static DWORD WINAPI execute(void *arg) {
    (void)arg;
    DWORD sum = 0;
    for (DWORD i = 1; i <= rounds; ++i) {
        if (WaitForSingleObject(changed, 5000)) return 1;
        DWORD value = ((DWORD (*)(void))(uintptr_t)code)();
        if (value != i) return 2;
        sum += value;
        if (!SetEvent(consumed)) return 3;
    }
    return sum;
}

DWORD entry(void) {
    code = VirtualAlloc(NULL, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    changed = CreateEventW(NULL, FALSE, FALSE, NULL);
    consumed = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!code || !changed || !consumed) return 1;
    code[3] = 0xb8; // mov eax,imm32
    code[8] = 0xc3;
    code += 3;
    HANDLE thread = CreateThread(NULL, 0, execute, NULL, 0, NULL);
    if (!thread) return 2;
    for (DWORD i = 1; i <= rounds; ++i) {
        *(volatile DWORD *)(code + 1) = i;
        if (!SetEvent(changed) || WaitForSingleObject(consumed, 5000)) return 3;
    }
    DWORD sum;
    if (WaitForSingleObject(thread, 5000) || !GetExitCodeThread(thread, &sum)) return 4;
    CloseHandle(thread);
    CloseHandle(changed);
    CloseHandle(consumed);
    if (!VirtualFree((void *)(code - 3), 0, MEM_RELEASE)) return 5;
    return sum == rounds * (rounds + 1) / 2 ? sum : 6;
}
