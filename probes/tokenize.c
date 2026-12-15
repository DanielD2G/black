#include <stdint.h>
#include <stddef.h>

__declspec(dllimport) wchar_t *ucrt_tokens(wchar_t *, const wchar_t *, wchar_t **) __asm__("wcstok");
__declspec(dllimport) wchar_t *wcstok_s(wchar_t *, const wchar_t *, wchar_t **);
__declspec(dllimport) char *strtok_s(char *, const char *, char **);
__declspec(dllimport) char *strtok(char *, const char *);

uint64_t entry(void) {
    wchar_t a[] = L"\u03c0\u03c0abc\u03c0def", b[] = L"a.b", *next = NULL;
    char c[] = "alpha,beta:delta", d[] = "1/2", *ctx = NULL;
    if (ucrt_tokens(a, L":\u03c0", &next) != a + 2 || next != a + 6 || a[5] != 0)
        return 1;
    if (wcstok_s(b, L".", NULL) != NULL || b[1] != '.')
        return 2;
    if (ucrt_tokens(b, L".", NULL) != b || ucrt_tokens(NULL, L".", NULL) != b + 2)
        return 3;
    if (wcstok_s(NULL, L"0123456789\u03c0", &next) != a + 6 || next != a + 9 ||
        wcstok_s(NULL, L"", &next) != NULL)
        return 4;
    if (strtok(c, ",") != c || strtok_s(d, "/", &ctx) != d || ctx != d + 2 ||
        strtok(NULL, ":") != c + 6 || strtok_s(NULL, "", &ctx) != d + 2 ||
        strtok(NULL, "0123456789") != c + 11 || strtok(NULL, ",") != NULL)
        return 5;
    return 0x544f4b4e;
}
