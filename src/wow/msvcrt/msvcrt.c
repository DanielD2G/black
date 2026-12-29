// What msvcrt.dll has for a 32-bit program and Black does not do itself:
// exceptions, functions with a variable number of arguments, values on the
// register stack, data and the small functions that programs call all the
// time. It runs as code of the program. For the rest it calls Black, which
// answers for the contracts of the runtime. tools/build-guest makes
// msvcrt.dll from this file and msvcrt.def.
//
// A program without a ucrtbase.dll of its own gets the same file by that name.
#include "../../win/guest/sort.c"
#include <emmintrin.h>
#include <stdarg.h>
#include <stddef.h>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

typedef unsigned short wide;

// ---- What Black does -------------------------------------------------------

#define BLACK __declspec(dllimport)
BLACK void *malloc(size_t);
BLACK void *realloc(void *, size_t);
BLACK void free(void *);
BLACK size_t _msize(void *);
BLACK void abort(void);
BLACK int *_errno(void);
BLACK long long _time64(long long *);
BLACK int _set_fmode(int), _set_new_mode(int), __initialize_lconv_for_unsigned_char(void);
BLACK unsigned ___lc_codepage_func(void);
BLACK const unsigned long long *___lc_locale_name_func(void);
BLACK char *strerror(int);
BLACK double sin(double), cos(double), tan(double), asin(double), acos(double), atan(double);
BLACK double sinh(double), cosh(double), tanh(double), exp(double), log(double), log10(double);
BLACK double atan2(double, double), pow(double, double), fmod(double, double), log1p(double);

typedef struct FILE FILE;
BLACK FILE *__acrt_iob_func(int);
BLACK int __stdio_common_vsprintf(unsigned long long, char *, size_t, const char *, void *, va_list);
BLACK int __stdio_common_vsprintf_s(unsigned long long, char *, size_t, const char *, void *, va_list);
BLACK int __stdio_common_vsnprintf_s(unsigned long long, char *, size_t, size_t, const char *, void *, va_list);
BLACK int __stdio_common_vswprintf(unsigned long long, wide *, size_t, const wide *, void *, va_list);
BLACK int __stdio_common_vswprintf_s(unsigned long long, wide *, size_t, const wide *, void *, va_list);
BLACK int __stdio_common_vfprintf(unsigned long long, FILE *, const char *, void *, va_list);
BLACK int __stdio_common_vfwprintf(unsigned long long, FILE *, const wide *, void *, va_list);
BLACK int __stdio_common_vsscanf(unsigned long long, const char *, size_t, const char *, void *, va_list);
BLACK int __stdio_common_vswscanf(unsigned long long, const wide *, size_t, const wide *, void *, va_list);

// ---- Memory ----------------------------------------------------------------

void *own_memmove(void *to, const void *from, size_t n) {
    u8 *d = to;
    const u8 *s = from;
    if ((size_t)(d - s) >= n) {
        for (; n >= 16; n -= 16, d += 16, s += 16)
            _mm_storeu_si128((__m128i *)d, _mm_loadu_si128((const __m128i *)s));
        for (; n >= 4; n -= 4, d += 4, s += 4)
            *(u32 *)d = *(const u32 *)s;
        while (n--)
            *d++ = *s++;
    } else {
        for (; n >= 16; n -= 16)
            _mm_storeu_si128((__m128i *)(d + n - 16), _mm_loadu_si128((const __m128i *)(s + n - 16)));
        for (; n >= 4; n -= 4)
            *(u32 *)(d + n - 4) = *(const u32 *)(s + n - 4);
        while (n--)
            d[n] = s[n];
    }
    return to;
}

void *own_memset(void *to, int value, size_t n) {
    u8 *d = to;
    __m128i v = _mm_set1_epi8((char)value);
    for (; n >= 16; n -= 16, d += 16)
        _mm_storeu_si128((__m128i *)d, v);
    while (n--)
        *d++ = (u8)value;
    return to;
}

// The compiler asks for these two.
void *memcpy(void *to, const void *from, size_t n) __attribute__((alias("own_memmove")));
void *memset(void *to, int value, size_t n) __attribute__((alias("own_memset")));

int own_memcmp(const void *a, const void *b, size_t n) {
    const u8 *x = a, *y = b;
    for (; n >= 4 && *(const u32 *)x == *(const u32 *)y; n -= 4, x += 4, y += 4)
        ;
    for (; n; --n, ++x, ++y)
        if (*x != *y)
            return *x < *y ? -1 : 1;
    return 0;
}

void *own_memchr(const void *a, int c, size_t n) {
    for (const u8 *p = a; n; --n, ++p)
        if (*p == (u8)c)
            return (void *)p;
    return 0;
}

static int refuse(int code) {
    *_errno() = code;
    return code;
}

// What is kept for each thread. Reading it leaves the last error as it was.
static void *of_thread(DWORD slot) {
    DWORD error = GetLastError();
    void *value = TlsGetValue(slot);
    SetLastError(error);
    return value;
}

int own_memcpy_s(void *to, size_t size, const void *from, size_t n) {
    if (!n)
        return 0;
    if (!to)
        return refuse(22);
    if (!from || size < n) {
        own_memset(to, 0, size);
        return refuse(from ? 34 : 22);
    }
    own_memmove(to, from, n);
    return 0;
}

int own_memmove_s(void *to, size_t size, const void *from, size_t n) {
    if (!n)
        return 0;
    if (!to || !from)
        return refuse(22);
    if (size < n)
        return refuse(34);
    own_memmove(to, from, n);
    return 0;
}

// ---- Characters and text ---------------------------------------------------

enum { UPPER = 1, LOWER = 2, DIGIT = 4, SPACE = 8, PUNCT = 16, CONTROL = 32, BLANK = 64, HEX = 128, ALPHA = 0x100 };

// What the header macros read. The first entry is for the end of a file.
static wide types[257];
const wide *own_pctype = types + 1;
const wide *own_pwctype = types + 1;

static int type_of(int c) {
    int t = 0;
    if (c >= 'A' && c <= 'Z')
        t |= UPPER | ALPHA;
    if (c >= 'a' && c <= 'z')
        t |= LOWER | ALPHA;
    if (c >= '0' && c <= '9')
        t |= DIGIT | HEX;
    if ((c >= 'A' && c <= 'F') || (c >= 'a' && c <= 'f'))
        t |= HEX;
    if (c == ' ' || (c >= 9 && c <= 13))
        t |= SPACE;
    if (c == ' ')
        t |= BLANK;
    if (c < 32 || c == 127)
        t |= CONTROL;
    if (c > 32 && c < 127 && !(t & (ALPHA | DIGIT)))
        t |= PUNCT;
    return t;
}

static int is(unsigned c, int mask) {
    return c < 256 ? types[c + 1] & mask : 0;
}

// Wide characters have their class in any locale. Black knows those that are
// not ASCII, by the names that windows.h declares.
#define CLASS(name, mask)                                            \
    int own_is##name(int c) {                                        \
        return is((unsigned)c, mask);                                \
    }                                                                \
    int own_isw##name(int c) {                                       \
        wint_t unit = (wint_t)c;                                     \
        return unit < 128 ? is(unit, mask) : (isw##name)(unit);      \
    }
CLASS(alpha, ALPHA)
CLASS(upper, UPPER)
CLASS(lower, LOWER)
CLASS(digit, DIGIT)
CLASS(xdigit, HEX)
CLASS(space, SPACE)
CLASS(punct, PUNCT)
CLASS(alnum, ALPHA | DIGIT)
CLASS(graph, PUNCT | ALPHA | DIGIT)
CLASS(print, BLANK | PUNCT | ALPHA | DIGIT)
CLASS(cntrl, CONTROL)

int own_iswctype(int c, int mask) {
    wint_t unit = (wint_t)c;
    return unit < 128 ? is(unit, mask) : iswctype(unit, (wctype_t)mask);
}
int own_isctype(int c, int mask) {
    return is((unsigned)c, mask);
}
int own_isleadbyte(int c) {
    (void)c;
    return 0;
}
int own_tolower(int c) {
    return c >= 'A' && c <= 'Z' ? c + 32 : c;
}
int own_toupper(int c) {
    return c >= 'a' && c <= 'z' ? c - 32 : c;
}

