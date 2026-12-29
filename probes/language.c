// A player with the device in the Spanish of Mexico, see BLACK_LANGUAGE in probe-suite.py.
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <locale.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static BOOL same(const WCHAR *s, const WCHAR *t) {
    while (*s && *s == *t) { s++; t++; }
    return *s == *t;
}

static BOOL bytes(const char *s, const char *t) {
    while (*s && *s == *t) { s++; t++; }
    return *s == *t;
}

uint64_t entry(void) {
    const LCID mexico = 0x080a;
    WCHAR w[96];
    char a[96];
    ULONG count = 0, size = 96;
    SYSTEMTIME st = {2024, 2, 0, 29, 13, 4, 5, 0};

    CHECK(GetUserDefaultLCID() == mexico && GetSystemDefaultLCID() == mexico && GetThreadLocale() == mexico);
    CHECK(GetUserDefaultLangID() == mexico && GetSystemDefaultLangID() == mexico);
    CHECK(GetUserDefaultUILanguage() == mexico && GetSystemDefaultUILanguage() == mexico);
    CHECK(GetUserDefaultLocaleName(w, 96) == 6 && same(w, L"es-MX"));
    CHECK(GetSystemDefaultLocaleName(w, 6) == 6 && !GetSystemDefaultLocaleName(w, 5));
    CHECK(GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &count, w, &size) && count == 1 && size == 7 && same(w, L"es-MX"));
    size = 96;
    CHECK(GetUserPreferredUILanguages(MUI_LANGUAGE_ID, &count, w, &size) && same(w, L"080A"));

    CHECK(LocaleNameToLCID(NULL, 0) == mexico && LocaleNameToLCID(L"es-mx", 0) == mexico);
    CHECK(LocaleNameToLCID(L"es", 0) == 0x0c0a && LocaleNameToLCID(L"es", LOCALE_ALLOW_NEUTRAL_NAMES) == 0x0a);
    CHECK(LCIDToLocaleName(LOCALE_USER_DEFAULT, w, 96, 0) == 6 && same(w, L"es-MX"));
    CHECK(LCIDToLocaleName(0x0411, w, 96, 0) == 6 && same(w, L"ja-JP"));

    CHECK(GetLocaleInfoA(LOCALE_USER_DEFAULT, LOCALE_SISO639LANGNAME, a, 96) == 3 && bytes(a, "es"));
    CHECK(GetLocaleInfoA(LOCALE_USER_DEFAULT, LOCALE_SISO3166CTRYNAME, a, 96) == 3 && bytes(a, "MX"));
    CHECK(GetLocaleInfoA(LOCALE_USER_DEFAULT, LOCALE_SNATIVECTRYNAME, a, 96) && bytes(a, "M\xe9xico"));
    CHECK(GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SDAYNAME3, w, 96) && same(w, L"mi\u00e9rcoles"));
    CHECK(GetLocaleInfoW(0x0419, LOCALE_SMONTHNAME2, w, 96) && same(w, L"\u0444\u0435\u0432\u0440\u0430\u043b\u044c"));
    // The language of the player leaves the others as they are.
    CHECK(GetLocaleInfoW(0x0409, LOCALE_SDAYNAME3, w, 96) && same(w, L"Wednesday"));

    CHECK(GetDateFormatW(LOCALE_USER_DEFAULT, 0, &st, NULL, w, 96) && same(w, L"29/02/2024"));
    CHECK(GetDateFormatW(LOCALE_USER_DEFAULT, DATE_LONGDATE, &st, NULL, w, 96) && same(w, L"jueves, 29 de febrero de 2024"));
    CHECK(GetDateFormatEx(L"pl-PL", 0, &st, L"d MMMM, MMMM", w, 96, NULL) && same(w, L"29 lutego, lutego"));
    CHECK(GetDateFormatEx(L"pl-PL", 0, &st, L"MMMM 'd' yyyy", w, 96, NULL) && same(w, L"luty d 2024"));
    CHECK(GetTimeFormatW(LOCALE_USER_DEFAULT, 0, &st, NULL, w, 96) && same(w, L"01:04:05 p.\u00a0m."));
    CHECK(GetNumberFormatW(LOCALE_USER_DEFAULT, 0, L"1234.5", NULL, w, 96) && same(w, L"1,234.50"));
    CHECK(GetNumberFormatEx(L"es-ES", 0, L"1234.5", NULL, w, 96) && same(w, L"1.234,50"));
    CHECK(GetCurrencyFormatEx(L"de-DE", 0, L"-1234.5", NULL, w, 96) && same(w, L"-1.234,50 \u20ac"));
    CHECK(GetCurrencyFormatEx(L"ja-JP", 0, L"1234.5", NULL, w, 96) && same(w, L"\u00a51,235"));
    CHECK(GetGeoInfoA(GetUserGeoID(GEOCLASS_NATION), GEO_ISO2, a, 96, 0) == 3 && bytes(a, "MX"));

    CHECK(GetGeoInfoW(GetUserGeoID(GEOCLASS_NATION), GEO_ISO2, w, 3, 0) == 3 && same(w, L"MX"));
    CHECK(!GetGeoInfoW(166, GEO_ISO2, w, 2, 0) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(GetGeoInfoW(166, GEO_ISO3, NULL, 0, 0) == 4);

    // The C library keeps its own locale: numbers in files must not change with the player.
    CHECK(bytes(setlocale(LC_ALL, NULL), "C") && bytes(localeconv()->decimal_point, "."));
    CHECK(snprintf(a, 96, "%.2f", 1234.5) == 7 && bytes(a, "1234.50"));
    CHECK(setlocale(LC_ALL, "") && snprintf(a, 96, "%.2f", 0.5) == 4 && bytes(a, "0.50"));
    return 0x4c414e47;
}
