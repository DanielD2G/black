#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)
#define HEADER sizeof(RAWINPUTHEADER)
#define FAIL ((UINT)-1)

_Static_assert(sizeof(RAWINPUTDEVICE) == 16 && HEADER == 24 && sizeof(RAWINPUT) == 48, "Win64 ABI");

static WNDCLASSW cls;
static HWND window;
static MSG msg;
static RAWINPUT buffer[3];

static BOOL reg(HWND target, DWORD flags) {
    RAWINPUTDEVICE rid = {1, 2, flags, target};
    return RegisterRawInputDevices(&rid, 1, sizeof(rid));
}

static BOOL take(UINT id) {
    return PeekMessageW(&msg, window, id, id, PM_REMOVE) && msg.hwnd == window && msg.message == id;
}

static BOOL point(int x, int y) {
    POINT pt;
    return GetCursorPos(&pt) && pt.x == x && pt.y == y;
}

static BOOL mouse(RAWINPUT *r, int x, int y, WORD flags, SHORT delta, DWORD extra) {
    RAWMOUSE *m = &r->data.mouse;
    return r->header.dwType == RIM_TYPEMOUSE && r->header.dwSize == sizeof(*r) &&
           r->header.hDevice != NULL && r->header.wParam == RIM_INPUT && !m->usFlags &&
           m->lLastX == x && m->lLastY == y && !m->ulRawButtons && m->usButtonFlags == flags &&
           (SHORT)m->usButtonData == delta && m->ulExtraInformation == extra;
}

static DWORD WINAPI worker(void *previous) {
    UINT size = 0;
    MSG local;
    CHECK(GetRawInputData(previous, RID_HEADER, NULL, &size, HEADER) == FAIL);
    CHECK(GetLastError() == ERROR_INVALID_HANDLE);
    INPUT packet = {.type = INPUT_MOUSE, .mi = {
        .dx = -7, .dy = 3, .mouseData = (DWORD)-30, .time = 1357,
        .dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_WHEEL, .dwExtraInfo = 0xabcdef0112345678ULL
    }};
    CHECK(SendInput(1, &packet, sizeof(packet)) == 1);
    CHECK(!PeekMessageW(&local, NULL, WM_INPUT, WM_INPUT, PM_REMOVE));
    CHECK(GetRawInputBuffer(NULL, &size, HEADER) == 0 && !size);
    return 0;
}