#define TEXT_FUNCTIONS(T, U, len, cmp, ncmp, icmp, nicmp, chr, rchr, str, cpy, ncpy, cat, ncat, spn, cspn, pbrk, \
                       lwr, upr, rev, set, cpy_s, ncpy_s, cat_s, ncat_s, nlen, tok, tok_s)                       \
    size_t own_##len(const T *s) {                                                                               \
        const T *p = s;                                                                                          \
        while (*p)                                                                                               \
            ++p;                                                                                                 \
        return (size_t)(p - s);                                                                                  \
    }                                                                                                            \
    size_t own_##nlen(const T *s, size_t n) {                                                                    \
        size_t i = 0;                                                                                            \
        while (i < n && s[i])                                                                                    \
            ++i;                                                                                                 \
        return i;                                                                                                \
    }                                                                                                            \
    int own_##ncmp(const T *a, const T *b, size_t n) {                                                           \
        for (; n; --n, ++a, ++b)                                                                                 \
            if (*a != *b || !*a)                                                                                 \
                return *(const U *)a == *(const U *)b ? 0 : *(const U *)a < *(const U *)b ? -1 : 1;              \
        return 0;                                                                                                \
    }                                                                                                            \
    int own_##cmp(const T *a, const T *b) {                                                                      \
        return own_##ncmp(a, b, (size_t)-1);                                                                     \
    }                                                                                                            \
    int own_##nicmp(const T *a, const T *b, size_t n) {                                                          \
        for (; n; --n, ++a, ++b) {                                                                               \
            int x = own_tolower(*(const U *)a), y = own_tolower(*(const U *)b);                                  \
            if (x != y || !x)                                                                                    \
                return x - y;                                                                                    \
        }                                                                                                        \
        return 0;                                                                                                \
    }                                                                                                            \
    int own_##icmp(const T *a, const T *b) {                                                                     \
        return own_##nicmp(a, b, (size_t)-1);                                                                    \
    }                                                                                                            \
    T *own_##chr(const T *s, int c) {                                                                            \
        for (;; ++s) {                                                                                           \
            if (*s == (T)c)                                                                                      \
                return (T *)s;                                                                                   \
            if (!*s)                                                                                             \
                return 0;                                                                                        \
        }                                                                                                        \
    }                                                                                                            \
    T *own_##rchr(const T *s, int c) {                                                                           \
        const T *last = 0;                                                                                       \
        for (;; ++s) {                                                                                           \
            if (*s == (T)c)                                                                                      \
                last = s;                                                                                        \
            if (!*s)                                                                                             \
                return (T *)last;                                                                                \
        }                                                                                                        \
    }                                                                                                            \
    T *own_##str(const T *s, const T *word) {                                                                    \
        size_t n = own_##len(word);                                                                              \
        for (;; ++s) {                                                                                           \
            if (!own_##ncmp(s, word, n))                                                                         \
                return (T *)s;                                                                                   \
            if (!*s)                                                                                             \
                return 0;                                                                                        \
        }                                                                                                        \
    }                                                                                                            \
    T *own_##cpy(T *to, const T *from) {                                                                         \
        own_memmove(to, from, (own_##len(from) + 1) * sizeof(T));                                                \
        return to;                                                                                               \
    }                                                                                                            \
    T *own_##ncpy(T *to, const T *from, size_t n) {                                                              \
        size_t i = 0;                                                                                            \
        for (; i < n && from[i]; ++i)                                                                            \
            to[i] = from[i];                                                                                     \
        for (; i < n; ++i)                                                                                       \
            to[i] = 0;                                                                                           \
        return to;                                                                                               \
    }                                                                                                            \
    T *own_##cat(T *to, const T *from) {                                                                         \
        own_##cpy(to + own_##len(to), from);                                                                     \
        return to;                                                                                               \
    }                                                                                                            \
    T *own_##ncat(T *to, const T *from, size_t n) {                                                              \
        T *end = to + own_##len(to);                                                                             \
        size_t count = own_##nlen(from, n);                                                                      \
        own_memmove(end, from, count * sizeof(T));                                                               \
        end[count] = 0;                                                                                          \
        return to;                                                                                               \
    }                                                                                                            \
    size_t own_##spn(const T *s, const T *of) {                                                                  \
        size_t i = 0;                                                                                            \
        while (s[i] && own_##chr(of, s[i]))                                                                      \
            ++i;                                                                                                 \
        return i;                                                                                                \
    }                                                                                                            \
    size_t own_##cspn(const T *s, const T *of) {                                                                 \
        size_t i = 0;                                                                                            \
        while (s[i] && !own_##chr(of, s[i]))                                                                     \
            ++i;                                                                                                 \
        return i;                                                                                                \
    }                                                                                                            \
    T *own_##pbrk(const T *s, const T *of) {                                                                     \
        s += own_##cspn(s, of);                                                                                  \
        return *s ? (T *)s : 0;                                                                                  \
    }                                                                                                            \
    T *own_##lwr(T *s) {                                                                                         \
        for (T *p = s; *p; ++p)                                                                                  \
            *p = (T)own_tolower(*(U *)p);                                                                        \
        return s;                                                                                                \
    }                                                                                                            \
    T *own_##upr(T *s) {                                                                                         \
        for (T *p = s; *p; ++p)                                                                                  \
            *p = (T)own_toupper(*(U *)p);                                                                        \
        return s;                                                                                                \
    }                                                                                                            \
    T *own_##rev(T *s) {                                                                                         \
        size_t n = own_##len(s);                                                                                 \
        for (size_t i = 0; i < n / 2; ++i) {                                                                     \
            T c = s[i];                                                                                          \
            s[i] = s[n - 1 - i];                                                                                 \
            s[n - 1 - i] = c;                                                                                    \
        }                                                                                                        \
        return s;                                                                                                \
    }                                                                                                            \
    T *own_##set(T *s, int c) {                                                                                  \
        for (T *p = s; *p; ++p)                                                                                  \
            *p = (T)c;                                                                                           \
        return s;                                                                                                \
    }                                                                                                            \
    int own_##ncpy_s(T *to, size_t size, const T *from, size_t n) {                                              \
        if (!to || !size)                                                                                        \
            return n || to || size ? refuse(22) : 0;                                                             \
        if (!from) {                                                                                             \
            *to = 0;                                                                                             \
            return n ? refuse(22) : 0;                                                                           \
        }                                                                                                        \
        size_t count = own_##nlen(from, n);                                                                      \
        if (count >= size) {                                                                                     \
            if (n == (size_t)-1 && count > size - 1) {                                                           \
                own_memmove(to, from, (size - 1) * sizeof(T));                                                   \
                to[size - 1] = 0;                                                                                \
                return 80;                                                                                       \
            }                                                                                                    \
            *to = 0;                                                                                             \
            return refuse(34);                                                                                   \
        }                                                                                                        \
        own_memmove(to, from, count * sizeof(T));                                                                \
        to[count] = 0;                                                                                           \
        return 0;                                                                                                \
    }                                                                                                            \
    int own_##cpy_s(T *to, size_t size, const T *from) {                                                         \
        if (!to || !size)                                                                                        \
            return refuse(22);                                                                                   \
        *to = 0;                                                                                                 \
        if (!from)                                                                                               \
            return refuse(22);                                                                                   \
        size_t count = own_##len(from);                                                                          \
        if (count >= size)                                                                                       \
            return refuse(34);                                                                                   \
        own_memmove(to, from, (count + 1) * sizeof(T));                                                          \
        return 0;                                                                                                \
    }                                                                                                            \
    int own_##ncat_s(T *to, size_t size, const T *from, size_t n) {                                              \
        size_t used = to ? own_##nlen(to, size) : 0;                                                             \
        if (!to || used >= size)                                                                                 \
            return refuse(22);                                                                                   \
        int code = own_##ncpy_s(to + used, size - used, from, n);                                                \
        if (code && code != 80)                                                                                  \
            *to = 0;                                                                                             \
        return code;                                                                                             \
    }                                                                                                            \
    int own_##cat_s(T *to, size_t size, const T *from) {                                                         \
        size_t used = to ? own_##nlen(to, size) : 0;                                                             \
        if (!to || used >= size)                                                                                 \
            return refuse(22);                                                                                   \
        int code = own_##cpy_s(to + used, size - used, from);                                                    \
        if (code)                                                                                                \
            *to = 0;                                                                                             \
        return code;                                                                                             \
    }                                                                                                            \
    T *own_##tok_s(T *s, const T *of, T **next) {                                                                \
        if (!s)                                                                                                  \
            s = *next;                                                                                           \
        if (!s)                                                                                                  \
            return 0;                                                                                            \
        s += own_##spn(s, of);                                                                                   \
        if (!*s) {                                                                                               \
            *next = s;                                                                                           \
            return 0;                                                                                            \
        }                                                                                                        \
        T *end = s + own_##cspn(s, of);                                                                          \
        if (*end)                                                                                                \
            *end++ = 0;                                                                                          \
        *next = end;                                                                                             \
        return s;                                                                                                \
    }                                                                                                            \
    static DWORD tok##_slot;                                                                                     \
    T *own_##tok(T *s, const T *of) {                                                                            \
        T *next = s ? 0 : of_thread(tok##_slot);                                                                 \
        s = own_##tok_s(s, of, &next);                                                                           \
        TlsSetValue(tok##_slot, next);                                                                           \
        return s;                                                                                                \
    }
TEXT_FUNCTIONS(char, u8, strlen, strcmp, strncmp, stricmp, strnicmp, strchr, strrchr, strstr, strcpy, strncpy, strcat,
               strncat, strspn, strcspn, strpbrk, strlwr, strupr, strrev, strset, strcpy_s, strncpy_s, strcat_s,
               strncat_s, strnlen, strtok, strtok_s)
TEXT_FUNCTIONS(wide, wide, wcslen, wcscmp, wcsncmp, wcsicmp, wcsnicmp, wcschr, wcsrchr, wcsstr, wcscpy, wcsncpy, wcscat,
               wcsncat, wcsspn, wcscspn, wcspbrk, wcslwr, wcsupr, wcsrev, wcsset, wcscpy_s, wcsncpy_s, wcscat_s,
               wcsncat_s, wcsnlen, wcstok, wcstok_s)

// In ucrtbase.dll it has a third parameter, which can be missing.
static int universal;
wide *own_wcstok_any(wide *s, const wide *of, wide **next) {
    return universal && next ? own_wcstok_s(s, of, next) : own_wcstok(s, of);
}

// Only the order of the "C" locale.
size_t own_strxfrm(char *to, const char *from, size_t n) {
    own_strncpy(to, from, n);
    return own_strlen(from);
}
size_t own_wcsxfrm(wide *to, const wide *from, size_t n) {
    own_wcsncpy(to, from, n);
    return own_wcslen(from);
}
unsigned short own_wctype(const char *name) {
    static const struct {
        char name[8];
        unsigned short mask;
    } kinds[] = {{"alnum", ALPHA | DIGIT}, {"alpha", ALPHA}, {"blank", BLANK}, {"cntrl", CONTROL}, {"digit", DIGIT},
                 {"graph", PUNCT | ALPHA | DIGIT}, {"lower", LOWER}, {"print", BLANK | PUNCT | ALPHA | DIGIT},
                 {"punct", PUNCT}, {"space", SPACE}, {"upper", UPPER}, {"xdigit", HEX}};
    for (unsigned i = 0; i < sizeof kinds / sizeof *kinds; ++i)
        if (!own_strcmp(name, kinds[i].name))
            return kinds[i].mask;
    return 0;
}
#define CASE_S(T, name, length)                                                            \
    int own_##name##_s(T *s, size_t size) {                                                \
        if (!s || length(s, size) >= size) {                                               \
            if (s && size)                                                                 \
                *s = 0;                                                                    \
            return refuse(22);                                                             \
        }                                                                                  \
        own_##name(s);                                                                     \
        return 0;                                                                          \
    }
CASE_S(char, strlwr, own_strnlen)
CASE_S(char, strupr, own_strnlen)
CASE_S(wide, wcslwr, own_wcsnlen)
CASE_S(wide, wcsupr, own_wcsnlen)

// Characters of several bytes. The state of a program has what came of one so
// far: its value, how many bytes are missing and how many it has in all.
enum { NO_CHARACTER = 42, UTF8 = 65001 };

static int decode(wide *out, const char *s, size_t n, u32 *state) {
    unsigned page = ___lc_codepage_func();
    wide c = (u8)*s;
    if (page != UTF8) {
        if (page && !MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, s, 1, (WCHAR *)&c, 1))
            return refuse(NO_CHARACTER), -1;
        if (out)
            *out = c;
        return c != 0;
    }
    static const u32 least[] = {0, 0, 0x80, 0x800, 0x10000};
    u32 value = *state & 0xffffff, missing = *state >> 24 & 3, length = *state >> 28;
    *state = 0;
    for (size_t used = 0; used < n;) {
        u32 next = (u8)s[used++];
        if (!length) {
            length = next < 0x80 ? 1 : next < 0xc2 ? 0 : next < 0xe0 ? 2 : next < 0xf0 ? 3 : next < 0xf5 ? 4 : 0;
            value = length > 1 ? next & (0x7f >> length) : next;
            missing = length - 1;
        } else {
            length = (next & 0xc0) == 0x80 ? length : 0;
            value = value << 6 | (next & 0x3f);
            --missing;
        }
        if (!length || (!missing && (value < least[length] || value > 0x10ffff || value >> 11 == 0x1b)))
            return refuse(NO_CHARACTER), -1;
        if (!missing) {
            if (out)
                *out = value > 0xffff ? 0xfffd : (wide)value;
            return value ? (int)used : 0;
        }
    }
    *state = value | missing << 24 | length << 28;
    return -2;
}
static int encode(char *out, wide c) {
    unsigned page = ___lc_codepage_func();
    BOOL lost = FALSE;
    if (page == UTF8 && c >= 0x80 && c >> 11 != 0x1b) {
        int n = c < 0x800 ? 2 : 3;
        for (int i = n; --i; c >>= 6)
            out[i] = (char)(0x80 | (c & 0x3f));
        *out = (char)((n == 2 ? 0xc0 : 0xe0) | c);
        return n;
    }
    if (page && page != UTF8 && WideCharToMultiByte(page, 0, (WCHAR *)&c, 1, out, 1, 0, &lost) == 1 && !lost)
        return 1;
    if (page ? c < 0x80 : c < 0x100) {
        *out = (char)c;
        return 1;
    }
    return refuse(NO_CHARACTER), -1;
}

size_t own_mbrtowc(wide *out, const char *s, size_t n, u32 *state) {
    static u32 own;
    return s && n ? (size_t)decode(out, s, n, state ? state : &own) : 0;
}
size_t own_mbrlen(const char *s, size_t n, u32 *state) {
    static u32 own;
    return own_mbrtowc(0, s, n, state ? state : &own);
}
int own_mbtowc(wide *out, const char *s, size_t n) {
    u32 state = 0;
    int used = s && n ? decode(out, s, n, &state) : 0;
    return used == -2 ? refuse(NO_CHARACTER), -1 : used;
}
int own_mblen(const char *s, size_t n) {
    return own_mbtowc(0, s, n);
}
size_t own_wcrtomb(char *out, wide c, u32 *state) {
    char text[4];
    if (state)
        *state = 0;
    return (size_t)encode(out ? out : text, out ? c : 0);
}
int own_wctomb(char *out, wide c) {
    return out ? encode(out, c) : 0;
}
int own_wctomb_s(int *used, char *out, size_t size, wide c) {
    char text[4];
    int n = out ? encode(text, c) : 0;
    if (used)
        *used = n;
    if (n < 0)
        return NO_CHARACTER;
    if (out && size < (size_t)n)
        return refuse(34);
    own_memmove(out, text, (size_t)n);
    return 0;
}
size_t own_mbsrtowcs(wide *out, const char **from, size_t n, u32 *state) {
    static u32 own;
    const char *s = *from;
    for (size_t i = 0; !out || i < n; ++i) {
        wide c;
        int used = decode(&c, s, (size_t)-1, state ? state : &own);
        if (used < 0)
            return (size_t)-1;
        if (out)
            out[i] = c;
        if (!used) {
            if (out)
                *from = 0;
            return i;
        }
        s += used;
        if (out)
            *from = s;
    }
    return n;
}
size_t own_wcsrtombs(char *out, const wide **from, size_t n, u32 *state) {
    (void)state;
    size_t done = 0;
    for (const wide *s = *from;; ++s) {
        char text[4];
        int size = encode(text, *s);
        if (out)
            *from = s;
        if (size < 0)
            return (size_t)-1;
        if (out && n - done < (size_t)size)
            return done;
        if (out)
            own_memmove(out + done, text, (size_t)size);
        if (!*s) {
            if (out)
                *from = 0;
            return done;
        }
        done += (size_t)size;
    }
}

int own_memicmp(const void *a, const void *b, size_t n) {
    for (const u8 *x = a, *y = b; n; --n, ++x, ++y) {
        int d = own_tolower(*x) - own_tolower(*y);
        if (d)
            return d;
    }
    return 0;
}

