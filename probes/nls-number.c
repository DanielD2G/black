#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#include <stddef.h>

_Static_assert(sizeof(NUMBERFMTW) == 40 && offsetof(NUMBERFMTW, NegativeOrder) == 32, "NUMBERFMTW");
_Static_assert(sizeof(CURRENCYFMTA) == 48 && offsetof(CURRENCYFMTA, lpCurrencySymbol) == 40, "CURRENCYFMTA");

static BOOL same(const WCHAR *s, const WCHAR *t) {
    while (*s && *s == *t) { ++s; ++t; }
    return *s == *t;
}

static BOOL bytes(const char *s, const char *t) {
    while (*s && *s == *t) { ++s; ++t; }
    return *s == *t;
}

uint64_t entry(void) {
    char a[128];
    WCHAR w[128];
    const LCID us = 0x409;
    NUMBERFMTA na = { 2, 1, 32, ",", ".", 4 };
    NUMBERFMTW nw = { 0, 1, 310, L".", L"::", 0 };
    CURRENCYFMTA ca = { 2, 0, 3, ".", ",", 8, 2, "\x80" };
    CURRENCYFMTW cw = { 3, 1, 0, L",", L"", 14, 3, L"\x20AC" };

    SetLastError(952);
    if (GetNumberFormatA(us, 0, "-00012345.675", NULL, NULL, 0) != 11 || GetLastError() != 952) return 1;
    a[11] = '!';
    if (GetNumberFormatA(us, 0, "-00012345.675", NULL, a, 11) != 11 ||
        !bytes(a, "-12,345.68") || a[11] != '!' || GetLastError() != 952) return 2;
    if (!GetCurrencyFormatW(us, LOCALE_NOUSEROVERRIDE, L"-1234567.005", NULL, w, 128) ||
        !same(w, L"($1,234,567.01)")) return 3;
    if (!GetNumberFormatEx(L"en-US", 0, L"9007199254740993.995", NULL, w, 128) ||
        !same(w, L"9,007,199,254,740,994.00")) return 4;
    if (!GetCurrencyFormatEx(LOCALE_NAME_INVARIANT, 0, L"-.4449", NULL, w, 128) ||
        !same(w, L"(\x00a4" L"0.44)")) return 5;

    if (!GetNumberFormatA(us, 0, "-123456789.999", &na, a, 128) ||
        !bytes(a, "12.34.56.790,00 -")) return 6;
    if (!GetNumberFormatW(us, 0, L"-1234567890.5", &nw, w, 128) ||
        !same(w, L"(123456::7::891)")) return 7;
    if (!GetCurrencyFormatA(us, 0, "-.005", &ca, a, 128) ||
        !bytes(a, "-.01 \x80")) return 8;
    if (!GetCurrencyFormatW(us, 0, L"-.9995", &cw, w, 128) ||
        !same(w, L"(\x20ac 1,000)")) return 9;
    if (!GetCurrencyFormatEx(NULL, 0, L"1.2", &cw, w, 128) ||
        !same(w, L"1,200 \x20ac")) return 10;
    nw.Grouping = 203;
    nw.lpThousandSep = L",";
    if (!GetNumberFormatEx(L"en", 0, L"123456789", &nw, w, 128) ||
        !same(w, L"1,234,567,,89")) return 11;

    w[4] = '!';
    if (GetNumberFormatW(us, 0, L"123.4", NULL, w, 4) || GetLastError() != ERROR_INSUFFICIENT_BUFFER ||
        !same(w, L"123") || w[4] != '!') return 12;
    a[3] = '!';
    if (GetCurrencyFormatA(us, 0, "123.4", NULL, a, 3) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER || a[3] != '!') return 13;
    if (GetCurrencyFormatEx(L"en-US", LOCALE_NOUSEROVERRIDE, L"1", &cw, NULL, 0) ||
        GetLastError() != ERROR_INVALID_FLAGS) return 14;
    if (GetNumberFormatA(us, 0, "1e3", NULL, a, 128) || GetLastError() != ERROR_INVALID_PARAMETER) return 15;
    if (GetNumberFormatEx(L"unknown", 0, L"12.34", NULL, NULL, 0) ||
        GetLastError() != ERROR_INVALID_PARAMETER) return 16;
    ca.lpCurrencySymbol = NULL;
    if (GetCurrencyFormatA(us, 0, "123", &ca, NULL, 0) || GetLastError() != ERROR_INVALID_PARAMETER) return 17;
    return 0x4e554d31;
}
