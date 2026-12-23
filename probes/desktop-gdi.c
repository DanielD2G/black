#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
static WORD gamma_table[3][256];

DWORD entry(void) {
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    CHECK(screen && dc);
    HPALETTE pal = GetStockObject(DEFAULT_PALETTE);
    CHECK(pal && GetObjectType(pal) == OBJ_PAL && SelectPalette(dc, pal, FALSE) == pal);
    CHECK(GetCurrentObject(dc, OBJ_PAL) == pal && RealizePalette(dc) == 0 && !SelectPalette(dc, NULL, FALSE));
    CHECK(GetDeviceGammaRamp(screen, gamma_table) && gamma_table[2][255] == 65535);
    gamma_table[1][50] += 1;
    CHECK(SetDeviceGammaRamp(screen, gamma_table));
    gamma_table[1][50] = 0;
    CHECK(GetDeviceGammaRamp(screen, gamma_table) && gamma_table[1][50] == 50*257 + 1);
    CHECK(!GetDeviceGammaRamp(dc, gamma_table));
    DWORD length = 0;
    WCHAR profile[MAX_PATH];
    CHECK(!GetICMProfileW(screen, &length, NULL) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(length && length <= MAX_PATH && GetICMProfileW(screen, &length, profile) && !profile[length-1]);
    BITMAPINFO info = {.bmiHeader = {.biSize = sizeof(BITMAPINFOHEADER), .biWidth = 8,
        .biHeight = -8, .biPlanes = 1, .biBitCount = 32}};
    DWORD *bits = NULL;
    HBITMAP bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    CHECK(bmp && bits);
    HGDIOBJ old = SelectObject(dc, bmp);
    CHECK(old && !DeleteObject(bmp));
    bits[9] = 0x123456;
    CHECK(GetPixel(dc, 1, 1) == RGB(0x12, 0x34, 0x56));
    CHECK(SetPixel(dc, 2, 3, RGB(1, 2, 3)) != CLR_INVALID && bits[26] == 0x010203);
    RECT area = {0,0,8,8};
    CHECK(DrawFrameControl(dc, &area, DFC_BUTTON, DFCS_BUTTONPUSH) && bits[1] != bits[63]);
    SIZE size;
    TEXTMETRICW tm;
    CHECK(GetTextMetricsW(dc, &tm) && tm.tmHeight > 0);
    CHECK(GetTextExtentPoint32A(dc, "abc", 3, &size) && size.cx > 0 && size.cy == tm.tmHeight);
    CHECK(SelectObject(dc, old) == bmp && DeleteObject(bmp));
    CHECK(DeleteDC(dc) && ReleaseDC(NULL, screen));
    typedef struct { UINT handle; LUID luid; UINT sources, precise; } ADAPTER;
    struct { UINT n; ADAPTER *list; } query = {0};
    HMODULE lib = GetModuleHandleW(L"gdi32.dll");
    LONG (WINAPI *enumerate)(void *) = (void *)GetProcAddress(lib, "D3DKMTEnumAdapters2");
    LONG (WINAPI *close_adapter)(void *) = (void *)GetProcAddress(lib, "D3DKMTCloseAdapter");
    LONG (WINAPI *details)(void *) = (void *)GetProcAddress(lib, "D3DKMTQueryAdapterInfo");
    CHECK(enumerate && close_adapter && details && !enumerate(&query) && query.n == 1);
    ADAPTER adapter;
    query.list = &adapter;
    CHECK(!enumerate(&query) && adapter.handle && adapter.sources == 1);
    UINT count = 0;
    struct {UINT handle, type; void *out; UINT bytes;} data = {adapter.handle, 30, &count, 4};
    CHECK(!details(&data) && count == 1 && !close_adapter(&adapter.handle));
    CHECK(details(&data) < 0 && close_adapter(&adapter.handle) < 0);
    LONG (WINAPI *open_adapter)(void *) = (void *)GetProcAddress(lib, "D3DKMTOpenAdapterFromDeviceName");
    struct {const WCHAR *name; UINT handle; LUID luid;} device = {.name = L"\\\\.\\DISPLAY1"};
    CHECK(open_adapter && !open_adapter(&device) && device.luid.LowPart == adapter.luid.LowPart);
    CHECK(!close_adapter(&device.handle));
    return 0x47444935;
}