#define PATHS(T, makepath, fullpath, cat, length, get)                                                           \
    int own_##makepath##_s(T *out, size_t size, const T *drive, const T *dir, const T *file, const T *extension) { \
        static const T colon[] = {':', 0}, slash[] = {'\\', 0}, dot[] = {'.', 0};                                \
        int code = 0;                                                                                            \
        if (!out || !size)                                                                                       \
            return refuse(22);                                                                                   \
        *out = 0;                                                                                                \
        if (drive && *drive) {                                                                                   \
            T letter[] = {*drive, 0};                                                                            \
            code |= cat(out, size, letter) | cat(out, size, colon);                                              \
        }                                                                                                        \
        if (!code && dir && *dir) {                                                                              \
            code |= cat(out, size, dir);                                                                         \
            T last = dir[length(dir) - 1];                                                                       \
            if (!code && last != '\\' && last != '/')                                                            \
                code |= cat(out, size, slash);                                                                   \
        }                                                                                                        \
        if (!code && file)                                                                                       \
            code |= cat(out, size, file);                                                                        \
        if (!code && extension && *extension) {                                                                  \
            if (*extension != '.')                                                                               \
                code |= cat(out, size, dot);                                                                     \
            if (!code)                                                                                           \
                code |= cat(out, size, extension);                                                               \
        }                                                                                                        \
        return code ? 34 : 0;                                                                                    \
    }                                                                                                            \
    void own_##makepath(T *out, const T *drive, const T *dir, const T *file, const T *extension) {               \
        own_##makepath##_s(out, MAX_PATH, drive, dir, file, extension);                                          \
    }                                                                                                            \
    T *own_##fullpath(T *out, const T *path, size_t size) {                                                      \
        static const T here[] = {'.', 0};                                                                        \
        if (!path || !*path)                                                                                     \
            path = here;                                                                                         \
        DWORD need = get((const void *)path, 0, 0, 0);                                                           \
        T *to = out ? out : need ? malloc(need * sizeof(T)) : 0;                                                 \
        if (!to || !need || (out && need > size)) {                                                              \
            refuse(34);                                                                                          \
            return 0;                                                                                            \
        }                                                                                                        \
        get((const void *)path, need, (void *)to, 0);                                                            \
        return to;                                                                                               \
    }
PATHS(char, makepath, fullpath, own_strcat_s, own_strlen, GetFullPathNameA)
PATHS(wide, wmakepath, wfullpath, own_wcscat_s, own_wcslen, GetFullPathNameW)

char *own_getcwd(char *out, int size) {
    DWORD need = GetCurrentDirectoryA(0, 0);
    char *to = out ? out : malloc(need > (DWORD)size ? need : (DWORD)size);
    if (!to || (out && (size <= 0 || need > (DWORD)size))) {
        refuse(34);
        return 0;
    }
    GetCurrentDirectoryA(need, to);
    return to;
}
int own_chdir(const char *path) {
    return path && SetCurrentDirectoryA(path) ? 0 : (refuse(path ? 2 : 22), -1);
}

// ---- Numbers as text -------------------------------------------------------

#define NUMBERS(T, name)                                                                   \
    static T *name(unsigned long long value, T *out, unsigned radix, int negative) {       \
        T digits[65], *p = digits + 64, *start = out;                                      \
        *p = 0;                                                                            \
        do {                                                                               \
            unsigned d = 0;                                                                \
            if (radix == 16) {                                                             \
                d = (unsigned)value & 15;                                                  \
                value >>= 4;                                                               \
            } else {                                                                       \
                /* 64 bits by 32 without the helpers of a compiler. */                     \
                unsigned high = (unsigned)(value >> 32), low = (unsigned)value;            \
                unsigned top = high / radix;                                               \
                d = high % radix;                                                          \
                __asm__("divl %2" : "+a"(low), "+d"(d) : "r"(radix));                      \
                value = (unsigned long long)top << 32 | low;                               \
            }                                                                              \
            *--p = (T)(d < 10 ? '0' + d : 'a' + d - 10);                                   \
        } while (value);                                                                   \
        if (negative)                                                                      \
            *--p = '-';                                                                    \
        while ((*out++ = *p++))                                                            \
            ;                                                                              \
        return start;                                                                      \
    }
NUMBERS(char, number)
NUMBERS(wide, wide_number)

char *own_itoa(int v, char *out, int radix) {
    int n = v < 0 && radix == 10;
    return number(n ? 0u - (unsigned)v : (unsigned)v, out, (unsigned)radix, n);
}
char *own_ultoa(unsigned v, char *out, int radix) {
    return number(v, out, (unsigned)radix, 0);
}
char *own_i64toa(long long v, char *out, int radix) {
    int n = v < 0 && radix == 10;
    return number(n ? 0ull - (unsigned long long)v : (unsigned long long)v, out, (unsigned)radix, n);
}
char *own_ui64toa(unsigned long long v, char *out, int radix) {
    return number(v, out, (unsigned)radix, 0);
}
wide *own_itow(int v, wide *out, int radix) {
    int n = v < 0 && radix == 10;
    return wide_number(n ? 0u - (unsigned)v : (unsigned)v, out, (unsigned)radix, n);
}
wide *own_ultow(unsigned v, wide *out, int radix) {
    return wide_number(v, out, (unsigned)radix, 0);
}
wide *own_i64tow(long long v, wide *out, int radix) {
    int n = v < 0 && radix == 10;
    return wide_number(n ? 0ull - (unsigned long long)v : (unsigned long long)v, out, (unsigned)radix, n);
}
wide *own_ui64tow(unsigned long long v, wide *out, int radix) {
    return wide_number(v, out, (unsigned)radix, 0);
}

#define NUMBER_S(T, V, name, copy)                                                         \
    int own_##name##_s(V value, T *out, size_t size, int radix) {                          \
        T text[66];                                                                        \
        if (!out || !size || radix < 2 || radix > 36) {                                    \
            if (out && size)                                                               \
                *out = 0;                                                                  \
            return refuse(22);                                                             \
        }                                                                                  \
        return copy(out, size, own_##name(value, text, radix));                            \
    }
NUMBER_S(char, int, itoa, own_strcpy_s)
NUMBER_S(char, unsigned, ultoa, own_strcpy_s)
NUMBER_S(char, long long, i64toa, own_strcpy_s)
NUMBER_S(char, unsigned long long, ui64toa, own_strcpy_s)
NUMBER_S(wide, int, itow, own_wcscpy_s)
NUMBER_S(wide, unsigned, ultow, own_wcscpy_s)
NUMBER_S(wide, long long, i64tow, own_wcscpy_s)
NUMBER_S(wide, unsigned long long, ui64tow, own_wcscpy_s)

// ---- Files -----------------------------------------------------------------

// Three of the entries that a program takes the address of are the standard
// streams. Black has its own objects for them.
u8 own_iob[20][32];

static FILE *stream(void *file) {
    size_t at = (size_t)((u8 *)file - own_iob[0]);
    return at < 96 ? __acrt_iob_func((int)(at / 32)) : file;
}
void *own_p__iob(void) {
    return own_iob;
}

#define STREAM(result, name, parameters, call) \
    BLACK result name parameters;              \
    result own_##name parameters {             \
        return name call;                      \
    }
STREAM(int, feof, (FILE * f), (stream(f)))
STREAM(int, ferror, (FILE * f), (stream(f)))
STREAM(int, fflush, (FILE * f), (stream(f)))
STREAM(int, fgetpos, (FILE * f, void *p), (stream(f), p))
STREAM(long, ftell, (FILE * f), (stream(f)))
STREAM(int, setvbuf, (FILE * f, char *p, int mode, size_t n), (stream(f), p, mode, n))
STREAM(int, _fileno, (FILE * f), (stream(f)))
STREAM(long long, _ftelli64, (FILE * f), (stream(f)))

// In msvcrt.dll a stream is a structure that programs look into. The macros of
// older headers read its end, its errors and its number there, and the library
// of MinGW takes the lock behind it. Black keeps nothing in that memory.
typedef struct Stream {
    char *next;
    int left;
    char *base;
    int flags, number, character, size;
    struct Stream *self;
    CRITICAL_SECTION lock;
} Stream;
enum { ENDED = 0x10, FAILED = 0x20 };

// A program can write to _fmode itself. Black hears of it at the next file.
extern int own_fmode;
static int told;
static void tell_mode(void) {
    if (told != own_fmode)
        _set_fmode((told = own_fmode) & 0x8000 ? 0x8000 : 0x4000);
}

static FILE *opened(FILE *f) {
    if (f && !universal) {
        Stream *s = (Stream *)f;
        own_memset(s, 0, offsetof(Stream, lock));
        s->number = _fileno(f);
        s->self = s;
        InitializeCriticalSection(&s->lock);
    }
    return f;
}
#define OPENS(name, parameters, call) \
    BLACK FILE *name parameters;      \
    FILE *own_##name parameters {     \
        tell_mode();                  \
        return opened(name call);     \
    }
OPENS(fopen, (const char *path, const char *mode), (path, mode))
OPENS(_wfopen, (const wide *path, const wide *mode), (path, mode))
OPENS(_fsopen, (const char *path, const char *mode, int share), (path, mode, share))
OPENS(_wfsopen, (const wide *path, const wide *mode, int share), (path, mode, share))
OPENS(_fdopen, (int number, const char *mode), (number, mode))
OPENS(_wfdopen, (int number, const wide *mode), (number, mode))
OPENS(tmpfile, (void), ())
#define OPENS_S(name, parameters, call) \
    BLACK int name parameters;          \
    int own_##name parameters {         \
        tell_mode();                    \
        int code = name call;           \
        if (!code)                      \
            opened(*out);               \
        return code;                    \
    }
OPENS_S(fopen_s, (FILE * *out, const char *path, const char *mode), (out, path, mode))
OPENS_S(_wfopen_s, (FILE * *out, const wide *path, const wide *mode), (out, path, mode))
OPENS_S(tmpfile_s, (FILE * *out), (out))
#define HANDLES(name, parameters, call) \
    BLACK int name parameters;          \
    int own_##name parameters {         \
        tell_mode();                    \
        return name call;               \
    }
HANDLES(_open, (const char *path, int flags, int mode), (path, flags, mode))
HANDLES(_wopen, (const wide *path, int flags, int mode), (path, flags, mode))
HANDLES(_sopen, (const char *path, int flags, int share, int mode), (path, flags, share, mode))
HANDLES(_wsopen, (const wide *path, int flags, int share, int mode), (path, flags, share, mode))
HANDLES(_sopen_s, (int *out, const char *path, int flags, int share, int mode), (out, path, flags, share, mode))
HANDLES(_wsopen_s, (int *out, const wide *path, int flags, int share, int mode), (out, path, flags, share, mode))

BLACK int fclose(FILE *);
int own_fclose(FILE *f) {
    Stream *s = (Stream *)f;
    if (!universal && f && stream(f) == f && s->self == s) {
        s->self = 0;
        DeleteCriticalSection(&s->lock);
    }
    return fclose(stream(f));
}

// What a call left behind, and what it takes away.
static void note(FILE *f) {
    if (!universal && f)
        ((Stream *)f)->flags |= (own_feof(f) ? ENDED : 0) | (own_ferror(f) ? FAILED : 0);
}
static FILE *cleared(FILE *f, int flags) {
    if (!universal && f)
        ((Stream *)f)->flags &= ~flags;
    return stream(f);
}
#define REOPENS(name, T)                                             \
    BLACK FILE *name(const T *, const T *, FILE *);                  \
    FILE *own_##name(const T *path, const T *mode, FILE *f) {        \
        tell_mode();                                                 \
        return name(path, mode, cleared(f, ENDED | FAILED)) ? f : 0; \
    }
REOPENS(freopen, char)
REOPENS(_wfreopen, wide)
#define MOVES(result, name, parameters, call) \
    BLACK result name parameters;             \
    result own_##name parameters {            \
        return name call;                     \
    }
MOVES(void, clearerr, (FILE * f), (cleared(f, ENDED | FAILED)))
MOVES(void, rewind, (FILE * f), (cleared(f, ENDED | FAILED)))
MOVES(int, fseek, (FILE * f, long at, int from), (cleared(f, ENDED), at, from))
MOVES(int, _fseeki64, (FILE * f, long long at, int from), (cleared(f, ENDED), at, from))
MOVES(int, fsetpos, (FILE * f, const void *p), (cleared(f, ENDED), p))
MOVES(int, ungetc, (int c, FILE *f), (c, cleared(f, ENDED)))
MOVES(int, ungetwc, (int c, FILE *f), (c, cleared(f, ENDED)))
#define PASSES(result, name, parameters, call, short) \
    BLACK result name parameters;                     \
    result own_##name parameters {                    \
        result r = name call;                         \
        if (short)                                    \
            note(f);                                  \
        return r;                                     \
    }