uint64_t entry(void) {
    cls.hInstance = GetModuleHandleW(NULL);
    cls.lpszClassName = L"RawMouse";
    cls.lpfnWndProc = DefWindowProcW;
    CHECK(RegisterClassW(&cls));
    window = CreateWindowW(cls.lpszClassName, L"", WS_POPUP | WS_VISIBLE, 100, 80, 120, 100,
                           NULL, NULL, cls.hInstance, NULL);
    CHECK(window && GetFocus() == window && SetCursorPos(131, 111) && take(WM_MOUSEMOVE));
    CHECK(reg(NULL, 0));
    mouse_event(MOUSEEVENTF_MOVE, 3, -2, 0, 19);
    CHECK(take(WM_INPUT) && msg.wParam == RIM_INPUT && msg.lParam);
    HRAWINPUT first = (HRAWINPUT)msg.lParam;
    UINT size = 0;
    CHECK(GetRawInputData(first, RID_INPUT, NULL, &size, HEADER) == 0 && size == 48);
    CHECK(GetRawInputData(first, RID_INPUT, buffer, &size, HEADER) == 48 && mouse(buffer, 3, -2, 0, 0, 19));
    CHECK(take(WM_MOUSEMOVE) && msg.lParam == MAKELPARAM(34, 29) && point(134, 109));
    CHECK(!take(WM_INPUT) && !take(WM_MOUSEMOVE));

    HANDLE thread = CreateThread(NULL, 0, worker, first, 0, NULL);
    DWORD code;
    CHECK(thread && MsgWaitForMultipleObjects(0, NULL, FALSE, 1000, QS_RAWINPUT) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(thread, 1000) == WAIT_OBJECT_0 && GetExitCodeThread(thread, &code));
    CHECK(CloseHandle(thread));
    if (code) return code;
    CHECK(PeekMessageW(&msg, window, WM_INPUT, WM_INPUT, PM_NOREMOVE) && msg.time == 1357);
    HRAWINPUT second = (HRAWINPUT)msg.lParam;
    CHECK(second != first && GetRawInputData(first, RID_HEADER, NULL, &size, HEADER) == FAIL);
    CHECK(GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(GetRawInputData(second, RID_HEADER, NULL, &size, HEADER) == 0 && size == HEADER);
    CHECK(GetRawInputData(second, RID_HEADER, buffer, &size, HEADER) == HEADER && buffer->header.dwSize == 48);
    CHECK(take(WM_INPUT) && (HRAWINPUT)msg.lParam == second);
    CHECK(GetRawInputData(second, RID_INPUT, buffer, &size, HEADER) == FAIL && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    size = 48;
    CHECK(GetRawInputData(second, RID_INPUT, buffer, &size, HEADER) == 48);
    CHECK(mouse(buffer, -7, 3, RI_MOUSE_WHEEL, -30, 0x12345678));
    CHECK(take(WM_MOUSEMOVE) && msg.lParam == MAKELPARAM(27, 32) && point(127, 112));
    CHECK(take(WM_MOUSEWHEEL) && GET_WHEEL_DELTA_WPARAM(msg.wParam) == -30 && !take(WM_INPUT));

    RECT clip = {127, 112, 127, 112};
    CHECK(!reg(NULL, RIDEV_INPUTSINK) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(reg(window, RIDEV_INPUTSINK | RIDEV_NOLEGACY) && ClipCursor(&clip) && ShowCursor(FALSE) == -1);
    RAWINPUTDEVICE devices[2];
    size = 2;
    CHECK(GetRegisteredRawInputDevices(devices, &size, sizeof(*devices)) == 1 && size == 1);
    CHECK(devices->hwndTarget == window && devices->dwFlags == (RIDEV_INPUTSINK | RIDEV_NOLEGACY));
    mouse_event(MOUSEEVENTF_MOVE, -15, 6, 0, 21);
    mouse_event(MOUSEEVENTF_MOVE, 11, -8, 0, 22);
    mouse_event(MOUSEEVENTF_HWHEEL, 0, 0, 60, 23);
    CHECK(point(127, 112) && !take(WM_MOUSEMOVE) && !take(WM_MOUSEHWHEEL));
    CHECK(ShowCursor(TRUE) == 0 && ClipCursor(NULL) && reg(NULL, RIDEV_REMOVE));
    CHECK(GetRawInputBuffer(NULL, &size, HEADER) == 0 && size == 48);
    size = 47;
    CHECK(GetRawInputBuffer(buffer, &size, HEADER) == FAIL && GetLastError() == ERROR_INSUFFICIENT_BUFFER && size == 48);
    CHECK(GetRawInputBuffer(buffer, &size, HEADER) == FAIL && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(mouse(buffer, -15, 6, 0, 0, 21));
    size = sizeof(buffer);
    CHECK(GetRawInputBuffer(buffer, &size, HEADER) == 2 && size == sizeof(buffer));
    CHECK(mouse(buffer, 11, -8, 0, 0, 22) && mouse(buffer + 1, 0, 0, RI_MOUSE_HWHEEL, 60, 23));
    CHECK(GetRawInputBuffer(NULL, &size, HEADER) == 0 && size == 0 && !take(WM_INPUT));
    mouse_event(MOUSEEVENTF_MOVE, 1, 2, 0, 24);
    CHECK(take(WM_MOUSEMOVE) && point(128, 114) && !take(WM_INPUT));
    CHECK(DestroyWindow(window) && UnregisterClassW(cls.lpszClassName, cls.hInstance));
    return 0x524d5345;
}
