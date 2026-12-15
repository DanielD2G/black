#include <stdint.h>
#define IMPORT(f) __declspec(dllimport) int f(int)
IMPORT(_o_isalnum); IMPORT(_o_isalpha); IMPORT(_o_isblank); IMPORT(_o_iscntrl);
IMPORT(_o_isdigit); IMPORT(_o_isgraph); IMPORT(_o_islower); IMPORT(_o_isprint);
IMPORT(_o_ispunct); IMPORT(_o_isspace); IMPORT(_o_isupper); IMPORT(_o_isxdigit);
IMPORT(_o__tolower); IMPORT(_o__toupper); IMPORT(_o_tolower); IMPORT(_o_toupper);
__declspec(dllimport) int _o__isctype(int, int);
__declspec(dllimport) const uint16_t *_o___pctype_func(void);
__declspec(dllimport) int _o__stricmp(const char *, const char *);
__declspec(dllimport) int _o__strnicmp(const char *, const char *, uint64_t);
__declspec(dllimport) int _o_strcoll(const char *, const char *);
__declspec(dllimport) char *strchr(const char *, int);
__declspec(dllimport) char *strrchr(const char *, int);
__declspec(dllimport) char *strstr(const char *, const char *);

uint64_t entry(void) {
    const char *a = "abcac";
    if (strchr(a, 'c') != a + 2 || strrchr(a, 'c') != a + 4 || strstr(a, "ca") != a + 2)
        return 1;
    const uint16_t *types = _o___pctype_func();
    if (!types || types['A'] != 0x181 || _o__isctype('A', 255) != 0x81)
        return 2;
    if (_o__stricmp(a, "ABCac") || _o__strnicmp(a, "ABczz", 3) || _o_strcoll(a, "b") >= 0)
        return 3;
    uint64_t n = 0;
    for (int c = 0; c < 256; ++c) {
        n += _o_isalnum(c) + _o_isalpha(c) + _o_isblank(c) + _o_iscntrl(c);
        n += _o_isdigit(c) + _o_isgraph(c) + _o_islower(c) + _o_isprint(c);
        n += _o_ispunct(c) + _o_isspace(c) + _o_isupper(c) + _o_isxdigit(c);
        if (_o__tolower(c) != c + 32 || _o__toupper(c) != c - 32)
            return 4;
        if (_o_tolower(c) != c + 32 * ('A' <= c && c <= 'Z') ||
            _o_toupper(c) != c - 32 * ('a' <= c && c <= 'z'))
            return 5;
    }
    return n;
}