PASSES(int, fgetc, (FILE * f), (stream(f)), r == -1)
PASSES(int, fgetwc, (FILE * f), (stream(f)), r == 0xffff)
PASSES(char *, fgets, (char *s, int n, FILE *f), (s, n, stream(f)), !r)
PASSES(size_t, fread, (void *p, size_t size, size_t n, FILE *f), (p, size, n, stream(f)), r != n)
PASSES(int, fputc, (int c, FILE *f), (c, stream(f)), r == -1)
PASSES(int, fputwc, (int c, FILE *f), (c, stream(f)), r == 0xffff)
PASSES(int, fputs, (const char *s, FILE *f), (s, stream(f)), r == -1)
PASSES(size_t, fwrite, (const void *p, size_t size, size_t n, FILE *f), (p, size, n, stream(f)), r != n)

// getc and putc of older headers come here when nothing is left in the buffer,
// which is never filled.
int own_filbuf(FILE *f) {
    ((Stream *)f)->left = 0;
    return own_fgetc(f);
}
int own_flsbuf(int c, FILE *f) {
    ((Stream *)f)->left = 0;
    return own_fputc(c, f);
}

void own_setbuf(FILE *f, char *p) {
    own_setvbuf(f, p, p ? 0 : 4, 512);
}
wide *own_fgetws(wide *s, int n, FILE *f) {
    int i = 0, c = 0;
    while (i + 1 < n && c != '\n' && (c = own_fgetwc(f)) != 0xffff)
        s[i++] = (wide)c;
    if (n <= 0 || (!i && n > 1))
        return 0;
    s[i] = 0;
    return s;
}
int own_flushall(void) {
    fflush(0);
    return 3;
}
int own_stdio_vfwprintf_s(unsigned long long options, FILE *f, const wide *format, void *locale, va_list list) {
    return __stdio_common_vfwprintf(options, stream(f), format, locale, list);
}
int own_fputws(const wide *s, FILE *f) {
    for (; *s; ++s)
        own_fputwc(*s, f);
    return 0;
}
int own_puts(const char *s) {
    own_fputs(s, __acrt_iob_func(1));
    return own_fputc('\n', __acrt_iob_func(1));
}
int own_putchar(int c) {
    return own_fputc(c, __acrt_iob_func(1));
}
int own_getchar(void) {
    return own_fgetc(__acrt_iob_func(0));
}

// ---- Formats ---------------------------------------------------------------

// Wide text, names and exponents as in the old runtime. The first bit makes a
// buffer that is too small end without a zero.
enum { OLD = 4 | 8 | 16, CUT = 1 };

static int shorter(int count) {
    return count < 0 ? -1 : count;
}
int own_vsnprintf(char *out, size_t n, const char *format, va_list list) {
    return shorter(__stdio_common_vsprintf(OLD | CUT, out, n, format, 0, list));
}
int own_vsprintf(char *out, const char *format, va_list list) {
    return own_vsnprintf(out, (size_t)-1 >> 1, format, list);
}
int own_vsprintf_s(char *out, size_t n, const char *format, va_list list) {
    return __stdio_common_vsprintf_s(OLD, out, n, format, 0, list);
}
int own_vsnprintf_s(char *out, size_t size, size_t n, const char *format, va_list list) {
    return __stdio_common_vsnprintf_s(OLD, out, size, n, format, 0, list);
}
int own_vscprintf(const char *format, va_list list) {
    return __stdio_common_vsprintf(OLD | 2, 0, 0, format, 0, list);
}
int own_vsnwprintf(wide *out, size_t n, const wide *format, va_list list) {
    return shorter(__stdio_common_vswprintf(OLD | CUT, out, n, format, 0, list));
}
int own_vswprintf(wide *out, const wide *format, va_list list) {
    return own_vsnwprintf(out, (size_t)-1 >> 2, format, list);
}
int own_vswprintf_s(wide *out, size_t n, const wide *format, va_list list) {
    return __stdio_common_vswprintf_s(OLD, out, n, format, 0, list);
}
int own_stdio_vsnwprintf_s(unsigned long long options, wide *out, size_t size, size_t n, const wide *format,
                           void *locale, va_list list) {
    if (!out || !size)
        return out || size || n ? (refuse(22), -1) : 0;
    int count = __stdio_common_vswprintf(options | CUT, out, n < size ? n : size, format, locale, list);
    if (count >= 0 && (size_t)count < size) {
        out[count] = 0;
        return count;
    }
    if (n < size) {
        out[n] = 0;
        return -1;
    }
    if (n == (size_t)-1) {
        out[size - 1] = 0;
        return -1;
    }
    *out = 0;
    refuse(34);
    return -1;
}
int own_vsnwprintf_s(wide *out, size_t size, size_t n, const wide *format, va_list list) {
    return own_stdio_vsnwprintf_s(OLD, out, size, n, format, 0, list);
}
int own_vscwprintf(const wide *format, va_list list) {
    return __stdio_common_vswprintf(OLD | 2, 0, 0, format, 0, list);
}
int own_vfprintf(FILE *f, const char *format, va_list list) {
    return __stdio_common_vfprintf(OLD, stream(f), format, 0, list);
}
int own_vfwprintf(FILE *f, const wide *format, va_list list) {
    return __stdio_common_vfwprintf(OLD, stream(f), format, 0, list);
}
int own_vprintf(const char *format, va_list list) {
    return __stdio_common_vfprintf(OLD, __acrt_iob_func(1), format, 0, list);
}
int own_vwprintf(const wide *format, va_list list) {
    return __stdio_common_vfwprintf(OLD, __acrt_iob_func(1), format, 0, list);
}

#define VARIABLE(name, target, parameters, ...) \
    int own_##name parameters {                 \
        va_list list;                           \
        va_start(list, format);                 \
        int result = target(__VA_ARGS__, list); \
        va_end(list);                           \
        return result;                          \
    }
VARIABLE(sprintf, own_vsprintf, (char *out, const char *format, ...), out, format)
VARIABLE(snprintf, own_vsnprintf, (char *out, size_t n, const char *format, ...), out, n, format)
VARIABLE(sprintf_s, own_vsprintf_s, (char *out, size_t n, const char *format, ...), out, n, format)
VARIABLE(snprintf_s, own_vsnprintf_s, (char *out, size_t size, size_t n, const char *format, ...), out, size, n, format)
VARIABLE(scprintf, own_vscprintf, (const char *format, ...), format)
VARIABLE(swprintf, own_vswprintf, (wide * out, const wide *format, ...), out, format)
VARIABLE(snwprintf, own_vsnwprintf, (wide * out, size_t n, const wide *format, ...), out, n, format)
VARIABLE(swprintf_s, own_vswprintf_s, (wide * out, size_t n, const wide *format, ...), out, n, format)
VARIABLE(snwprintf_s, own_vsnwprintf_s, (wide * out, size_t size, size_t n, const wide *format, ...), out, size, n, format)
VARIABLE(scwprintf, own_vscwprintf, (const wide *format, ...), format)
VARIABLE(fprintf, own_vfprintf, (FILE * f, const char *format, ...), f, format)
VARIABLE(fwprintf, own_vfwprintf, (FILE * f, const wide *format, ...), f, format)
VARIABLE(printf, own_vprintf, (const char *format, ...), format)
VARIABLE(wprintf, own_vwprintf, (const wide *format, ...), format)

int own_sscanf(const char *text, const char *format, ...) {
    va_list list;
    va_start(list, format);
    int result = __stdio_common_vsscanf(6, text, (size_t)-1, format, 0, list);
    va_end(list);
    return result;
}
int own_sscanf_s(const char *text, const char *format, ...) {
    va_list list;
    va_start(list, format);
    int result = __stdio_common_vsscanf(7, text, (size_t)-1, format, 0, list);
    va_end(list);
    return result;
}
int own_swscanf(const wide *text, const wide *format, ...) {
    va_list list;
    va_start(list, format);
    int result = __stdio_common_vswscanf(6, text, (size_t)-1, format, 0, list);
    va_end(list);
    return result;
}

// What a folder has. The name of the function says the size of its numbers.
static int missing(void) {
    switch (GetLastError()) {
    case ERROR_NO_MORE_FILES:
    case ERROR_FILE_NOT_FOUND:
    case ERROR_PATH_NOT_FOUND:
        return refuse(2), -1;
    }
    return refuse(22), -1;
}
#define FOUND(suffix, T, Time, Size, W, copy)                                                                    \
    typedef struct {                                                                                             \
        unsigned attributes;                                                                                     \
        Time times[3];                                                                                           \
        Size size;                                                                                               \
        T name[MAX_PATH];                                                                                        \
    } Found##suffix;                                                                                             \
    static void found##suffix(Found##suffix *out, const WIN32_FIND_DATA##W *file) {                              \
        const FILETIME *times[] = {&file->ftCreationTime, &file->ftLastAccessTime, &file->ftLastWriteTime};      \
        out->attributes = file->dwFileAttributes & ~(unsigned)FILE_ATTRIBUTE_NORMAL;                             \
        for (int i = 0; i < 3; ++i) {                                                                            \
            unsigned long long at = (unsigned long long)times[i]->dwHighDateTime << 32 | times[i]->dwLowDateTime; \
            out->times[i] = at ? (Time)((long long)(at / 10000000) - 11644473600ll) : -1;                        \
        }                                                                                                        \
        out->size = (Size)((unsigned long long)file->nFileSizeHigh << 32 | file->nFileSizeLow);                  \
        copy(out->name, (const T *)file->cFileName);                                                             \
    }                                                                                                            \
    HANDLE own_findfirst##suffix(const T *pattern, Found##suffix *out) {                                         \
        WIN32_FIND_DATA##W file;                                                                                 \
        HANDLE search = FindFirstFile##W((const void *)pattern, &file);                                          \
        if (search == INVALID_HANDLE_VALUE)                                                                      \
            missing();                                                                                           \
        else                                                                                                     \
            found##suffix(out, &file);                                                                           \
        return search;                                                                                           \
    }                                                                                                            \
    int own_findnext##suffix(HANDLE search, Found##suffix *out) {                                                \
        WIN32_FIND_DATA##W file;                                                                                 \
        if (!FindNextFile##W(search, &file))                                                                     \
            return missing();                                                                                    \
        found##suffix(out, &file);                                                                               \
        return 0;                                                                                                \
    }
FOUND(32, char, int, unsigned, A, own_strcpy)
FOUND(32i64, char, int, long long, A, own_strcpy)
FOUND(64i32, char, long long, unsigned, A, own_strcpy)
FOUND(64, char, long long, long long, A, own_strcpy)
FOUND(w32, wide, int, unsigned, W, own_wcscpy)
FOUND(w32i64, wide, int, long long, W, own_wcscpy)
FOUND(w64i32, wide, long long, unsigned, W, own_wcscpy)
FOUND(w64, wide, long long, long long, W, own_wcscpy)
int own_findclose(HANDLE search) {
    return FindClose(search) ? 0 : (refuse(22), -1);
}

// The names without a number, where a time has 32 bits.
#define STAT(name, T, number)           \
    BLACK int number(T, void *);        \
    int own_##name(T file, void *out) { \
        return number(file, out);       \
    }
STAT(stat, const char *, _stat32)
STAT(wstat, const wide *, _wstat32)
STAT(fstat, int, _fstat32)
STAT(stati64, const char *, _stat32i64)
STAT(wstati64, const wide *, _wstat32i64)
STAT(fstati64, int, _fstat32i64)

// Writing is all that a mode can allow or not.
#define CHMOD(T, name, W)                                                                       \
    int own_##name(const T *path, int mode) {                                                   \
        DWORD flags = path ? GetFileAttributes##W(path) : INVALID_FILE_ATTRIBUTES;              \
        if (flags == INVALID_FILE_ATTRIBUTES)                                                   \
            return refuse(path ? 2 : 22), -1;                                                   \
        flags &= ~(DWORD)FILE_ATTRIBUTE_READONLY;                                               \
        if (!SetFileAttributes##W(path, mode & 0x80 ? flags : flags | FILE_ATTRIBUTE_READONLY)) \
            return refuse(13), -1;                                                              \
        return 0;                                                                               \
    }
CHMOD(char, chmod, A)
CHMOD(wide, wchmod, W)
int own_umask(int mode) {
    static int mask;
    int before = mask;
    mask = mode & 0x180;
    return before;
}

