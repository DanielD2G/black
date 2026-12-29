#include <windows.h>
#include <stdint.h>
#include <stdarg.h>

static int format_a(char *out, const char *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int n = wvsprintfA(out, fmt, args);
    va_end(args);
    return n;
}

static int format_w(WCHAR *out, const WCHAR *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int n = wvsprintfW(out, fmt, args);
    va_end(args);
    return n;
}

#define MATCH(buf, text, count) do { \
    if ((count) != (int)(sizeof(text) / sizeof(*(buf)) - 1)) return __LINE__; \
    for (unsigned i = 0; i < sizeof(text) / sizeof(*(buf)); i++) \
        if ((buf)[i] != (text)[i]) return __LINE__; \
} while (0)

uint64_t entry(void) {
    static WCHAR w[1025];
    static char a[1025];
    MATCH(w, L"[abc  ]:-0017:FEEDBEEF:1234567890123456:%:\u20ac",
          wsprintfW(w, L"[%-5.3s]:%05d:%X:%I64u:%%:%S", L"abcdef", -17, 0xfeedbeefU,
                    1234567890123456ULL, "\x80"));
    MATCH(a, "#7/0000000000001234/\x80/Z",
          wsprintfA(a, "#%u/%p/%S/%c", 7U, (void *)0x1234, L"\u20ac", 'Z'));
    MATCH(w, L"one|two|003a|4294967295",
          format_w(w, L"%hs|%s|%04x|%u", "one", L"two", 58, 0xffffffffU));
    MATCH(a, "three/-9223372036854775808/0",
          format_a(a, "%ls/%I64d/%d", L"three", INT64_MIN, 0));
    w[1024] = 123;
    if (wsprintfW(w, L"%1024u", 1) != 1024 || w[1023] || w[1024] != 123)
        return 55;
    return 0x57535052;
}
