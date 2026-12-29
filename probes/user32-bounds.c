#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwmapi.h>
#include <stdint.h>

#define CHECK(condition) do { if (!(condition)) return __LINE__; } while (0)

static WNDCLASSW cls;
static int client_width, client_height;

static LRESULT CALLBACK window_proc(HWND window, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_SIZE) {
        client_width = LOWORD(lp);
        client_height = HIWORD(lp);
    }
    return DefWindowProcW(window, msg, wp, lp);
}

static BOOL bounds(RECT rect, int x, int y, int w, int h) {
    return rect.left == x && rect.top == y && rect.right == x + w && rect.bottom == y + h;
}

static BOOL geometry(HWND window, int x, int y, int w, int h) {
    RECT rect;
    POINT point = {w - 1, h - 1};
    return client_width == w && client_height == h &&
           GetWindowRect(window, &rect) && bounds(rect, x, y, w, h) &&
           GetClientRect(window, &rect) && bounds(rect, 0, 0, w, h) &&
           DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &rect, sizeof(rect)) == S_OK &&
           bounds(rect, x, y, w, h) && ClientToScreen(window, &point) &&
           point.x == x + w - 1 && point.y == y + h - 1 &&
           ScreenToClient(window, &point) && point.x == w - 1 && point.y == h - 1;
}

static BOOL cursor(HCURSOR handle, DWORD flags, int x, int y) {
    CURSORINFO info = {.cbSize = sizeof(info)};
    POINT point;
    return GetCursorInfo(&info) && info.hCursor == handle && info.flags == flags &&
           info.ptScreenPos.x == x && info.ptScreenPos.y == y &&
           GetCursorPos(&point) && point.x == x && point.y == y;
}

uint64_t entry(void) {
    HKL us = GetKeyboardLayout(0);
    CHECK((UINT_PTR)us == 0x04090409);
    for (UINT mode = MAPVK_VSC_TO_VK; mode <= MAPVK_VSC_TO_VK_EX; mode += 2) {
        for (UINT scan = 0x7e; scan <= 0x7f; ++scan) {
            UINT vk = scan == 0x7e ? 0xc2 : 0;
            CHECK(MapVirtualKeyA(scan, mode) == vk && MapVirtualKeyW(scan, mode) == vk);
            CHECK(MapVirtualKeyExA(scan, mode, us) == vk && MapVirtualKeyExW(scan, mode, us) == vk);
        }
    }
    int width = GetSystemMetrics(SM_CXSCREEN), height = GetSystemMetrics(SM_CYSCREEN);
    CHECK(width > 256 && height > 192);
    cls.lpfnWndProc = window_proc;
    cls.lpszClassName = L"Bounds";
    cls.hInstance = GetModuleHandleW(NULL);
    cls.hCursor = LoadCursorW(NULL, MAKEINTRESOURCEW(32512));
    CHECK(cls.hCursor && RegisterClassW(&cls));
    HWND window = CreateWindowW(cls.lpszClassName, L"", WS_POPUP, 0, 0, width, height,
                                NULL, NULL, cls.hInstance, NULL);
    CHECK(window != NULL);
    ShowWindow(window, SW_SHOW);
    CHECK(GetForegroundWindow() == window && geometry(window, 0, 0, width, height));
    SetCursor(cls.hCursor);
    CHECK(ClipCursor(NULL) && SetCursorPos(0, 0) && cursor(cls.hCursor, CURSOR_SHOWING, 0, 0));
    CHECK(ShowCursor(FALSE) == -1 && ShowCursor(FALSE) == -2);
    CHECK(SetCursorPos(width - 1, height - 1) && cursor(cls.hCursor, 0, width - 1, height - 1));
    CHECK(ShowCursor(TRUE) == -1);
    RECT clip = {100, 75, 111, 82};
    CHECK(ClipCursor(&clip) && cursor(cls.hCursor, 0, 110, 81));
    CHECK(SetCursorPos(0, 0) && cursor(cls.hCursor, 0, 100, 75));
    CHECK(ShowCursor(TRUE) == 0 && SetCursorPos(width, height));
    CHECK(cursor(cls.hCursor, CURSOR_SHOWING, 110, 81));
    CHECK(ShowCursor(FALSE) == -1 && ClipCursor(NULL));
    CHECK(SetCursorPos(0, height - 1) && cursor(cls.hCursor, 0, 0, height - 1));
    CHECK(ShowCursor(TRUE) == 0);

    int origins[][2] = {{-53, 17}, {31, -63}, {width - 27, 41}, {57, height - 37}};
    for (unsigned i = 0; i < 4; ++i) {
        int x = origins[i][0], y = origins[i][1];
        CHECK(MoveWindow(window, x, y, 120, 96, FALSE));
        CHECK(geometry(window, x, y, 120, 96));
        CHECK(SetWindowPos(window, NULL, 0, 0, 191, 127, SWP_NOZORDER | SWP_NOMOVE));
        CHECK(geometry(window, x, y, 191, 127));
    }
    CHECK(MoveWindow(window, 0, 0, width, height, FALSE) && ShowCursor(FALSE) == -1);
    RECT actual;
    CHECK(GetClipCursor(&actual) && bounds(actual, 0, 0, width, height));
    RECT edge = {-17, height - 6, 19, height + 8};
    CHECK(ClipCursor(&edge) && GetClipCursor(&actual) && bounds(actual, 0, height - 6, 19, 6));
    RECT pin = {59, 47, 59, 47};
    CHECK(ClipCursor(&pin) && SetCursorPos(0, 0) && cursor(cls.hCursor, 0, 59, 47));
    CHECK(GetClipCursor(&actual) && bounds(actual, 59, 47, 0, 0));
    RECT invalid = {59, 47, 58, 47};
    SetLastError(0);
    CHECK(!ClipCursor(&invalid) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(GetClipCursor(&actual) && bounds(actual, 59, 47, 0, 0));
    CHECK(ShowCursor(TRUE) == 0 && SetCursorPos(width, height) && cursor(cls.hCursor, CURSOR_SHOWING, 59, 47));
    CHECK(ClipCursor(NULL) && GetClipCursor(&actual) && bounds(actual, 0, 0, width, height));
    CHECK(DestroyWindow(window) && UnregisterClassW(cls.lpszClassName, cls.hInstance));
    return 0x55334244;
}