// ---- Time ------------------------------------------------------------------

// Black has the functions for times of 64 bits. In msvcrt.dll the names
// without a number are for times of 32.
BLACK struct tm *_localtime64(const long long *), *_gmtime64(const long long *);
BLACK long long _mktime64(struct tm *), _mkgmtime64(struct tm *);

struct tm *own_localtime32(const int *time) {
    long long value = time ? *time : -1;
    return _localtime64(&value);
}
struct tm *own_gmtime32(const int *time) {
    long long value = time ? *time : -1;
    return _gmtime64(&value);
}
static int copy_time(int *out, const struct tm *parts) {
    if (!out)
        return refuse(22);
    if (parts)
        own_memmove(out, parts, 9 * sizeof *out);
    else
        own_memset(out, -1, 9 * sizeof *out);
    return parts ? 0 : refuse(22);
}
int own_localtime32_s(int *out, const int *time) {
    return copy_time(out, time ? own_localtime32(time) : 0);
}
int own_gmtime32_s(int *out, const int *time) {
    return copy_time(out, time ? own_gmtime32(time) : 0);
}
int own_mktime32(struct tm *time) {
    long long value = _mktime64(time);
    return value == (int)value ? (int)value : -1;
}
int own_mkgmtime32(struct tm *time) {
    long long value = _mkgmtime64(time);
    return value == (int)value ? (int)value : -1;
}
double own_difftime32(int end, int start) {
    return (double)end - start;
}
char *own_asctime(const int *time) {
    static const char days[] = "SunMonTueWedThuFriSat", months[] = "JanFebMarAprMayJunJulAugSepOctNovDec";
    static char text[32];
    if (!time || (unsigned)time[6] > 6 || (unsigned)time[4] > 11) {
        refuse(22);
        return 0;
    }
    // The older library puts a zero in front of a short day.
    own_sprintf_s(text, sizeof text, universal ? "%.3s %.3s %2d %02d:%02d:%02d %d\n" : "%.3s %.3s %02d %02d:%02d:%02d %d\n",
                  days + time[6] * 3, months + time[4] * 3, time[3], time[2], time[1], time[0], 1900 + time[5]);
    return text;
}
char *own_ctime64(const long long *time) {
    struct tm *parts = time ? _localtime64(time) : 0;
    return parts ? own_asctime((const int *)parts) : 0;
}
char *own_ctime32(const int *time) {
    long long value = time ? *time : -1;
    return own_ctime64(&value);
}
int own_asctime_s(char *out, size_t size, const int *time) {
    const char *text = out && size >= 26 ? own_asctime(time) : 0;
    return text ? own_strcpy_s(out, size, text) : refuse(22);
}
int own_ctime64_s(char *out, size_t size, const long long *time) {
    return own_asctime_s(out, size, time ? (const int *)_localtime64(time) : 0);
}
int own_ctime32_s(char *out, size_t size, const int *time) {
    return own_asctime_s(out, size, time ? (const int *)own_localtime32(time) : 0);
}
char *own_strdate(char *out) {
    SYSTEMTIME now;
    GetLocalTime(&now);
    own_sprintf_s(out, 9, "%02d/%02d/%02d", now.wMonth, now.wDay, now.wYear % 100);
    return out;
}
char *own_strtime(char *out) {
    SYSTEMTIME now;
    GetLocalTime(&now);
    own_sprintf_s(out, 9, "%02d:%02d:%02d", now.wHour, now.wMinute, now.wSecond);
    return out;
}

// Seconds to the west and names, which are these until a program asks for the
// zone of the machine.
long own_timezone = 28800, own_dstbias = -3600;
int own_daylight = 1;
static char zones[2][64] = {"PST", "PDT"};
char *own_tzname[2] = {zones[0], zones[1]};
static int set_zone(void) {
    TIME_ZONE_INFORMATION zone;
    DWORD now = GetTimeZoneInformation(&zone);
    if (now == TIME_ZONE_ID_INVALID)
        return 0;
    long standard = zone.StandardDate.wMonth ? zone.StandardBias : 0;
    own_timezone = 60 * (zone.Bias + standard);
    own_daylight = zone.DaylightDate.wMonth && zone.DaylightBias;
    own_dstbias = own_daylight ? 60 * (zone.DaylightBias - standard) : 0;
    WideCharToMultiByte(CP_ACP, 0, zone.StandardName, -1, zones[0], sizeof *zones, 0, 0);
    WideCharToMultiByte(CP_ACP, 0, zone.DaylightName, -1, zones[1], sizeof *zones, 0, 0);
    return now == TIME_ZONE_ID_DAYLIGHT;
}
void own_tzset(void) {
    set_zone();
}
#define ZONE(T, name)            \
    T *own_p_##name(void) {      \
        return &own_##name;      \
    }                            \
    int own_get_##name(T *out) { \
        if (!out)                \
            return refuse(22);   \
        *out = own_##name;       \
        return 0;                \
    }
ZONE(long, timezone) ZONE(long, dstbias) ZONE(int, daylight)
char **own_p_tzname(void) {
    return own_tzname;
}
int own_get_tzname(size_t *need, char *out, size_t size, int i) {
    if (!need || (!out && size) || (unsigned)i > 1)
        return refuse(22);
    *need = own_strlen(own_tzname[i]) + 1;
    return out ? own_strcpy_s(out, size, own_tzname[i]) : 0;
}

// Thousandths, minutes to the west and whether it is summer behind the seconds.
#define FTIME(T, name)                                                                              \
    int own_##name##_s(T *out) {                                                                    \
        static unsigned long long minute;                                                           \
        static int summer;                                                                          \
        if (!out)                                                                                   \
            return refuse(22);                                                                      \
        FILETIME now;                                                                               \
        GetSystemTimeAsFileTime(&now);                                                              \
        unsigned long long time = (unsigned long long)now.dwHighDateTime << 32 | now.dwLowDateTime; \
        time = time / 10000 - 11644473600000;                                                       \
        if (time / 60000 != minute) {                                                               \
            minute = time / 60000;                                                                  \
            summer = set_zone();                                                                    \
        }                                                                                           \
        short *rest = (short *)(out + 1);                                                           \
        *out = (T)(time / 1000);                                                                    \
        rest[0] = (short)(time % 1000);                                                             \
        rest[1] = (short)(own_timezone / 60);                                                       \
        rest[2] = (short)summer;                                                                    \
        return 0;                                                                                   \
    }                                                                                               \
    void own_##name(T *out) {                                                                       \
        own_##name##_s(out);                                                                        \
    }
FTIME(int, ftime32) FTIME(long long, ftime64)

// ---- The process -----------------------------------------------------------

void own_amsg_exit(int code) {
    (void)code;
    ExitProcess(255);
}
void own_abort(void) {
    abort();
    ExitProcess(3);
}

// Only the program raises a signal here. Black has the handler of abort().
typedef void Action(int);
BLACK Action *signal(int, Action *);
Action *own_signal(int number, Action *handler) {
    enum { KNOWN = 1 << 2 | 1 << 4 | 1 << 8 | 1 << 11 | 1 << 15 | 1 << 21 | 1 << 22 };
    static Action *handlers[32];
    if (number == 6 || number == 22)
        return signal(22, handler);
    if (number < 0 || number > 31 || !(KNOWN >> number & 1)) {
        refuse(22);
        return (Action *)-1;
    }
    Action *before = handlers[number];
    handlers[number] = handler;
    return before;
}
int own_raise(int number) {
    Action *handler = own_signal(number, 0);
    if (handler == (Action *)-1)
        return -1;
    if (!handler)
        ExitProcess(3);
    if (handler == (Action *)1)
        own_signal(number, handler);
    else
        handler(number);
    return 0;
}

// Windows without its command processor.
int own_system(const void *command) {
    return command ? (refuse(2), -1) : 0;
}
void *own_popen(const void *command, const void *mode) {
    refuse(command && mode ? 2 : 22);
    return 0;
}
int own_pclose(void *stream) {
    (void)stream;
    refuse(22);
    return -1;
}

void own_assert(const char *text, const char *file, unsigned line) {
    own_fprintf(__acrt_iob_func(2), "Assertion failed: %s, file %s, line %u\n", text, file, line);
    own_abort();
}
void own_perror(const char *text) {
    const char *error = strerror(*_errno());
    if (text && *text)
        own_fprintf(__acrt_iob_func(2), "%s: ", text);
    own_fprintf(__acrt_iob_func(2), "%s\n", error);
}

// What a program does when there is no memory: 1 is to try again.
typedef int NewHandler(size_t);
static NewHandler *new_handler;
NewHandler *own_query_new_handler(void) {
    return new_handler;
}
NewHandler *own_set_new_handler(NewHandler *function) {
    NewHandler *before = new_handler;
    new_handler = function;
    return before;
}
int own_callnewh(size_t n) {
    NewHandler *function = new_handler;
    if (function && function(n))
        return 1;
    refuse(12);
    return 0;
}

int own_putenv_s(const char *name, const char *value) {
    if (!name || !*name || !value || own_strchr(name, '='))
        return refuse(22);
    SetEnvironmentVariableA(name, *value ? value : 0);
    return 0;
}
int own_putenv(const char *line) {
    size_t n = line ? own_strcspn(line, "=") : 0;
    char *name = n && line[n] ? malloc(n + 1) : 0;
    if (!name)
        return refuse(22), -1;
    own_memmove(name, line, n);
    name[n] = 0;
    own_putenv_s(name, line + n + 1);
    free(name);
    return 0;
}
int own_wputenv_s(const wide *name, const wide *value) {
    if (!name || !*name || !value || own_wcschr(name, '='))
        return refuse(22);
    SetEnvironmentVariableW(name, *value ? value : 0);
    return 0;
}
int own_wputenv(const wide *line) {
    size_t n = line ? own_wcscspn(line, L"=") : 0;
    wide *name = n && line[n] ? malloc(2 * n + 2) : 0;
    if (!name)
        return refuse(22), -1;
    own_memmove(name, line, 2 * n);
    name[n] = 0;
    own_wputenv_s(name, line + n + 1);
    free(name);
    return 0;
}
int own_getenv_s(size_t *need, char *out, size_t size, const char *name) {
    if (!need || !name || (!out && size))
        return refuse(22);
    *need = GetEnvironmentVariableA(name, 0, 0);
    if (out && size)
        *out = 0;
    if (!*need || !out)
        return 0;
    if (*need > size)
        return refuse(34);
    GetEnvironmentVariableA(name, out, size);
    return 0;
}
int own_dupenv_s(char **out, size_t *size, const char *name) {
    size_t need = 0;
    if (!out || !name)
        return refuse(22);
    own_getenv_s(&need, 0, 0, name);
    *out = need ? malloc(need) : 0;
    if (size)
        *size = *out ? need : 0;
    if (!need)
        return 0;
    return *out ? own_getenv_s(&need, *out, need, name) : refuse(12);
}
void own_setusermatherr(void *handler) {
    (void)handler;
}
int own_XcptFilter(int code, void *pointers) {
    (void)code;
    (void)pointers;
    return 0;
}
void own_initterm(void (**first)(void), void (**end)(void)) {
    for (; first < end; ++first)
        if (*first)
            (*first)();
}
int own_initterm_e(int (**first)(void), int (**end)(void)) {
    int code = 0;
    for (; !code && first < end; ++first)
        if (*first)
            code = (*first)();
    return code;
}
static CRITICAL_SECTION locks[48];
void *own_dllonexit(void *function, void ***begin, void ***end) {
    size_t count = (size_t)(*end - *begin);
    void **list = realloc(*begin, (count + 1) * sizeof(void *));
    if (!list)
        return 0;
    list[count] = function;
    *begin = list;
    *end = list + count + 1;
    return function;
}

// Functions to call at the end, the last one first.
typedef void (*Handler)(void);
typedef struct {
    Handler *first, *last, *end;
} Table;
#define EXITS 8

int own_initialize_onexit_table(Table *table) {
    if (!table)
        return -1;
    if (table->first == table->end)
        table->first = table->last = table->end = 0;
    return 0;
}
int own_register_onexit_function(Table *table, Handler function) {
    int code = -1;
    if (!table)
        return code;
    EnterCriticalSection(&locks[EXITS]);
    if (table->last == table->end) {
        size_t count = (size_t)(table->end - table->first);
        size_t room = count + (count == 0 ? 32 : count < 512 ? count : 512);
        Handler *list = realloc(table->first, room * sizeof *list);
        if (list) {
            table->first = list;
            table->last = list + count;
            table->end = list + room;
        }
    }
    if (table->last != table->end) {
        *table->last++ = function;
        code = 0;
    }
    LeaveCriticalSection(&locks[EXITS]);
    return code;
}
int own_execute_onexit_table(Table *table) {
    if (!table)
        return -1;
    EnterCriticalSection(&locks[EXITS]);
    // One of them can register another, which is then the next.
    while (table->last != table->first) {
        Handler function = *--table->last;
        if (function)
            function();
    }
    Handler *list = table->first;
    table->first = table->last = table->end = 0;
    LeaveCriticalSection(&locks[EXITS]);
    free(list);
    return 0;
}

