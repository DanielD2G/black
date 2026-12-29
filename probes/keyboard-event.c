#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

static HWND window;
static WNDCLASSW cls;
static BYTE keys[256];
static MSG msg;
static HKL us, intl;
static DWORD owner;
static const ULONG_PTR marker = 0xfedcba9876543210ULL;

static LRESULT CALLBACK proc(HWND hwnd, UINT id, WPARAM wp, LPARAM lp) {
    if (id == WM_KEYDOWN && wp == 'A' && (GetKeyState('A') & 0x8000) &&
        (ULONG_PTR)GetMessageExtraInfo() == marker)
        return 42;
    return DefWindowProcW(hwnd, id, wp, lp);
}

static BOOL take(UINT id, WPARAM vk) {
    return PeekMessageW(&msg, window, WM_KEYFIRST, WM_KEYLAST, PM_REMOVE) &&
           msg.hwnd == window && msg.message == id && msg.wParam == vk;
}

static BOOL pair(WORD scan, DWORD flags) {
    INPUT events[2] = {
        {.type = INPUT_KEYBOARD, .ki = {.wScan = scan, .dwFlags = flags}},
        {.type = INPUT_KEYBOARD, .ki = {.wScan = scan, .dwFlags = flags | KEYEVENTF_KEYUP}},
    };
    return SendInput(2, events, sizeof(INPUT)) == 2;
}

static int transitions(void) {
    INPUT event = {.type = INPUT_KEYBOARD, .ki = {
        .wVk = 'X', .wScan = 0xe01e, .dwFlags = KEYEVENTF_SCANCODE, .time = 4321,
        .dwExtraInfo = marker
    }};
    if (SendInput(0, &event, sizeof(INPUT)) || GetLastError() != ERROR_INVALID_PARAMETER ||
        SendInput(1, &event, 32) || GetLastError() != ERROR_INVALID_PARAMETER ||
        SendInput(1, NULL, sizeof(INPUT)) || GetLastError() != ERROR_NOACCESS) return 3;
    if (SendInput(1, &event, sizeof(INPUT)) != 1 || !GetInputState() ||
        GetQueueStatus(QS_KEY | QS_POSTMESSAGE) != MAKELONG(QS_KEY, QS_KEY)) return 4;
    if ((WORD)GetAsyncKeyState('A') != 0x8001 || (WORD)GetAsyncKeyState('A') != 0x8000 ||
        GetKeyState('A') || GetAsyncKeyState('X')) return 5;
    if (!PeekMessageW(&msg, window, WM_KEYDOWN, WM_KEYDOWN, PM_NOREMOVE) ||
        msg.wParam != 'A' || GetKeyState('A') || !GetKeyboardState(keys) || keys['A']) return 6;
    if (!take(WM_KEYDOWN, 'A') || msg.lParam != 0x001e0001 || msg.time != 4321 ||
        GetMessageTime() != 4321 || DispatchMessageW(&msg) != 42) return 7;
    if (!GetKeyboardState(keys) || !(keys['A'] & 0x80)) return 8;
    keybd_event('A', 0x1e, 0, marker);
    if (!take(WM_KEYDOWN, 'A') || msg.lParam != 0x401e0001 ||
        (WORD)GetAsyncKeyState('A') != 0x8000 || (ULONG_PTR)GetMessageExtraInfo() != marker) return 9;
    keybd_event('A', 0x1e, KEYEVENTF_KEYUP, 0);
    if (GetAsyncKeyState('A') || !(GetKeyState('A') & 0x8000) ||
        !take(WM_KEYUP, 'A') || (DWORD)msg.lParam != 0xc01e0001 ||
        (GetKeyState('A') & 0x8000) || GetMessageExtraInfo()) return 10;
    if (!PostMessageW(window, WM_KEYDOWN, 'B', 1) || GetInputState() ||
        !take(WM_KEYDOWN, 'B') || GetKeyState('B') || GetAsyncKeyState('B')) return 11;
    if (!GetKeyboardState(keys)) return 12;
    keys['Z'] = 0x80;
    if (!SetKeyboardState(keys) || !(GetKeyState('Z') & 0x8000) || GetAsyncKeyState('Z')) return 13;
    if (!pair(0x03c0, KEYEVENTF_UNICODE) || !take(WM_KEYDOWN, VK_PACKET) ||
        !TranslateMessage(&msg) || !take(WM_CHAR, 0x03c0) || msg.lParam != 1 ||
        !take(WM_KEYUP, VK_PACKET)) return 14;
    return 0;
}

