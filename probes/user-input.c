#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)

static const char dbcs[] = { 'a', (char)0x81, (char)0x82, 'b', (char)0x90, 0, 'c' };
static const WCHAR wide[] = {0x42, 0xd83c, 0xdf08, 0};

uint64_t entry(void) {
    const char *bad = (const char *)(uintptr_t)0x33;
    CHECK(!CharPrevA(NULL, bad));
    CHECK(!CharPrevExA(932, NULL, bad, 0));
    HMODULE base = GetModuleHandleW(L"kernelbase.dll");
    CHECK(base);
    union { FARPROC raw; __typeof__(&CharPrevA) call; } prev = {
        .raw = GetProcAddress(base, "CharPrevA")
    };
    union { FARPROC raw; __typeof__(&CharPrevExA) call; } prevEx = {
        .raw = GetProcAddress(base, "CharPrevExA")
    };
    CHECK(prev.raw && !prev.call(NULL, bad));
    CHECK(prevEx.raw && !prevEx.call(932, NULL, bad, 0));
    CHECK(prevEx.call(932, dbcs, dbcs+3, 0) == dbcs+1);
    CHECK(CharPrevA(dbcs, dbcs) == dbcs);
    CHECK(CharPrevA(dbcs, dbcs+6) == dbcs+5);
    CHECK(CharPrevA(dbcs, dbcs+3) == dbcs+2);
    CHECK(CharPrevExA(932, dbcs, dbcs+2, 0) == dbcs+1);
    CHECK(CharPrevExA(932, dbcs, dbcs+3, 0) == dbcs+1);
    CHECK(CharPrevExA(932, dbcs, dbcs+4, 0) == dbcs+3);
    CHECK(CharNextExA(932, dbcs+1, 0) == dbcs+3);
    CHECK(CharNextExA(932, dbcs+4, 0) == dbcs+5);
    CHECK(CharNextA(dbcs+1) == dbcs+2 && CharNextA(dbcs+5) == dbcs+5);
    CHECK(CharPrevW(wide, wide+3) == wide+2 && CharNextW(wide+1) == wide+2);
    CHECK(CharPrevW(wide+1, wide) == wide && CharNextW(wide+3) == wide+3);
    CHECK(!IsDBCSLeadByte(0x81) && IsDBCSLeadByteEx(932, 0x81));
    CHECK(!IsDBCSLeadByteEx(932, 0xa0) && IsDBCSLeadByteEx(950, 0xa0));

    FILTERKEYS filter = {sizeof(filter), FKF_HOTKEYACTIVE, 0, 20, 25, 0};
    FILTERKEYS saved = {sizeof(saved), 0, 0, 0, 0, 0};
    CHECK(SystemParametersInfoW(SPI_SETFILTERKEYS, sizeof(filter), &filter, 0));
    CHECK(SystemParametersInfoA(SPI_GETFILTERKEYS, sizeof(saved), &saved, 0));
    CHECK(saved.dwFlags == filter.dwFlags && saved.iDelayMSec == 20 && saved.iRepeatMSec == 25);
    STICKYKEYS sticky = {sizeof(sticky), SKF_HOTKEYACTIVE};
    CHECK(SystemParametersInfoA(SPI_SETSTICKYKEYS, sizeof(sticky), &sticky, 0));
    sticky.dwFlags = 0;
    sticky.cbSize--;
    CHECK(!SystemParametersInfoA(SPI_SETSTICKYKEYS, sizeof(sticky), &sticky, 0));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER);
    sticky.cbSize++;
    CHECK(SystemParametersInfoW(SPI_GETSTICKYKEYS, sizeof(sticky), &sticky, 0));
    CHECK(sticky.dwFlags == SKF_HOTKEYACTIVE);
    TOGGLEKEYS toggle = {sizeof(toggle), TKF_HOTKEYACTIVE};
    CHECK(!SystemParametersInfoA(SPI_SETTOGGLEKEYS, 1, &toggle, 0));
    CHECK(!SystemParametersInfoW(SPI_GETFILTERKEYS, sizeof(filter), NULL, 0));
    CHECK(SystemParametersInfoA(SPI_SETTOGGLEKEYS, 0, &toggle, 0));
    toggle.dwFlags = 0;
    CHECK(SystemParametersInfoW(SPI_GETTOGGLEKEYS, sizeof(toggle), &toggle, 0));
    CHECK(toggle.dwFlags == TKF_HOTKEYACTIVE);
    return 0x55494e50;
}