long own_time(long *out) {
    long now = (long)_time64(0);
    if (out)
        *out = now;
    return now;
}

void own_lock(int i) {
    EnterCriticalSection(&locks[i]);
}
void own_unlock(int i) {
    LeaveCriticalSection(&locks[i]);
}

void *own_new(size_t n) {
    return malloc(n ? n : 1);
}
void own_delete(void *p) {
    free(p);
}
void __thiscall own_type_info_destroy(void *type) {
    (void)type;
}
char *own_unDName(char *out, const char *name, int size, void *(*get)(size_t), void (*put)(void *), unsigned flags) {
    (void)put;
    (void)flags;
    size_t n = own_strlen(name) + 1;
    if (!out) {
        out = get(n);
        size = (int)n;
    }
    if (out)
        own_strncpy_s(out, (size_t)size, name, (size_t)-1);
    return out;
}
void *own_bsearch(const void *key, const void *base, size_t n, size_t width, Compare *compare) {
    const u8 *low = base;
    while (n) {
        const u8 *middle = low + n / 2 * width;
        int order = compare(key, middle);
        if (!order)
            return (void *)middle;
        if (order > 0) {
            low = middle + width;
            n -= n / 2 + 1;
        } else
            n /= 2;
    }
    return 0;
}
void own_qsort(void *base, size_t n, size_t width, Compare *compare) {
    entry(base, n, width, compare);
}

// These hand something of the program to its comparison.
typedef int CompareWith(void *, const void *, const void *);
void *own_bsearch_s(const void *key, const void *base, size_t n, size_t width, CompareWith *compare, void *with) {
    const u8 *low = base;
    while (n) {
        const u8 *middle = low + n / 2 * width;
        int order = compare(with, key, middle);
        if (!order)
            return (void *)middle;
        if (order > 0) {
            low = middle + width;
            n -= n / 2 + 1;
        } else
            n /= 2;
    }
    return 0;
}
void own_qsort_s(void *base, size_t n, size_t width, CompareWith *compare, void *with) {
    u8 *a = base;
    // A heap, whose largest goes behind it each time.
    for (size_t start = n / 2; n > 1;) {
        if (start)
            --start;
        else
            swap(a, a + --n * width, width);
        for (size_t at = start, next; (next = 2 * at + 1) < n; at = next) {
            if (next + 1 < n && compare(with, a + next * width, a + (next + 1) * width) < 0)
                ++next;
            if (compare(with, a + at * width, a + next * width) >= 0)
                break;
            swap(a + at * width, a + next * width, width);
        }
    }
}
void *own_lfind(const void *key, const void *base, const unsigned *n, unsigned width, Compare *compare) {
    const u8 *p = base;
    for (unsigned i = 0; i < *n; ++i, p += width)
        if (!compare(key, p))
            return (void *)p;
    return 0;
}
void *own_lsearch(const void *key, void *base, unsigned *n, unsigned width, Compare *compare) {
    void *found = own_lfind(key, base, n, width, compare);
    return found ? found : own_memmove((u8 *)base + (*n)++ * width, key, width);
}

void *own_recalloc(void *p, size_t n, size_t width) {
    size_t before = p ? _msize(p) : 0, size;
    if (__builtin_mul_overflow(n, width, &size)) {
        refuse(12);
        return 0;
    }
    u8 *out = realloc(p, size);
    if (out && size > before)
        own_memset(out + before, 0, size - before);
    return out;
}
int own_heapchk(void) {
    return -2;
}
int own_heapmin(void) {
    return 0;
}

// ---- Numbers ---------------------------------------------------------------

// How the program was started. These lists have pointers, so Black cannot make
// them for a 32-bit program.
int own_argc;
char **own_argv, **own_environ, **own_initenv;
wide **own_wargv, **own_wenviron, **own_winitenv;

// Backslashes only mean something in front of a quote: each pair is one of
// them, and what is left of an odd number makes the quote a character.
#define ARGUMENTS(T, name, list, line)                                                                           \
    int own_configure_##name##_argv(int mode) {                                                                  \
        const T *p = line();                                                                                     \
        size_t length = 0;                                                                                       \
        while (p[length])                                                                                        \
            ++length;                                                                                            \
        T **next = mode ? malloc((length / 2 + 3) * sizeof(T *) + (length + 2) * sizeof(T)) : 0;                 \
        if (!next)                                                                                               \
            return mode ? 12 : 0;                                                                                \
        T *out = (T *)(next + length / 2 + 3);                                                                   \
        list = next;                                                                                             \
        *next++ = out;                                                                                           \
        int quoted = 0;                                                                                          \
        for (; *p && (quoted || (*p != ' ' && *p != '\t')); ++p) {                                               \
            if (*p == '"')                                                                                       \
                quoted = !quoted;                                                                                \
            else                                                                                                 \
                *out++ = *p;                                                                                     \
        }                                                                                                        \
        *out++ = 0;                                                                                              \
        for (;;) {                                                                                               \
            while (*p == ' ' || *p == '\t')                                                                      \
                ++p;                                                                                             \
            if (!*p)                                                                                             \
                break;                                                                                           \
            *next++ = out;                                                                                       \
            for (quoted = 0;; ++p) {                                                                             \
                size_t slashes = 0;                                                                              \
                for (; *p == '\\'; ++p)                                                                          \
                    ++slashes;                                                                                   \
                int literal = 1;                                                                                 \
                if (*p == '"') {                                                                                 \
                    if (slashes % 2 == 0) {                                                                      \
                        if (quoted && p[1] == '"')                                                               \
                            ++p;                                                                                 \
                        else {                                                                                   \
                            literal = 0;                                                                         \
                            quoted = !quoted;                                                                    \
                        }                                                                                        \
                    }                                                                                            \
                    slashes /= 2;                                                                                \
                }                                                                                                \
                while (slashes--)                                                                                \
                    *out++ = '\\';                                                                               \
                if (!*p || (!quoted && (*p == ' ' || *p == '\t')))                                               \
                    break;                                                                                       \
                if (literal)                                                                                     \
                    *out++ = *p;                                                                                 \
            }                                                                                                    \
            *out++ = 0;                                                                                          \
        }                                                                                                        \
        *next = 0;                                                                                               \
        own_argc = (int)(next - list);                                                                           \
        return 0;                                                                                                \
    }
ARGUMENTS(char, narrow, own_argv, GetCommandLineA)
ARGUMENTS(wide, wide, own_wargv, (const wide *)GetCommandLineW)

// Without the folders of the drives, whose names begin with a sign.
#define ENVIRONMENT(T, name, list, length, open, close)                                                          \
    int own_initialize_##name##_environment(void) {                                                              \
        T *block = list ? 0 : (T *)open();                                                                       \
        if (!block)                                                                                              \
            return list ? 0 : -1;                                                                                \
        size_t size = 0, lines = 0;                                                                              \
        for (size_t n; (n = length(block + size)); size += n + 1)                                                \
            ++lines;                                                                                             \
        T **next = malloc((lines + 1) * sizeof(T *) + size * sizeof(T)), **all = next;                           \
        if (all) {                                                                                               \
            T *text = own_memmove(next + lines + 1, block, size * sizeof(T));                                    \
            for (size_t at = 0; at < size; at += length(text + at) + 1)                                          \
                if (text[at] != '=')                                                                             \
                    *next++ = text + at;                                                                         \
            *next = 0;                                                                                           \
        }                                                                                                        \
        close(block);                                                                                            \
        list = all;                                                                                              \
        return all ? 0 : -1;                                                                                     \
    }                                                                                                            \
    T ***own_p__##name##_environ(void) {                                                                         \
        own_initialize_##name##_environment();                                                                   \
        return &list;                                                                                            \
    }                                                                                                            \
    T **own_get_initial_##name##_environment(void) {                                                             \
        return *own_p__##name##_environ();                                                                       \
    }
ENVIRONMENT(char, narrow, own_environ, own_strlen, GetEnvironmentStringsA, FreeEnvironmentStringsA)
ENVIRONMENT(wide, wide, own_wenviron, own_wcslen, GetEnvironmentStringsW, FreeEnvironmentStringsW)

// The older way to ask for all of it, of msvcrt.dll.
int own_getmainargs(int *n, char ***list, char ***all, int wildcards, const int *mode) {
    (void)wildcards;
    int code = own_configure_narrow_argv(1);
    *n = own_argc;
    *list = own_argv;
    *all = own_get_initial_narrow_environment();
    if (mode)
        _set_new_mode(*mode);
    return code;
}
int own_wgetmainargs(int *n, wide ***list, wide ***all, int wildcards, const int *mode) {
    (void)wildcards;
    int code = own_configure_wide_argv(1);
    *n = own_argc;
    *list = own_wargv;
    *all = own_get_initial_wide_environment();
    if (mode)
        _set_new_mode(*mode);
    return code;
}

void own_set_app_type(int type) {
    (void)type;
}
int own_set_new_mode(int mode) {
    return _set_new_mode(mode);
}
// Locales here are of the process. This only remembers what it was told.
int own_configthreadlocale(int mode) {
    static int now = 2;
    int before = now;
    if (mode == 1 || mode == 2)
        now = mode;
    return mode >= -1 && mode <= 2 ? before : (refuse(22), -1);
}

static struct {
    const char *decimal, *thousands, *grouping, *international, *symbol, *money[3], *positive, *negative;
    char formats[8];
    const wide *wide[8];
} conventions;

void *own_localeconv(void) {
    static const wide point[] = {'.', 0};
    // All the texts are empty but one, and the numbers say that there is none.
    const char **text = &conventions.decimal;
    for (int i = 0; i < 10; ++i)
        text[i] = i ? "" : ".";
    for (int i = 0; i < 8; ++i)
        conventions.wide[i] = i ? point + 1 : point;
    if (!conventions.formats[0])
        own_memset(conventions.formats, 127, 8);
    return &conventions;
}
int own_initialize_lconv_for_unsigned_char(void) {
    own_memset(conventions.formats, 255, 8);
    return __initialize_lconv_for_unsigned_char();
}

// One name for each category, which Black has at addresses of 64 bits.
const wide **own_locale_names(void) {
    static const wide *names[6];
    const unsigned long long *list = ___lc_locale_name_func();
    for (int i = 0; i < 6; ++i)
        names[i] = (const wide *)(size_t)list[i];
    return names;
}

double own_HUGE = __builtin_inf();
int own_adjust_fdiv, own_fmode, own_commode, own_lc_codepage, own_mb_cur_max = 1;
char *own_acmdln;
wide *own_wcmdln;
unsigned own_osver = 19045, own_winver = 0xa00, own_winmajor = 10, own_winminor;

// The same data for a program that asks where it is.
#define ADDRESS(T, name)                                                                                         \
    T *own_p_##name(void) {                                                                                      \
        return &own_##name;                                                                                      \
    }
ADDRESS(char *, acmdln) ADDRESS(wide *, wcmdln) ADDRESS(int, commode) ADDRESS(int, fmode) ADDRESS(int, mb_cur_max)
ADDRESS(unsigned, osver) ADDRESS(unsigned, winver) ADDRESS(unsigned, winmajor) ADDRESS(unsigned, winminor)
ADDRESS(const wide *, pctype) ADDRESS(const wide *, pwctype) ADDRESS(int, argc) ADDRESS(char **, argv)
ADDRESS(wide **, wargv) ADDRESS(char **, initenv) ADDRESS(wide **, winitenv)

int own_set_fmode(int mode) {
    int code = _set_fmode(mode);
    if (!code)
        own_fmode = told = mode;
    return code;
}
int own_get_fmode(int *mode) {
    if (!mode)
        return refuse(22);
    *mode = own_fmode;
    return 0;
}

