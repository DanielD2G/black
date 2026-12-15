#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)
#define SUCCESS 0x43575250

static HWND window;
static WNDCLASSW cls;
static MSG msg;
static DWORD owner;

static BOOL at(int x, int y) {
    POINT p, physical;
    return GetCursorPos(&p) && p.x == x && p.y == y &&
           GetPhysicalCursorPos(&physical) && physical.x == x && physical.y == y;
}

static LRESULT CALLBACK proc(HWND w, UINT id, WPARAM wp, LPARAM lp) {
    if (id == WM_MOUSEMOVE && GetCurrentThreadId() == owner && w == window &&
        lp == MAKELPARAM(17, 11) && at(145, 117)) return 123;
    return DefWindowProcW(w, id, wp, lp);
}

static BOOL take(HWND hwnd, UINT id, int x, int y, LPARAM lp) {
    return PeekMessageW(&msg, NULL, id, id, PM_REMOVE) && msg.hwnd == hwnd &&
           msg.message == id && msg.pt.x == x && msg.pt.y == y &&
           msg.lParam == lp && GetMessagePos() == (DWORD)MAKELONG(x, y);
}

static DWORD WINAPI warp(void *param) {
    MSG local;
    RECT clip = {110, 89, 146, 118};
    CHECK(param == window && GetCurrentThreadId() != owner);
    CHECK(SetCursorPos(156, 107) && at(156, 107));
    CHECK(PostMessageW(window, WM_APP, 0, 7));
    CHECK(SetPhysicalCursorPos(168, 129) && at(168, 129));
    CHECK(ClipCursor(&clip) && at(145, 117));
    CHECK(!PeekMessageW(&local, NULL, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE));
    return 0;
}

uint64_t entry(void) {
    owner = GetCurrentThreadId();
    cls.hInstance = GetModuleHandleW(NULL);
    cls.lpszClassName = L"CursorWarp";
    cls.lpfnWndProc = proc;
    CHECK(RegisterClassW(&cls));
    window = CreateWindowW(cls.lpszClassName, L"", WS_POPUP | WS_VISIBLE, 100, 80, 120, 90,
                           NULL, NULL, cls.hInstance, NULL);
    CHECK(window && ClipCursor(NULL));
#ifdef CURSOR_WARP_BENCH
    for (int i = 0; i < 16384; ++i) {
        int x = 120 + (i & 15);
        CHECK(SetCursorPos(x, 113) && at(x, 113));
    }
    return SUCCESS;
#endif
    CHECK(SetCursorPos(117, 91) && take(window, WM_MOUSEMOVE, 117, 91, MAKELPARAM(17, 11)));
    MSG stale = msg;
    HANDLE thread = CreateThread(NULL, 0, warp, window, 0, NULL);
    DWORD code;
    CHECK(thread && MsgWaitForMultipleObjects(0, NULL, FALSE, 1000, QS_MOUSEMOVE) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(thread, 1000) == WAIT_OBJECT_0 && GetExitCodeThread(thread, &code));
    CHECK(CloseHandle(thread));
    if (code) return code;
    CHECK(at(145, 117) && DispatchMessageW(&stale) == 123 && at(145, 117));
    CHECK(take(window, WM_APP, 156, 107, 7) && at(145, 117));
    CHECK(take(window, WM_MOUSEMOVE, 145, 117, MAKELPARAM(45, 37)) && msg.wParam == 0);
    CHECK(SetCursorPos(191, 131) && at(145, 117));
    CHECK(ClipCursor(NULL) && at(145, 117));
    CHECK(!PeekMessageW(&msg, NULL, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE));

    INPUT mouse = {.type = INPUT_MOUSE, .mi = {
        .dx = -3, .dy = 2, .dwFlags = MOUSEEVENTF_MOVE, .time = 12345,
        .dwExtraInfo = 0x123456789abcdef0ULL
    }};
    CHECK(ShowCursor(FALSE) == -1 && SendInput(1, &mouse, sizeof(mouse)) == 1);
    CHECK(take(window, WM_MOUSEMOVE, 142, 119, MAKELPARAM(42, 39)) && msg.time == 12345);
    CHECK((ULONG_PTR)GetMessageExtraInfo() == mouse.mi.dwExtraInfo && at(142, 119));
    RECT inside = {105, 83, 180, 160};
    CHECK(ClipCursor(&inside) && at(142, 119) && ShowCursor(TRUE) == 0);
    mouse_event(MOUSEEVENTF_WHEEL, 0, 0, (DWORD)-30, 37);
    mouse_event(MOUSEEVENTF_HWHEEL, 0, 0, 60, 41);
    mouse_event(MOUSEEVENTF_WHEEL, 0, 0, 0, 42);
    CHECK(take(window, WM_MOUSEWHEEL, 142, 119, MAKELPARAM(142, 119)));
    CHECK(GET_WHEEL_DELTA_WPARAM(msg.wParam) == -30 && GetMessageExtraInfo() == 37);
    CHECK(take(window, WM_MOUSEHWHEEL, 142, 119, MAKELPARAM(142, 119)));
    CHECK(GET_WHEEL_DELTA_WPARAM(msg.wParam) == 60 && GetMessageExtraInfo() == 41);
    CHECK(!PeekMessageW(&msg, NULL, WM_MOUSEFIRST, WM_MOUSELAST, PM_REMOVE));
    CHECK(ClipCursor(NULL));
    TRACKMOUSEEVENT track = {sizeof(track), TME_LEAVE, window, 0};
    CHECK(TrackMouseEvent(&track));
    HWND top = CreateWindowW(cls.lpszClassName, L"", WS_POPUP, 120, 100, 64, 48,
                             NULL, NULL, cls.hInstance, NULL);
    CHECK(top && !ShowWindow(top, SW_SHOWNOACTIVATE));
    CHECK(take(window, WM_MOUSELEAVE, 142, 119, 0));
    CHECK(take(top, WM_MOUSEMOVE, 142, 119, MAKELPARAM(22, 19)));
    CHECK(SetCursorPos(142, 119) && !PeekMessageW(&msg, NULL, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE));
    CHECK(ShowWindow(top, SW_HIDE) && take(window, WM_MOUSEMOVE, 142, 119, MAKELPARAM(42, 39)));
    CHECK(DestroyWindow(top) && DestroyWindow(window));
    CHECK(UnregisterClassW(cls.lpszClassName, cls.hInstance));
    return SUCCESS;
}
