#include <windows.h>
#include <stdint.h>

#define TEST(expr) do { if (!(expr)) return __LINE__; } while (0)

static HGLOBAL block(const BYTE *data, UINT size) {
    HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, size);
    BYTE *p = GlobalLock(h);
    if (!p) return NULL;
    for (UINT i = 0; i < size; ++i) p[i] = data[i];
    GlobalUnlock(h);
    return h;
}

static int matches(UINT id, const BYTE *data, UINT size) {
    HGLOBAL h = GetClipboardData(id);
    if (!h || h != GetClipboardData(id) || GlobalSize(h) < size) return 0;
    const BYTE *p = GlobalLock(h);
    if (!p) return 0;
    UINT i = 0;
    while (i < size && p[i] == data[i]) ++i;
    GlobalUnlock(h);
    return i == size;
}

uint64_t entry(void) {
    const BYTE ansi[] = {'x', 0xe9, 0}, oem[] = {'x', 0x82, 0};
    const BYTE wide[] = {'x', 0, 0xe9, 0, 0, 0}, locale[] = {9, 4, 0, 0};
    const BYTE bin[] = {1, 2, 0, 4};
    UINT choices[] = {CF_BITMAP, CF_UNICODETEXT, CF_TEXT};
    HWND w = GetDesktopWindow();
    TEST(!CloseClipboard() && GetLastError() == ERROR_CLIPBOARD_NOT_OPEN);
    TEST(!EmptyClipboard() && GetLastError() == ERROR_CLIPBOARD_NOT_OPEN);
    TEST(!OpenClipboard((HWND)(UINT_PTR)0x777777) && GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
    TEST(OpenClipboard(NULL) && EmptyClipboard());
    TEST(!OpenClipboard(w) && GetLastError() == ERROR_ACCESS_DENIED);
    TEST(!CountClipboardFormats() && !GetPriorityClipboardFormat(choices, 3));
    HGLOBAL h = block(ansi, sizeof(ansi));
    TEST(h && SetClipboardData(CF_TEXT, h) == h);
    TEST(CountClipboardFormats() == 1 && CloseClipboard());
    DWORD seq = GetClipboardSequenceNumber();
    TEST(CountClipboardFormats() == 4 && IsClipboardFormatAvailable(CF_UNICODETEXT));
    TEST(!GetClipboardData(CF_TEXT) && GetLastError() == ERROR_CLIPBOARD_NOT_OPEN);
    TEST(OpenClipboard(w) && GetOpenClipboardWindow() == w);
    TEST(EnumClipboardFormats(0) == CF_TEXT && EnumClipboardFormats(CF_TEXT) == CF_LOCALE);
    TEST(EnumClipboardFormats(CF_LOCALE) == CF_OEMTEXT && EnumClipboardFormats(CF_OEMTEXT) == CF_UNICODETEXT);
    TEST(!EnumClipboardFormats(CF_UNICODETEXT) && !GetLastError());
    TEST(GetPriorityClipboardFormat(choices, 3) == CF_UNICODETEXT);
    TEST(GetPriorityClipboardFormat(choices, 1) == -1);
    TEST(matches(CF_TEXT, ansi, sizeof(ansi)) && matches(CF_UNICODETEXT, wide, sizeof(wide)));
    TEST(matches(CF_LOCALE, locale, sizeof(locale)) && matches(CF_OEMTEXT, oem, sizeof(oem)));
    TEST(CloseClipboard() && GetClipboardSequenceNumber() == seq);
    TEST(OpenClipboard(w) && EmptyClipboard() && GetClipboardOwner() == w);
    TEST(GetClipboardSequenceNumber() != seq && !GlobalSize(h));
    TEST(!SetClipboardData(CF_TEXT, h) && GetLastError() == ERROR_INVALID_HANDLE);
    TEST(!SetClipboardData(CF_TEXT, NULL) && GetLastError() == ERROR_NOT_SUPPORTED);
    h = block(bin, 1);
    TEST(h && !SetClipboardData(CF_UNICODETEXT, h) && GetLastError() == ERROR_INVALID_PARAMETER);
    TEST(!SetClipboardData(CF_BITMAP, h) && !GlobalFree(h));
    h = block(wide, sizeof(wide));
    TEST(h && SetClipboardData(CF_UNICODETEXT, h) == h);
    TEST(GlobalFree(h) == h && GetLastError() == ERROR_ACCESS_DENIED);
    TEST(!GlobalReAlloc(h, 64, GMEM_MOVEABLE) && GetLastError() == ERROR_ACCESS_DENIED);
    UINT msg = RegisterWindowMessageA("Black.msg");
    TEST(msg >= 0xc000 && RegisterClipboardFormatW(L"BLACK.MSG") == msg);
    TEST(RegisterClipboardFormatA("#123") == 123 && !RegisterClipboardFormatW(L"#0"));
    UINT f = RegisterClipboardFormatA("Black.bin");
    TEST(f >= 0xc000 && RegisterClipboardFormatW(L"BLACK.BIN") == f);
    TEST(f != msg && RegisterWindowMessageW(L"Black.bin") == f);
    CHAR name[10];
    WCHAR title[12];
    TEST(!GetClipboardFormatNameA(f, name, 4) && GetLastError() == ERROR_MORE_DATA);
    TEST(name[0] == 'B' && name[2] == 'a' && !name[3]);
    TEST(GetClipboardFormatNameA(f, name, 10) == 9 && name[8] == 'n' && !name[9]);
    TEST(GetClipboardFormatNameW(f, title, 12) == 9 && title[8] == 'n' && !title[9]);
    TEST(!SetClipboardData(f, h) && GetLastError() == ERROR_INVALID_HANDLE);
    h = block(bin, sizeof(bin));
    TEST(h && SetClipboardData(f, h) == h && CloseClipboard());
    TEST(OpenClipboard(NULL) && matches(f, bin, sizeof(bin)));
    TEST(matches(CF_TEXT, ansi, sizeof(ansi)) && matches(CF_OEMTEXT, oem, sizeof(oem)));
    TEST(EmptyClipboard() && CloseClipboard() && !CountClipboardFormats());
    return 0x617502;
}