// Rounded as the program told the processor to.
double own_rint(double v) {
    __asm__("frndint" : "+t"(v));
    return v;
}
float own_rintf(float v) {
    return (float)own_rint(v);
}
int own_lrint(double v) {
    return _mm_cvtsd_si32(_mm_set_sd(v));
}
int own_lrintf(float v) {
    return own_lrint(v);
}
long long own_llrint(double v) {
    long long whole;
    __asm__("fistpll %0" : "=m"(whole) : "t"(v) : "st");
    return whole;
}
long long own_llrintf(float v) {
    return own_llrint(v);
}
static double root(double v) {
    return _mm_cvtsd_f64(_mm_sqrt_sd(_mm_set_sd(0), _mm_set_sd(v)));
}
double own_hypot(double x, double y) {
    x = __builtin_fabs(x), y = __builtin_fabs(y);
    if (x == __builtin_inf() || y == __builtin_inf())
        return __builtin_inf();
    // The squares are out of range before the result is.
    double big = x > y ? x : y, scale = big > 1e150 ? 0x1p-600 : big < 1e-150 ? 0x1p600 : 1;
    x *= scale, y *= scale;
    return root(x * x + y * y) / scale;
}
float own_hypotf(float x, float y) {
    return (float)own_hypot(x, y);
}
double own_cbrt(double v) {
    double a = __builtin_fabs(v), x;
    if (!a || a != a || a == __builtin_inf())
        return v;
    x = pow(a, 1. / 3);
    x -= (x - a / (x * x)) / 3;
    return v < 0 ? -x : x;
}
float own_cbrtf(float v) {
    return (float)own_cbrt(v);
}
double own_acosh(double v) {
    double t = v - 1;
    return v > 1e150 ? log(v) + 0.69314718055994530942 : log1p(t + root(2 * t + t * t));
}
float own_acoshf(float v) {
    return (float)own_acosh(v);
}
double own_atanh(double v) {
    return log1p(2 * v / (1 - v)) / 2;
}
float own_atanhf(float v) {
    return (float)own_atanh(v);
}
double own_fdim(double x, double y) {
    return x <= y ? 0 : x - y;
}
float own_fdimf(float x, float y) {
    return x <= y ? 0 : x - y;
}
int own_abs(int v) {
    return v < 0 ? (int)(0u - (unsigned)v) : v;
}
long long own_llabs(long long v) {
    return v < 0 ? (long long)(0ull - (unsigned long long)v) : v;
}
typedef struct {
    int whole, rest;
} Division;
Division own_div(int a, int b) {
    return (Division){a / b, a % b};
}
unsigned own_rotl(unsigned v, int n) {
    return v << (n & 31) | v >> (-n & 31);
}
unsigned own_rotr(unsigned v, int n) {
    return own_rotl(v, -n);
}
unsigned long long own_rotl64(unsigned long long v, int n) {
    return v << (n & 63) | v >> (-n & 63);
}
unsigned long long own_rotr64(unsigned long long v, int n) {
    return own_rotl64(v, -n);
}
unsigned short own_byteswap_ushort(unsigned short v) {
    return (unsigned short)(v << 8 | v >> 8);
}
unsigned own_byteswap_ulong(unsigned v) {
    return __builtin_bswap32(v);
}
unsigned long long own_byteswap_uint64(unsigned long long v) {
    return __builtin_bswap64(v);
}

int own_finite(double v) {
    union {
        double v;
        u32 w[2];
    } u = {v};
    return (u.w[1] & 0x7ff00000) != 0x7ff00000;
}
int own_isnan(double v) {
    return v != v;
}
int own_fpclass(double v) {
    union {
        double v;
        u32 w[2];
    } u = {v};
    u32 exponent = u.w[1] >> 20 & 0x7ff, high = u.w[1] & 0xfffff;
    int negative = (int)(u.w[1] >> 31);
    if (exponent == 0x7ff) {
        if (high | u.w[0])
            return high & 0x80000 ? 2 : 1;
        return negative ? 4 : 0x200;
    }
    if (exponent)
        return negative ? 8 : 0x100;
    if (high | u.w[0])
        return negative ? 0x10 : 0x80;
    return negative ? 0x20 : 0x40;
}

// The same question of <math.h>. The answers are the FP_ values.
short own_dclass(double v) {
    switch (own_fpclass(v)) {
    case 1:
    case 2:
        return 2;
    case 4:
    case 0x200:
        return 1;
    case 8:
    case 0x100:
        return -1;
    case 0x10:
    case 0x80:
        return -2;
    }
    return 0;
}
short own_dtest(const double *v) {
    return own_dclass(*v);
}
short own_fdtest(const float *v) {
    union {
        float v;
        u32 w;
    } u = {*v};
    u32 exponent = u.w >> 23 & 0xff, low = u.w & 0x7fffff;
    if (exponent == 0xff)
        return low ? 2 : 1;
    return exponent ? -1 : low ? -2 : 0;
}
short own_fdclass(float v) {
    return own_fdtest(&v);
}
int own_dsign(double v) {
    return __builtin_signbit(v) ? 0x8000 : 0;
}
int own_fdsign(float v) {
    return __builtin_signbit(v) ? 0x8000 : 0;
}

// The names of the control bits are not the bits of the processor.
static const struct {
    unsigned name, bit;
} controls[] = {{0x10, 1}, {8, 4}, {4, 8}, {2, 0x10}, {1, 0x20}, {0x80000, 2}, {0x100, 0x400}, {0x200, 0x800}};

static unsigned control(unsigned value, unsigned mask) {
    unsigned short word;
    unsigned vector, now = 0;
    __asm__ volatile("fnstcw %0" : "=m"(word));
    for (int i = 0; i < 8; ++i)
        if (word & controls[i].bit)
            now |= controls[i].name;
    switch (word & 0x300) {
    case 0x200:
        now |= 0x10000;
        break;
    case 0:
        now |= 0x20000;
        break;
    }
    if (!mask)
        return now;
    now = (now & ~mask) | (value & mask);
    word &= ~0xf3f;
    for (int i = 0; i < 8; ++i)
        if (now & controls[i].name)
            word |= controls[i].bit;
    word |= (now & 0x30000) == 0x20000 ? 0 : (now & 0x30000) == 0x10000 ? 0x200 : 0x300;
    __asm__ volatile("fldcw %0" : : "m"(word));
    vector = (_mm_getcsr() & ~0x7f80u) | (word & 0x3fu) << 7 | (word & 0xc00u) << 3;
    _mm_setcsr(vector);
    return now;
}
unsigned own_control87(unsigned value, unsigned mask) {
    return control(value, mask);
}
unsigned own_controlfp(unsigned value, unsigned mask) {
    return control(value, mask & ~0x80000u);
}
int own_controlfp_s(unsigned *now, unsigned value, unsigned mask) {
    unsigned result = own_controlfp(value, mask);
    if (now)
        *now = result;
    return 0;
}
static unsigned status(int clear) {
    unsigned short word;
    unsigned names = 0, vector = _mm_getcsr();
    __asm__ volatile("fnstsw %0" : "=m"(word));
    unsigned bits = word | (vector & 0x3f);
    for (int i = 0; i < 6; ++i)
        if (bits & controls[i].bit)
            names |= controls[i].name;
    if (clear) {
        __asm__ volatile("fnclex");
        _mm_setcsr(vector & ~0x3fu);
    }
    return names;
}
unsigned own_clearfp(void) {
    return status(1);
}
unsigned own_statusfp(void) {
    return status(0);
}
void own_fpreset(void) {
    unsigned short word = 0x27f;
    __asm__ volatile("fninit; fldcw %0" : : "m"(word));
    _mm_setcsr(0x1f80);
}