static int keypad(void) {
    for (int num = 0; num < 2; ++num) {
        for (int shift = 0; shift < 2; ++shift) {
            if (shift) {
                keybd_event(VK_RSHIFT, 0x36, KEYEVENTF_EXTENDEDKEY, 0);
                if (!take(WM_KEYDOWN, VK_SHIFT) || !(GetKeyState(VK_RSHIFT) & 0x8000) ||
                    !(GetKeyState(VK_SHIFT) & 0x8000) || (GetKeyState(VK_LSHIFT) & 0x8000)) return 15;
            }
            WPARAM vk = num && !shift ? VK_NUMPAD8 : VK_UP;
            if (!pair(0x48, KEYEVENTF_SCANCODE) || !take(WM_KEYDOWN, vk) ||
                !take(WM_KEYUP, vk)) return 16;
            if (!pair(0x48, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY) ||
                !take(WM_KEYDOWN, VK_UP) || msg.lParam != 0x01480001 ||
                !take(WM_KEYUP, VK_UP)) return 17;
            if (shift) {
                keybd_event(VK_RSHIFT, 0x36, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
                if (!take(WM_KEYUP, VK_SHIFT) || (GetKeyState(VK_SHIFT) & 0x8000)) return 18;
            }
        }
        keybd_event(VK_NUMLOCK, 0x45, KEYEVENTF_EXTENDEDKEY, 0);
        keybd_event(VK_NUMLOCK, 0x45, KEYEVENTF_EXTENDEDKEY, 0);
        keybd_event(VK_NUMLOCK, 0x45, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
        if (!take(WM_KEYDOWN, VK_NUMLOCK) || !take(WM_KEYDOWN, VK_NUMLOCK) ||
            !take(WM_KEYUP, VK_NUMLOCK) || (GetKeyState(VK_NUMLOCK) & 1) == num) return 19;
    }
    return 0;
}

static DWORD WINAPI sender(void *param) {
    BYTE state[256];
    WCHAR out[2];
    if (GetKeyboardLayout(0) != us || GetKeyboardLayout(owner) != intl ||
        !GetKeyboardState(state) || state['Z'] || GetKeyState('Z')) return 20;
    if (ToUnicodeEx('E', 0x12, state, out, 2, 0, intl) != 1 || out[0] != 'e') return 21;
    if (!pair(0x1d, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY) ||
        !pair((WORD)(uintptr_t)param, KEYEVENTF_SCANCODE) ||
        PeekMessageW(&msg, NULL, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE)) return 22;
    return 0;
}

static int from_worker(WORD scan, WPARAM vk, UINT id, WPARAM ch) {
    HANDLE thread = CreateThread(NULL, 0, sender, (void *)(uintptr_t)scan, 0, NULL);
    DWORD code;
    if (!thread || MsgWaitForMultipleObjects(0, NULL, FALSE, 1000, QS_KEY) != WAIT_OBJECT_0 ||
        WaitForSingleObject(thread, 1000) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || !CloseHandle(thread)) return 23;
    if (code) return (int)code;
    if (!take(WM_KEYDOWN, VK_CONTROL) || msg.lParam != 0x011d0001 ||
        !(GetKeyState(VK_RCONTROL) & 0x8000) || (GetKeyState(VK_LCONTROL) & 0x8000) ||
        !take(WM_KEYUP, VK_CONTROL) || (GetKeyState(VK_CONTROL) & 0x8000)) return 24;
    if (!take(WM_KEYDOWN, vk) || !TranslateMessage(&msg) ||
        !take(id, ch) || !take(WM_KEYUP, vk)) return 25;
    return 0;
}

uint64_t entry(void) {
#ifdef KEY_POLL_BENCH
    unsigned state = 0;
    for (unsigned i = 0; i < 32768; i++) {
        state |= (WORD)GetAsyncKeyState(i & 255);
        state |= (WORD)GetKeyState(i & 255);
    }
    return state ? 29 : 0x4b455645;
#endif
    owner = GetCurrentThreadId();
    us = GetKeyboardLayout(0);
    cls.hInstance = GetModuleHandleW(NULL);
    cls.lpszClassName = L"KeyboardEvent";
    cls.lpfnWndProc = proc;
    if (!RegisterClassW(&cls)) return 1;
    window = CreateWindowExW(0, cls.lpszClassName, L"Keys", WS_POPUP | WS_VISIBLE,
                            0, 0, 128, 128, NULL, NULL, cls.hInstance, NULL);
    if (!window || GetFocus() != window) return 2;
    int result = transitions();
    if (result || (result = keypad())) return result;
    if (!pair(0x28, KEYEVENTF_SCANCODE) || !take(WM_KEYDOWN, VK_OEM_7) ||
        !TranslateMessage(&msg) || !take(WM_CHAR, 0x27) || !take(WM_KEYUP, VK_OEM_7)) return 26;
    intl = LoadKeyboardLayoutW(L"00020409", KLF_ACTIVATE);
    if (!intl || intl == us || GetKeyboardLayout(0) != intl) return 27;
    if ((result = from_worker(0x28, VK_OEM_7, WM_DEADCHAR, 0x27)) ||
        (result = from_worker(0x12, 'E', WM_CHAR, 0xe9))) return result;
    if (!(GetKeyState('Z') & 0x8000) || ActivateKeyboardLayout(us, 0) != intl ||
        !DestroyWindow(window) || !UnregisterClassW(cls.lpszClassName, cls.hInstance)) return 28;
    return 0x4b455645;
}
