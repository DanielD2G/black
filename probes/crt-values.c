// Small functions of the C library and of the configuration manager that only libraries call.
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <cfgmgr32.h>
#include <errno.h>
#include <locale.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include <wchar.h>
#include <wctype.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

__declspec(dllimport) short _dtest(double *);
__declspec(dllimport) short _fdtest(float *);

// The headers give their own versions of some, so these come from the library by name.
static HMODULE crt;
#define GET(type, name) __typeof__(type) name = (__typeof__(name))(void *)GetProcAddress(crt, #name); CHECK(name)

static int classes(void) {
    typedef int (*test)(wint_t);
    // The expected answer for: A z 7 _ tab space e-acute Cyrillic-Zhe
    static const WCHAR text[] = L"Az7_\t \u00e9\u0416";
    static const struct { const char *name; unsigned char expected; } table[] = {
        {"iswalpha", 0xc3}, {"iswalnum", 0xc7}, {"iswdigit", 0x04}, {"iswspace", 0x30},
        {"iswxdigit", 0x05}, {"iswupper", 0x81}, {"iswlower", 0x42}, {"iswpunct", 0x08},
        {"iswcntrl", 0x10}, {"iswgraph", 0xcf}, {"iswprint", 0xef}, {"iswblank", 0x30},
        {"iswascii", 0x3f},
    };
    for (unsigned i = 0; i < sizeof(table) / sizeof(*table); i++) {
        test is = (test)(void *)GetProcAddress(crt, table[i].name);
        CHECK(is && !is(WEOF));
        for (unsigned c = 0; c < 8; c++)
            if (!is(text[c]) != !(table[i].expected >> c & 1)) return 1000 + i * 10 + c;
    }
    // Inverted question mark, euro, left quote, ideographic comma and no-break space.
    static const WCHAR marks[] = L"\u00bf\u20ac\u201c\u3001\u00a0";
    for (unsigned c = 0; c < 5; c++) {
        test punct = (test)(void *)GetProcAddress(crt, "iswpunct"), print = (test)(void *)GetProcAddress(crt, "iswprint");
        CHECK(!punct(marks[c]) == (c == 4) && print(marks[c]));
    }
    GET(int (*)(wint_t, wctype_t), iswctype);
    CHECK(iswctype(L'q', _LOWER) && !iswctype(L'q', _DIGIT | _SPACE) && !iswctype(WEOF, 0xffff));
    return 0;
}

static int numbers(void) {
    GET(double (*)(double, double), copysign);
    GET(float (*)(float, float), copysignf);
    GET(double (*)(double, double), _copysign);
    CHECK(copysign(3.5, -0.0) == -3.5 && copysign(-3.5, 1) == 3.5 && copysignf(2, -1) == -2 && _copysign(1, -2) == -1);
    volatile double zero = 0, tiny = 4.9e-324, one = 1;
    double d[] = {one, zero, tiny, one / zero, zero / zero};
    static const short code[] = {-1, 0, -2, 1, 2};
    for (unsigned i = 0; i < 5; i++) CHECK(_dtest(&d[i]) == code[i]);
    float f = 1e-40f;
    CHECK(_fdtest(&f) == -2);
    return 0;
}

static int texts(void) {
    GET(wint_t (*)(int), btowc);
    CHECK(btowc('a') == L'a' && btowc(0xe9) == 0xe9 && btowc(EOF) == WEOF);
    CHECK(setlocale(LC_CTYPE, ".1252") && btowc(0x80) == 0x20ac);
    CHECK(setlocale(LC_CTYPE, ".utf8") && btowc('a') == L'a' && btowc(0xe9) == WEOF);
    CHECK(setlocale(LC_CTYPE, "C"));
    GET(int (*)(const wchar_t *, const wchar_t *), wcscmp);
    CHECK(!wcscmp(L"Same", L"Same") && wcscmp(L"a", L"B") == 1 && wcscmp(L"ab", L"abc") == -1);
    return 0;
}

static int times(void) {
    GET(int (*)(size_t *, char *, size_t, const char *), getenv_s);
    GET(int (*)(char **, size_t *, const char *), _dupenv_s);
    GET(int (*)(const char *, const char *), _putenv_s);
    size_t n = 99;
    char *copy = NULL, buf[8] = "!";
    CHECK(!getenv_s(&n, NULL, 0, "PROCESSOR_ARCHITECTURE") && n == 6);
    CHECK(getenv_s(&n, buf, 3, "PROCESSOR_ARCHITECTURE") == ERANGE && n == 6 && !buf[0]);
    CHECK(!_putenv_s("PROBE_ENV", "42") && !_dupenv_s(&copy, NULL, "probe_env"));
    CHECK(copy && copy[0] == '4' && copy[1] == '2' && !copy[2]);
    CHECK(!_putenv_s("PROBE_ENV", "") && !getenv_s(&n, buf, sizeof(buf), "PROBE_ENV") && !n);
    CHECK(copy[0] == '4');
    free(copy);
    GET(clock_t (*)(void), clock);
    GET(double (*)(__time64_t, __time64_t), _difftime64);
    clock_t first = clock();
    Sleep(20);
    clock_t passed = clock() - first;
    CHECK(first >= 0 && passed >= 15 && passed < 20000);
    CHECK(_difftime64(5000000000, 1) == 4999999999. && _difftime64(1, 5) == -4);
    errno = 0;
    CHECK(_difftime64(-1, 5) == 0 && errno == EINVAL);
    return 0;
}