// These take their operands from the register stack and leave the result there.
#define ONE(name)                                                                            \
    __asm__(".globl _own_CI" #name "\n_own_CI" #name ":\n"                                   \
            "subl $12, %esp\n fstpl (%esp)\n call *__imp__" #name "\n addl $12, %esp\n ret");
#define TWO(name)                                                                            \
    __asm__(".globl _own_CI" #name "\n_own_CI" #name ":\n"                                   \
            "subl $20, %esp\n fstpl 8(%esp)\n fstpl (%esp)\n call *__imp__" #name "\n addl $20, %esp\n ret");
ONE(sin) ONE(cos) ONE(tan) ONE(asin) ONE(acos) ONE(atan) ONE(sinh) ONE(cosh) ONE(tanh) ONE(exp) ONE(log) ONE(log10)
TWO(atan2) TWO(pow) TWO(fmod)
__asm__(".globl _own_CIsqrt\n_own_CIsqrt:\n fsqrt\n ret");
// The ones that Visual Studio 2015 and later call have them in vector registers.
#define VECTOR(name)                                                                                             \
    __asm__(".globl _own_libm_" #name "\n_own_libm_" #name ":\n"                                                 \
            "subl $12, %esp\n movsd %xmm0, (%esp)\n call *__imp__" #name                                         \
            "\n fstpl (%esp)\n movsd (%esp), %xmm0\n addl $12, %esp\n ret");
VECTOR(sin) VECTOR(cos) VECTOR(tan) VECTOR(asin) VECTOR(acos) VECTOR(atan) VECTOR(exp) VECTOR(log) VECTOR(log10)
__asm__(".globl _own_libm_pow\n_own_libm_pow:\n"
        "subl $20, %esp\n movsd %xmm0, (%esp)\n movsd %xmm1, 8(%esp)\n call *__imp__pow\n"
        "fstpl (%esp)\n movsd (%esp), %xmm0\n addl $20, %esp\n ret");
__asm__(".globl _own_libm_sqrt\n_own_libm_sqrt:\n sqrtsd %xmm0, %xmm0\n ret");
// A whole number in EDX and EAX, without its fraction.
__asm__(".globl _own_ftol\n_own_ftol:\n"
        "subl $12, %esp\n fnstcw (%esp)\n movzwl (%esp), %eax\n orl $0xc00, %eax\n movl %eax, 4(%esp)\n"
        "fldcw 4(%esp)\n fistpll 4(%esp)\n fldcw (%esp)\n movl 4(%esp), %eax\n movl 8(%esp), %edx\n"
        "addl $12, %esp\n ret");
// Keeps the compiler from dropping the imports that only the code above names.
void *const keep[] = {sin, cos, tan, asin, acos, atan, sinh, cosh, tanh, exp, log, log10, atan2, pow, fmod};

// ---- Exceptions of C: __try ------------------------------------------------

typedef EXCEPTION_REGISTRATION_RECORD Registration;
typedef int Filter(void);

// Runs a part of a function with the frame of that function.
int in_frame(void *code, void *frame);
__asm__(".globl _in_frame\n_in_frame:\n"
        "pushl %ebp\n pushl %ebx\n pushl %esi\n pushl %edi\n"
        "movl 20(%esp), %eax\n movl 24(%esp), %ebp\n call *%eax\n"
        "popl %edi\n popl %esi\n popl %ebx\n popl %ebp\n ret");

typedef struct {
    int previous;
    void *filter, *handler;
} Scope;
typedef struct {
    Registration link;
    u32 scopes;
    int level;
    u32 frame;
} Try;

static void unwind_to(void *registration, EXCEPTION_RECORD *record) {
    // The function keeps no register over the call.
    __asm__ volatile("pushl %%ebx\n pushl %%esi\n pushl %%edi\n pushl %%ebp\n"
                     "pushl $0\n pushl %1\n pushl $1f\n pushl %0\n call *__imp__RtlUnwind@16\n1:\n"
                     "popl %%ebp\n popl %%edi\n popl %%esi\n popl %%ebx"
                     : "+a"(registration), "+c"(record)
                     :
                     : "edx", "memory", "cc");
}
void own_global_unwind2(void *registration) {
    unwind_to(registration, 0);
}

static void finish_scopes(Try *at, const Scope *scopes, int level, int none) {
    while (at->level != none && at->level != level) {
        const Scope *scope = &scopes[at->level];
        at->level = scope->previous;
        if (!scope->filter)
            in_frame(scope->handler, &at->frame);
    }
}
void own_local_unwind2(Try *at, int level) {
    finish_scopes(at, (const Scope *)at->scopes, level, -1);
}
void own_local_unwind4(u32 *cookie, Try *at, int level) {
    finish_scopes(at, (const Scope *)((at->scopes ^ *cookie) + 16), level, -2);
}

static int search_scopes(EXCEPTION_RECORD *record, Try *at, CONTEXT *context, const Scope *scopes, int none) {
    if (record->ExceptionFlags & 6) {
        finish_scopes(at, scopes, none, none);
        return ExceptionContinueSearch;
    }
    EXCEPTION_POINTERS pointers = {record, context};
    // The filters read this address through their frame.
    __asm__ volatile("movl %0, -4(%1)" : : "r"(&pointers), "r"(at) : "memory");
    for (int level = at->level; level != none; level = scopes[level].previous) {
        const Scope *scope = &scopes[level];
        if (!scope->filter)
            continue;
        int answer = in_frame(scope->filter, &at->frame);
        if (answer < 0)
            return ExceptionContinueExecution;
        if (answer > 0) {
            unwind_to(at, record);
            finish_scopes(at, scopes, level, none);
            at->level = scope->previous;
            // Takes its stack pointer from the frame and does not come back.
            in_frame(scope->handler, &at->frame);
        }
    }
    return ExceptionContinueSearch;
}
int own_except_handler3(EXCEPTION_RECORD *record, Try *at, CONTEXT *context, void *dispatcher) {
    (void)dispatcher;
    return search_scopes(record, at, context, (const Scope *)at->scopes, -1);
}
int own_except_handler4_common(u32 *cookie, void __fastcall (*check)(u32), EXCEPTION_RECORD *record, Try *at,
                               CONTEXT *context, void *dispatcher) {
    (void)dispatcher;
    const int *table = (const int *)(at->scopes ^ *cookie);
    u8 *frame = (u8 *)&at->frame;
    if (table[0] != -2)
        check(*(u32 *)(frame + table[0]) ^ (u32)(frame + table[1]));
    check(*(u32 *)(frame + table[2]) ^ (u32)(frame + table[3]));
    return search_scopes(record, at, context, (const Scope *)(table + 4), -2);
}

// EBP, EBX, EDI, ESI, ESP, EIP, the registration, its level and a mark.
__asm__(".globl _own_setjmp3\n_own_setjmp3:\n"
        "movl 4(%esp), %edx\n movl %ebp, (%edx)\n movl %ebx, 4(%edx)\n movl %edi, 8(%edx)\n movl %esi, 12(%edx)\n"
        "movl %esp, 16(%edx)\n movl (%esp), %eax\n movl %eax, 20(%edx)\n"
        "movl %fs:0, %eax\n movl %eax, 24(%edx)\n movl $-1, 28(%edx)\n movl $0x56433230, 32(%edx)\n"
        "movl $0, 36(%edx)\n cmpl $-1, %eax\n je 1f\n"
        "movl 8(%esp), %ecx\n testl %ecx, %ecx\n je 2f\n"
        "movl 12(%esp), %eax\n movl %eax, 36(%edx)\n decl %ecx\n je 2f\n"
        "movl 16(%esp), %eax\n movl %eax, 28(%edx)\n jmp 1f\n"
        "2: movl 12(%eax), %eax\n movl %eax, 28(%edx)\n"
        "1: xorl %eax, %eax\n ret");
void jump(u32 *buffer, int value) __attribute__((noreturn));
__asm__(".globl _jump\n_jump:\n"
        "movl 4(%esp), %edx\n movl 8(%esp), %eax\n movl (%edx), %ebp\n movl 4(%edx), %ebx\n movl 8(%edx), %edi\n"
        "movl 12(%edx), %esi\n movl 16(%edx), %esp\n addl $4, %esp\n jmp *20(%edx)");
static Registration *registration(void) {
    Registration *first;
    __asm__("movl %%fs:0, %0" : "=r"(first));
    return first;
}
void own_longjmp(u32 *buffer, int value) {
    Registration *target = (Registration *)buffer[6];
    if (registration() != target)
        unwind_to(target, 0);
    if (target != (Registration *)-1) {
        if (buffer[9])
            ((void __stdcall (*)(u32 *))buffer[9])(buffer);
        else if (((Try *)target)->scopes && (void *)target->Handler == (void *)own_except_handler3)
            own_local_unwind2((Try *)target, (int)buffer[7]);
    }
    jump(buffer, value ? value : 1);
}

// ---- Exceptions of C++ -----------------------------------------------------

enum { CPP = 0xe06d7363, MAGIC = 0x19930520 };

typedef struct {
    void *table;
    char *plain;
    char name[1];
} Type;
typedef struct {
    int previous;
    void *handler;
} Unwind;
typedef struct {
    u32 flags;
    const Type *type;
    int offset;
    void *handler;
} Catch;
typedef struct {
    int first, last, highest, count;
    const Catch *catches;
} Block;
typedef struct {
    u32 magic;
    int states;
    const Unwind *unwinds;
    int count;
    const Block *blocks;
    int points;
    void *map, *expected;
    int flags;
} Info;
typedef struct {
    u32 flags;
    const Type *type;
    int offset, table, entry;
    u32 size;
    void *copy;
} Catchable;
typedef struct {
    u32 flags;
    void __thiscall (*destroy)(void *);
    void *handler;
    const struct {
        int count;
        const Catchable *types[1];
    } *types;
} Throw;
typedef struct {
    Registration link;
    int state;
    u32 frame;
} Function;

// The exceptions whose handler runs, the newest first. One list per thread.
typedef struct Caught {
    Registration link;
    struct Caught *next;
    EXCEPTION_RECORD record;
    Function *function;
    const Info *info;
    const Block *block;
    // Where the function keeps its stack pointer. A handler with a block of
    // its own writes there.
    u32 stack;
} Caught;
static DWORD slot;

void __stdcall own_CxxThrowException(void *object, const Throw *type) {
    ULONG_PTR words[] = {MAGIC, (ULONG_PTR)object, (ULONG_PTR)type};
    RaiseException(CPP, 1, 3, words);
}

static void destroy(const EXCEPTION_RECORD *record) {
    if (record->ExceptionCode != CPP)
        return;
    const Throw *type = (const Throw *)record->ExceptionInformation[2];
    if (type && type->destroy)
        type->destroy((void *)record->ExceptionInformation[1]);
}

static void finish_states(Function *at, const Info *info, int state) {
    while (at->state != state && at->state >= 0 && at->state < info->states) {
        const Unwind *step = &info->unwinds[at->state];
        at->state = step->previous;
        if (step->handler)
            in_frame(step->handler, &at->frame);
    }
}

static void *base_of(const Catchable *type, void *object) {
    u8 *p = object;
    if (!p)
        return 0;
    if (type->table >= 0) {
        int *offsets = *(int **)(p + type->table);
        p += type->table + *(int *)((u8 *)offsets + type->entry);
    }
    return p + type->offset;
}

static const Catchable *matching(const Throw *thrown, const Catch *wanted) {
    for (int i = 0; i < thrown->types->count; ++i) {
        const Catchable *type = thrown->types->types[i];
        if (type->type != wanted->type && own_strcmp(type->type->name, wanted->type->name))
            continue;
        if (thrown->flags & ~wanted->flags & 3)
            continue; // const or volatile
        return type;
    }
    return 0;
}

static void copy_object(Function *at, const Catch *wanted, const Catchable *type, void *object) {
    if (!type || !wanted->offset)
        return;
    void **to = (void **)((u8 *)&at->frame + wanted->offset);
    if (wanted->flags & 8)
        *to = base_of(type, object);
    else if (type->flags & 1) {
        own_memmove(to, object, type->size);
        if (type->size == 4)
            *to = base_of(type, *to);
    } else if (!type->copy)
        own_memmove(to, base_of(type, object), type->size);
    else if (type->flags & 4)
        ((void __thiscall (*)(void *, void *, int))type->copy)(to, base_of(type, object), 1);
    else
        ((void __thiscall (*)(void *, void *))type->copy)(to, base_of(type, object));
}

static int search_blocks(EXCEPTION_RECORD *record, Function *at, const Info *info);

// Stands for the function while one of its handlers runs.
static int __cdecl caught_handler(EXCEPTION_RECORD *record, Caught *caught, CONTEXT *context, void *dispatcher) {
    (void)context;
    (void)dispatcher;
    if (!(record->ExceptionFlags & 6))
        return search_blocks(record, caught->function, caught->info);
    TlsSetValue(slot, caught->next);
    ((u32 *)caught->function)[-1] = caught->stack;
    if (record->ExceptionCode != CPP || record->ExceptionInformation[1] != caught->record.ExceptionInformation[1])
        destroy(&caught->record);
    return ExceptionContinueSearch;
}

static void leave(Function *at, u32 stack, void *next) __attribute__((noreturn));
static void leave(Function *at, u32 stack, void *next) {
    __asm__ volatile("movl %0, %%esp\n movl %1, %%ebp\n jmp *%2" : : "a"(stack), "c"(&at->frame), "d"(next));
    __builtin_unreachable();
}

static void enter(EXCEPTION_RECORD *record, Function *at, const Info *info, const Block *block, const Catch *wanted,
                  const Catchable *type) {
    Caught caught = {.record = *record, .function = at, .info = info, .block = block};
    // The handlers of this function that the new one is part of go on after it.
    Caught *around = TlsGetValue(slot);
    while (around && around->function == at &&
           !(block->first > around->block->last && block->last <= around->block->highest))
        around = around->next;
    unwind_to(around && around->function == at ? (void *)around : at, record);
    // Handlers that ended just now have put it back.
    caught.stack = ((volatile u32 *)at)[-1];
    copy_object(at, wanted, type, (void *)record->ExceptionInformation[1]);
    finish_states(at, info, block->first);
    at->state = block->last + 1;
    caught.next = TlsGetValue(slot);
    TlsSetValue(slot, &caught);
    caught.link.Handler = (void *)caught_handler;
    caught.link.Next = registration();
    __asm__ volatile("movl %0, %%fs:0" : : "r"(&caught.link) : "memory");
    void *next = (void *)in_frame(wanted->handler, &at->frame);
    __asm__ volatile("movl %0, %%fs:0" : : "r"(caught.link.Next) : "memory");
    TlsSetValue(slot, caught.next);
    ((u32 *)at)[-1] = caught.stack;
    destroy(&caught.record);
    leave(at, caught.stack, next);
}

static int search_blocks(EXCEPTION_RECORD *record, Function *at, const Info *info) {
    const Throw *thrown = 0;
    if (record->ExceptionCode == CPP) {
        if (!record->ExceptionInformation[2]) {
            const Caught *last = TlsGetValue(slot);
            if (!last)
                own_abort();
            // `throw` alone goes on with the exception that is being handled.
            if (last->record.ExceptionCode == CPP)
                for (int i = 0; i < 3; ++i)
                    record->ExceptionInformation[i] = last->record.ExceptionInformation[i];
        }
        thrown = (const Throw *)record->ExceptionInformation[2];
    } else if ((info->magic & 0x1fffffff) >= MAGIC + 2 && info->flags & 1)
        return ExceptionContinueSearch;
    for (int i = 0; i < info->count; ++i) {
        const Block *block = &info->blocks[i];
        if (at->state < block->first || at->state > block->last)
            continue;
        for (int k = 0; k < block->count; ++k) {
            const Catch *wanted = &block->catches[k];
            const Catchable *type = 0;
            if (wanted->type && wanted->type->name[0] && !(thrown && (type = matching(thrown, wanted))))
                continue;
            enter(record, at, info, block, wanted, type);
        }
    }
    return ExceptionContinueSearch;
}

int frame_handler(EXCEPTION_RECORD *record, Function *at, CONTEXT *context, void *dispatcher, const Info *info) {
    (void)context;
    (void)dispatcher;
    if (record->ExceptionFlags & 6) {
        finish_states(at, info, -1);
        return ExceptionContinueSearch;
    }
    return info->count ? search_blocks(record, at, info) : ExceptionContinueSearch;
}
// The description of the function comes in EAX.
__asm__(".globl _own_CxxFrameHandler\n_own_CxxFrameHandler:\n"
        "pushl %eax\n pushl 20(%esp)\n pushl 20(%esp)\n pushl 20(%esp)\n pushl 20(%esp)\n"
        "call _frame_handler\n addl $20, %esp\n ret");
void *const kept[] = {frame_handler};
__asm__(".globl _own_EH_prolog\n_own_EH_prolog:\n"
        "pushl $-1\n pushl %eax\n pushl %fs:0\n movl %esp, %fs:0\n movl 12(%esp), %eax\n movl %ebp, 12(%esp)\n"
        "leal 12(%esp), %ebp\n pushl %eax\n ret");

// ---- Start -----------------------------------------------------------------

BOOL WINAPI DllMain(HINSTANCE library, DWORD reason, void *reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        for (int c = 0; c < 256; ++c)
            types[c + 1] = (wide)type_of(c);
        for (unsigned i = 0; i < sizeof locks / sizeof *locks; ++i)
            InitializeCriticalSection(&locks[i]);
        slot = TlsAlloc();
        strtok_slot = TlsAlloc();
        wcstok_slot = TlsAlloc();
        universal = GetModuleHandleA("ucrtbase.dll") == library;
        for (int i = 0; i < 3; ++i)
            ((Stream *)own_iob[i])->number = i;
        // A program can read these two before it calls anything.
        if (!universal) {
            own_configure_narrow_argv(1);
            own_initialize_narrow_environment();
        }
        own_acmdln = GetCommandLineA();
        own_wcmdln = (wide *)GetCommandLineW();
    }
    return TRUE;
}
