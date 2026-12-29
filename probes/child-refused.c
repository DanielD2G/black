// CreateProcess and ShellExecuteEx when the program cannot start: they say FALSE and why, and leave nothing to
// close. tools/probe-suite.py asks for the answer of the tablet, where no program runs next to its parent.
#define WIN32_LEAN_AND_MEAN
#define UNICODE
#include <windows.h>
#include <shellapi.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    WCHAR self[MAX_PATH], parent[8];
    if (GetEnvironmentVariableW(L"PARENT", parent, 8)) return 1;
    CHECK(SetEnvironmentVariableW(L"PARENT", L"probe"));
    DWORD length = GetModuleFileNameW(NULL, self, MAX_PATH);
    CHECK(length && length < MAX_PATH);
    STARTUPINFOW start = {.cb = sizeof(start)};
    PROCESS_INFORMATION made = {self, self, 1, 1};
    SetLastError(0);
    CHECK(!CreateProcessW(self, NULL, NULL, NULL, FALSE, 0, NULL, NULL, &start, &made));
    CHECK(GetLastError() == ERROR_BAD_EXE_FORMAT);
    CHECK(!made.hProcess && !made.hThread && !made.dwProcessId && !made.dwThreadId);
    WCHAR line[] = L"no-such-program.exe -a \"b c\"";
    CHECK(!CreateProcessW(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &start, &made));
    CHECK(GetLastError() == ERROR_FILE_NOT_FOUND);
    SHELLEXECUTEINFOW shell = {.cbSize = sizeof(shell), .fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI, .lpFile = self,
                               .nShow = SW_SHOWNORMAL};
    CHECK(!ShellExecuteExW(&shell) && GetLastError() == ERROR_BAD_EXE_FORMAT);
    CHECK(!shell.hProcess && (INT_PTR)shell.hInstApp <= 32);
    return 0x43484c44;
}