static int temporary_files(void) {
    WIN32_FIND_DATAW data;
    WCHAR path[MAX_PATH];
    DWORD n = GetTempPathW(MAX_PATH, path);
    path[n] = L'*', path[n + 1] = 0;
    int count = 0;
    HANDLE h = FindFirstFileW(path, &data);
    if (h == INVALID_HANDLE_VALUE) return 0;
    do count += !(data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY); while (FindNextFileW(h, &data));
    FindClose(h);
    return count;
}

static int streams(void) {
    char buf[4] = "";
    FILE *a = tmpfile(), *b = NULL;
    CHECK(a && !tmpfile_s(&b) && b && a != b && tmpfile_s(NULL) == EINVAL);
    CHECK(fwrite("a\nb", 1, 3, a) == 3 && fwrite("x", 1, 1, b) == 1);
    rewind(a);
    CHECK(fread(buf, 1, 4, a) == 3 && buf[1] == '\n' && buf[2] == 'b');
    // They delete themselves, and the folder of temporary files was empty.
    CHECK(temporary_files() == 2 && !fclose(a) && temporary_files() == 1 && !fclose(b) && !temporary_files());
    return 0;
}

static BOOL CALLBACK no_name(HMODULE m, const char *type, char *name, LONG_PTR p) {
    (void)m, (void)type, (void)name, (void)p;
    return TRUE;
}

static int devices(void) {
    static const WCHAR display[] = L"{4d36e968-e325-11ce-bfc1-08002be10318}";
    WCHAR list[64];
    ULONG n = 77;
    CONFIGRET code = CM_Get_Device_ID_List_SizeW(&n, display, CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
    CHECK(code == CR_FAILURE && n == 77);
    CHECK(CM_Get_Device_ID_ListW(display, list, 64, CM_GETIDLIST_FILTER_CLASS) == CR_FAILURE);
    CHECK(CM_MapCrToWin32Err(code, 1234) == 1234 && CM_MapCrToWin32Err(CR_SUCCESS, 1234) == ERROR_SUCCESS);
    CHECK(CM_MapCrToWin32Err(CR_BUFFER_SMALL, 1) == ERROR_INSUFFICIENT_BUFFER);
    CHECK(CM_MapCrToWin32Err(CR_NO_SUCH_DEVNODE, 1) == ERROR_NOT_FOUND);
    DEVPROPKEY key = {{0}, 2};
    DEVPROPTYPE type;
    DEVINST root;
    n = 0;
    CHECK(CM_Locate_DevNodeW(&root, NULL, 0) == CR_SUCCESS);
    CHECK(CM_Get_DevNode_PropertyW(root, &key, &type, NULL, &n, 0) == CR_NO_SUCH_VALUE);
    CHECK(CM_Get_DevNode_PropertyW(0x12345, &key, &type, NULL, &n, 0) == CR_INVALID_DEVNODE);

    DYNAMIC_TIME_ZONE_INFORMATION zone;
    DWORD first, last;
    INPUT_RECORD key_press;
    CHECK(EnumDynamicTimeZoneInformation(0, &zone) == ERROR_SUCCESS && zone.TimeZoneKeyName[0]);
    CHECK(EnumDynamicTimeZoneInformation(0xffff, &zone) == ERROR_NO_MORE_ITEMS);
    CHECK(GetDynamicTimeZoneInformation(&zone) != TIME_ZONE_ID_INVALID);
    CHECK(zone.TimeZoneKeyName[0] && zone.StandardName[0] && zone.DaylightName[0]);
    DWORD years = GetDynamicTimeZoneInformationEffectiveYears(&zone, &first, &last);
    CHECK(years == ERROR_FILE_NOT_FOUND || (years == ERROR_SUCCESS && first <= last));
    GET(char **(*)(void), __tzname);
    GET(long *(*)(void), __timezone);
    CHECK(__tzname()[0][0] && *__timezone() == 60 * (zone.Bias + zone.StandardBias));
    HMODULE legacy = GetModuleHandleA("msvcrt.dll");
    CHECK((void *)GetProcAddress(legacy, "_timezone") == (void *)__timezone());
    CHECK((void *)GetProcAddress(legacy, "_tzname") == (void *)__tzname());
    AllocConsole();
    CHECK(!ReadConsoleInputW(GetStdHandle(STD_INPUT_HANDLE), &key_press, 1, &n));
    CHECK(!EnumResourceNamesA(NULL, "ABSENT", no_name, 0) && GetLastError() == ERROR_RESOURCE_TYPE_NOT_FOUND);
    return 0;
}

uint64_t entry(void) {
    int line;
    CHECK((crt = GetModuleHandleA("ucrtbase.dll")));
    if ((line = classes()) || (line = numbers()) || (line = texts()) || (line = times()) ||
        (line = streams()) || (line = devices())) return line;
    return 0x43525456;
}
