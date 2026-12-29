#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

static BOOL same(const WCHAR *s, const WCHAR *t) {
    while (*s && *s == *t) { s++; t++; }
    return *s == *t;
}

static BOOL bytes(const char *s, const char *t) {
    while (*s && *s == *t) { s++; t++; }
    return *s == *t;
}

static volatile unsigned seen;

static BOOL CALLBACK narrow(char *id) {
    seen += bytes(id, "00000409") ? 1 : 100;
    SetLastError(876);
    return FALSE;
}

static BOOL CALLBACK wide(WCHAR *id) {
    LCID value = 0;
    for (; *id; id++) value = value << 4 | (*id <= L'9' ? *id - L'0' : *id - L'a' + 10);
    seen += IsValidLocale(value, LCID_INSTALLED) ? 1 : 1000;
    return TRUE;
}

static BOOL CALLBACK named(WCHAR *name, DWORD flags, LPARAM param) {
    WCHAR buf[16];
    LCID id = LocaleNameToLCID(name, LOCALE_ALLOW_NEUTRAL_NAMES);
    // The invariant name is empty, and those of a language with its country have five letters.
    BOOL neutral = *name && LCIDToLocaleName(id, NULL, 0, LOCALE_ALLOW_NEUTRAL_NAMES) != 6;
    if (!IsValidLocaleName(name) || !IsValidLocale(id, LCID_SUPPORTED) ||
        !LCIDToLocaleName(id, buf, 16, LOCALE_ALLOW_NEUTRAL_NAMES) || !same(name, buf) ||
        flags != (LOCALE_WINDOWS | (neutral ? LOCALE_NEUTRALDATA : LOCALE_SPECIFICDATA))) {
        seen = 1000;
        return FALSE;
    }
    seen += 1;
    return param == 0x123456789LL;
}

uint64_t entry(void) {
    const LCID us = 0x409;
    WCHAR w[96];
    char a[96];
    SYSTEMTIME st = { 2024, 2, 0, 29, 13, 4, 5, 999 };

    if (!IsValidLocale(us, LCID_INSTALLED) || IsValidLocale(LOCALE_USER_DEFAULT, 0) ||
        IsValidLocale(0xffff, 0) || IsValidLocaleName(NULL) || IsValidLocaleName(L"xx-XX")) return 1;
    if (!EnumSystemLocalesA(narrow, 0) || seen != 1 || GetLastError() != 876) return 2;
    seen = 0;
    if (!EnumSystemLocalesW(wide, LCID_SUPPORTED) || seen < 2 || seen > 999) return 3;
    unsigned specific = seen + 1, neutral;
    seen = 0;
    if (!EnumSystemLocalesEx(named, LOCALE_ALL, 1, NULL) || seen != 1) return 5;
    seen = 0;
    if (!EnumSystemLocalesEx(named, LOCALE_NEUTRALDATA, 0x123456789LL, NULL) || !seen || seen >= specific) return 6;
    neutral = seen, seen = 0;
    if (!EnumSystemLocalesEx(named, LOCALE_ALL, 0x123456789LL, NULL) || seen != specific + neutral) return 4;
    if (EnumSystemLocalesEx(named, 0, 0, w) || GetLastError() != ERROR_INVALID_PARAMETER) return 7;

    if (GetDateFormatA(us, 0, &st, NULL, NULL, 0) != 10 ||
        GetDateFormatA(us, 0, &st, NULL, a, 10) != 10 || !bytes(a, "2/29/2024")) return 8;
    if (!GetDateFormatW(us, DATE_LONGDATE, &st, NULL, w, 96) ||
        !same(w, L"Thursday, February 29, 2024")) return 9;
    if (!GetDateFormatEx(L"en-US", 0, &st, L"ddd yyyy-MM-dd 'it''s' \x2603", w, 96, NULL) ||
        !same(w, L"Thu 2024-02-29 it's \x2603")) return 10;
    if (GetDateFormatEx(NULL, 0, &st, NULL, w, 96, L"x") || GetLastError() != ERROR_INVALID_PARAMETER) return 11;
    if (GetTimeFormatA(us, TIME_NOSECONDS, &st, NULL, a, 96) != 8 || !bytes(a, "1:04 PM")) return 12;
    if (!GetTimeFormatW(us, TIME_NOMINUTESORSECONDS | TIME_FORCE24HOURFORMAT, &st, NULL, w, 96) ||
        !same(w, L"13 PM")) return 13;
    if (!GetTimeFormatEx(L"", 0, &st, NULL, w, 96) || !same(w, L"13:04:05")) return 14;
    w[4] = '!';
    if (GetTimeFormatEx(NULL, 0, &st, L"HH:mm", w, 4) || GetLastError() != ERROR_INSUFFICIENT_BUFFER ||
        w[4] != '!' || !same(w, L"13:")) return 15;
    st.wYear = 2023;
    if (GetDateFormatA(us, 0, &st, NULL, a, 96) || GetLastError() != ERROR_INVALID_PARAMETER) return 16;
    if (!GetTimeFormatA(us, 0, &st, "h 'o''clock' t", a, 96) || !bytes(a, "1 o'clock P")) return 17;
    if (CompareStringA(us, NORM_IGNORECASE, "\x9c\xe9", -1, "\x8c\xc9!", 2) != CSTR_EQUAL ||
        CompareStringA(us, 0, "a\0b", 3, "a", -1) != CSTR_GREATER_THAN) return 18;
    if (!GetLocaleInfoEx(L"en", LOCALE_SNAME, w, 96) || !same(w, L"en") ||
        !GetLocaleInfoW(us, LOCALE_SDAYNAME1, w, 96) || !same(w, L"Monday") ||
        !GetLocaleInfoA(us, LOCALE_STIMEFORMAT, a, 96) || !bytes(a, "h:mm:ss tt")) return 19;
    if (GetDateFormatA(us, 0, &st, NULL, a, -1) || GetLastError() != ERROR_INVALID_PARAMETER) return 20;
    st.wYear = 2024;
    if (GetDateFormatA(us, 0, &st, "'\x80' yyyy", a, 7) != 7 || !bytes(a, "\x80 2024")) return 21;
    return 0x4e4c5331;
}
