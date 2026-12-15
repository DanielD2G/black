#include <stdint.h>
#include <stddef.h>

struct tm { int sec, min, hour, day, month, year, weekday, yearday, dst; };
__declspec(dllimport) int _gmtime64_s(struct tm *, const int64_t *);
__declspec(dllimport) size_t strftime(char *, size_t, const char *, const struct tm *);
__declspec(dllimport) size_t wcsftime(wchar_t *, size_t, const wchar_t *, const struct tm *);
__declspec(dllimport) int *_errno(void);

uint64_t entry(void) {
    const int64_t epoch = 951782400;
    struct tm t;
    if (_gmtime64_s(&t, &epoch)) return 1;
    int *error = _errno();
    *error = 9;
    char dest[16];
    const char expected[] = "29 Feb 2000";
    dest[sizeof(expected)] = '!';
    if (strftime(dest, sizeof(expected), "%d %h %Y", &t) != sizeof(expected)-1 ||
        dest[sizeof(expected)] != '!' || *error != 9) return 2;
    for (size_t i = 0; i < sizeof(expected); ++i)
        if (dest[i] != expected[i]) return 3;
    wchar_t wide[32];
    const wchar_t stamp[] = L"\x2603 2000-02-29 00:00:00";
    const size_t count = sizeof(stamp) / sizeof(stamp[0]);
    wide[count] = L'!';
    if (wcsftime(wide, count, L"\x2603 %F %T", &t) != count-1 || wide[count] != L'!') return 4;
    for (size_t i = 0; i < count; ++i)
        if (wide[i] != stamp[i]) return 5;
    wide[count-1] = L'!';
    if (wcsftime(wide, count-1, L"\x2603 %F %T", &t) || wide[count-1] != L'!' || wide[0]) return 6;
    if (strftime(dest, sizeof(dest), "%?", &t) || *error != 22 || dest[0]) return 7;
    return 0x53544654;
}
