#include <windows.h>
#include <xinput.h>

static HWND window;
static DWORD main_thread;
static volatile LONG turn;

// Waits for one message without ever sleeping, and wants no other.
static DWORD next(UINT id, WPARAM wp) {
    MSG m;
    const ULONGLONG end = GetTickCount64() + 10000;
    while (!PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        if (GetTickCount64() > end) return 1;
    }
    if (m.message != id || (id == WM_USER + 1 && m.wParam != wp)) return 2;
    DispatchMessageW(&m);
    return PeekMessageW(&m, NULL, 0, 0, PM_REMOVE) ? 3 : 0;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT id, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, id, wp, lp);
}

// Each step gives the first thread a message in another way.
static DWORD WINAPI giver(void *unused) {
    (void)unused;
    for (LONG i = 1; i <= 300; ++i) {
        while (turn != i) YieldProcessor();
        switch (i % 3) {
        case 0: if (!PostThreadMessageW(main_thread, WM_USER + 1, i, 0)) return 1; break;
        case 1: if (!PostMessageW(window, WM_USER + 1, i, 0)) return 2; break;
        case 2: if (!InvalidateRect(window, NULL, FALSE)) return 3; break;
        }
    }
    return 0;
}

DWORD entry(void) {
    static const wchar_t name[] = L"BlackIdlePoll";
    WNDCLASSW class = {.lpfnWndProc = proc, .hInstance = GetModuleHandleW(NULL), .lpszClassName = name};
    XINPUT_STATE state;
    XINPUT_BATTERY_INFORMATION battery;
    MSG m;
    DWORD code;
    for (unsigned i = 0; i < 60000; i++) {
        if (PeekMessageA(&m, 0, 0, 0, PM_REMOVE)) return 1;
        if (XInputGetState(3, &state) != ERROR_DEVICE_NOT_CONNECTED) return 2;
        if (XInputGetBatteryInformation(3, 0, &battery) != ERROR_DEVICE_NOT_CONNECTED) return 3;
        if (!(i % 1000)) {
            if (!PostMessageW(NULL, WM_USER + 1, i, 0)) return 4;
            if ((code = next(WM_USER + 1, i))) return 0x10 + code;
        }
    }
    if (XInputGetState(4, &state) != ERROR_BAD_ARGUMENTS || XInputGetState(3, NULL) != ERROR_BAD_ARGUMENTS ||
        XInputGetBatteryInformation(3, 2, &battery) != ERROR_BAD_ARGUMENTS) return 5;
    // A window that does not exist is an error, not an empty queue.
    SetLastError(77);
    if (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE) || GetLastError() != 77) return 6;
    if (PeekMessageW(&m, (HWND)(UINT_PTR)0x1234, 0, 0, PM_REMOVE) || GetLastError() != ERROR_INVALID_WINDOW_HANDLE) return 7;
    if (!RegisterClassW(&class)) return 8;
    window = CreateWindowExW(0, name, NULL, WS_POPUP | WS_VISIBLE, 0, 0, 64, 64, NULL, NULL, class.hInstance, NULL);
    if (!window || !ValidateRect(window, NULL)) return 9;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    for (unsigned i = 0; i < 1000; i++) if (PeekMessageW(&m, window, 0, 0, PM_REMOVE)) return 10;
    main_thread = GetCurrentThreadId();
    HANDLE thread = CreateThread(NULL, 0, giver, NULL, 0, NULL);
    if (!thread) return 11;
    for (LONG i = 1; i <= 300; ++i) {
        InterlockedExchange(&turn, i);
        if ((code = next(i % 3 == 2 ? WM_PAINT : WM_USER + 1, i))) return 0x20 + code;
    }
    if (WaitForSingleObject(thread, 10000) || !GetExitCodeThread(thread, &code) || code) return 12;
    // A pending message does not concern a thread that asks for other kinds.
    if (!PostMessageW(window, WM_USER + 1, 0, 0) || !InvalidateRect(window, NULL, FALSE)) return 16;
    for (unsigned i = 0; i < 60000; i++) {
        if (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE | PM_NOYIELD | PM_QS_SENDMESSAGE)) return 17;
    }
    if (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE | PM_QS_INPUT)) return 18;
    if (!PeekMessageW(&m, NULL, 0, 0, PM_NOREMOVE | PM_QS_PAINT) || m.message != WM_PAINT) return 19;
    if (!PeekMessageW(&m, NULL, 0, 0, PM_REMOVE | PM_QS_POSTMESSAGE) || m.message != WM_USER + 1) return 20;
    if (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE | PM_QS_POSTMESSAGE) || !ValidateRect(window, NULL)) return 21;
    const UINT_PTR timer = SetTimer(NULL, 0, 20, NULL);
    if (!timer) return 13;
    for (unsigned i = 0; i < 5; i++) if ((code = next(WM_TIMER, 0))) return 0x30 + code;
    if (!KillTimer(NULL, timer) || !DestroyWindow(window)) return 14;
    SetLastError(77);
    if (PeekMessageW(&m, window, 0, 0, PM_REMOVE) || GetLastError() != ERROR_INVALID_WINDOW_HANDLE) return 15;
    return 0x49504f4c;
}
