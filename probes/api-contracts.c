#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <mmsystem.h>
#include <shlwapi.h>
#include <xinput.h>
#include <stdint.h>

static FARPROC resolve(LPCWSTR contract, LPCWSTR host, LPCSTR symbol) {
    HMODULE module = LoadLibraryW(contract);
    if (!module || module != GetModuleHandleW(host)) return NULL;
    return GetProcAddress(module, symbol);
}

#define BIND(fn, contract, host) \
    union { FARPROC raw; __typeof__(&fn) call; } fn##Proc = { \
        .raw = resolve(L##contract, L##host, #fn) \
    }; \
    if (!fn##Proc.raw) return __LINE__

uint64_t entry(void) {
    if (LoadLibraryW(L"ext-ms-win-gdi-draw-l1-1-9.dll") || GetLastError() != ERROR_MOD_NOT_FOUND)
        return 1;
    if (LoadLibraryW(L"api-ms-win-mm-joystick-l1-1-0")) return 2;

    BIND(MulDiv, "API-MS-WIN-CORE-LARGEINTEGER-L1-1-0", "kernelbase.dll");
    BIND(timeGetDevCaps, "api-ms-win-mm-time-l1-1-0.dll", "winmm.dll");
    TIMECAPS caps;
    if (MulDivProc.call(39, 7, 2) != 137 || timeGetDevCapsProc.call(&caps, sizeof(caps)) ||
        caps.wPeriodMin != 1 || caps.wPeriodMax != 1000) return 3;

    BIND(PathRemoveFileSpecW, "api-ms-win-core-shlwapi-legacy-l1-1-0.dll", "shlwapi.dll");
    WCHAR path[] = L"C:\\data\\file.bin";
    if (!PathRemoveFileSpecWProc.call(path) || path[6] != L'a' || path[7]) return 4;

    BIND(GetDesktopWindow, "ext-ms-win-ntuser-window-l1-1-4", "user32.dll");
    BIND(GetClientRect, "api-ms-win-ntuser-ie-window-l1-1-0.dll", "user32.dll");
    BIND(PtInRect, "ext-ms-win-ntuser-rectangle-ext-l1-1-0.dll", "user32.dll");
    BIND(GetSystemMetrics, "api-ms-win-ntuser-sysparams-l1-1-0", "user32.dll");
    HWND desktop = GetDesktopWindowProc.call();
    RECT bounds;
    if (!desktop || !GetClientRectProc.call(desktop, &bounds) ||
        bounds.right != GetSystemMetricsProc.call(SM_CXSCREEN) ||
        !PtInRectProc.call(&bounds, (POINT){1, 1}) ||
        PtInRectProc.call(&bounds, (POINT){bounds.right, 1})) return 5;

    BIND(GetDC, "api-ms-win-ntuser-dc-access-l1-1-0", "user32.dll");
    BIND(GetDeviceCaps, "ext-ms-win-gdi-devcaps-l1-1-0.dll", "gdi32.dll");
    BIND(ReleaseDC, "ext-ms-win-rtcore-ntuser-dc-access-l1-1-0", "user32.dll");
    HDC dc = GetDCProc.call(desktop);
    if (!dc || GetDeviceCapsProc.call(dc, HORZRES) != bounds.right ||
        !ReleaseDCProc.call(desktop, dc)) return 6;

    BIND(CreateRectRgn, "ext-ms-win-gdi-rgn-l1-1-0", "gdi32.dll");
    BIND(GetRgnBox, "ext-ms-win-rtcore-gdi-rgn-l1-1-0", "gdi32.dll");
    BIND(DeleteObject, "ext-ms-win-rtcore-gdi-object-l1-1-0.dll", "gdi32.dll");
    HRGN region = CreateRectRgnProc.call(1, 2, 7, 9);
    if (!region || GetRgnBoxProc.call(region, &bounds) != SIMPLEREGION ||
        bounds.left != 1 || bounds.top != 2 || bounds.right != 7 || bounds.bottom != 9 ||
        !DeleteObjectProc.call(region)) return 7;

    BIND(RegisterWindowMessageW, "ext-ms-win-ntuser-message-l1-1-1", "user32.dll");
    BIND(RegisterWindowMessageA, "ext-ms-win-rtcore-ntuser-message-ansi-l1-1-0", "user32.dll");
    UINT msg = RegisterWindowMessageWProc.call(L"Black.Contracts");
    if (msg < 0xc000 || RegisterWindowMessageAProc.call("Black.Contracts") != msg) return 8;
    BIND(XInputGetState, "ext-ms-win-gaming-xinput-l1-1-0", "xinput1_4.dll");
    XINPUT_STATE state;
    DWORD status = XInputGetStateProc.call(0, &state);
    if (status != ERROR_SUCCESS && status != ERROR_DEVICE_NOT_CONNECTED) return 9;
    if (resolve(L"ext-ms-win-gaming-xinput-l1-1-0", L"xinput1_4.dll", "XInputMissing")) return 10;
    return 0x41504943;
}
