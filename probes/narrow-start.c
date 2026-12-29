// A 32-bit program with the startup code of its compiler, over the runtime
// library of Windows: ucrtbase.dll, or msvcrt.dll in narrow-start-old. It sorts,
// prints, reads its own start and leaves through its handlers.
#include <direct.h>
#include <errno.h>
#include <fcntl.h>
#include <io.h>
#include <locale.h>
#include <math.h>
#include <search.h>
#include <share.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/timeb.h>
#include <time.h>
#include <wchar.h>
#include <wctype.h>
#include <windows.h>

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)

static int started, order;
static double angle = 0.5;

__attribute__((constructor)) static void construct(void) {
    started = 41;
}

// The last one leaves with the result, so all have to run, the last one first.
static void leave(void) {
    ExitProcess(order == 21 ? 0x33320007 : 0x3332ff00 | order);
}
static void second(void) {
    order = order * 10 + 1;
}
static void first(void) {
    order = order * 10 + 2;
    // One that is registered now is the next.
    if (order == 2) atexit(second);
}

static int compare(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

static int run(int argc, char **argv, char **envp) {
    CHECK(started == 41);
    CHECK(argc == 1 && argv && strstr(argv[0], ".exe") && !argv[1]);
    CHECK(__argc == 1 && !strcmp(__argv[0], argv[0]));
    CHECK(envp && envp[0] && strchr(envp[0], '=') && envp[0][0] != '=' && environ[0] == envp[0]);
    size_t count = 0;
    while (envp[count]) ++count;
    char *split = strchr(envp[count - 1], '='), name[64];
    CHECK(split - envp[count - 1] < (int)sizeof name);
    memcpy(name, envp[count - 1], split - envp[count - 1]);
    name[split - envp[count - 1]] = 0;
    CHECK(getenv(name) && !strcmp(getenv(name), split + 1));

    int values[100];
    for (int i = 0; i < 100; ++i) values[i] = i * 37 % 100 - 50;
    qsort(values, 100, sizeof *values, compare);
    for (int i = 0; i < 100; ++i) CHECK(values[i] == i - 50);
    int key = 17, *found = bsearch(&key, values, 100, sizeof *values, compare);
    CHECK(found == values + 67);

    char text[64];
    memset(text, 'x', sizeof text);
    strncpy(text, "abc", 6);
    CHECK(!memcmp(text, "abc\0\0\0x", 7));
    CHECK(snprintf(text, sizeof text, "%d %s %.3f %lld", -7, "text", 1.5, 1LL << 40) == 27);
    CHECK(!strcmp(text, "-7 text 1.500 1099511627776"));
    int number;
    double real;
    CHECK(sscanf("12 3.25", "%d %lf", &number, &real) == 2 && number == 12 && real == 3.25);
    CHECK(strtol("0x1fz", &split, 16) == 31 && *split == 'z' && strtod("2.5e1,", &split) == 25 && *split == ',');
    errno = 0;
    CHECK(!fopen("nowhere/nothing", "rb") && errno == ENOENT);

    wchar_t words[] = L"a b,c", *next = 0;
    CHECK(!wcscmp(wcstok(words, L" ", &next), L"a") && !wcscmp(wcstok(0, L",", &next), L"b"));
    CHECK(!wcscmp(wcstok(0, L",", &next), L"c") && !wcstok(0, L",", &next));
    const struct lconv *conventions = localeconv();
    CHECK(!strcmp(conventions->decimal_point, ".") && !*conventions->thousands_sep && !*conventions->negative_sign);
    CHECK(conventions->int_frac_digits == 127 && setlocale(LC_ALL, "C"));
    CHECK(fabs(sin(angle) - 0.479425538604203) < 1e-12 && fabs(pow(angle, 3) - 0.125) < 1e-12);
    CHECK(fabs(atan2(angle, 1) - 0.4636476090008061) < 1e-12 && floor(-angle) == -1);
    CHECK(printf("%s", "") == 0 && fprintf(stderr, "%s", "") == 0 && !fflush(stdout));
    return 0;
}

static int smaller(void) {
    char text[64], *end = 0;
    wchar_t wide[16];
    CHECK(!_itoa_s(-255, text, sizeof text, 10) && !strcmp(text, "-255"));
    CHECK(!_ui64toa_s(~0ull, text, sizeof text, 16) && !strcmp(text, "ffffffffffffffff"));
    memcpy(text, "MiXed", 6);
    CHECK(!_strupr_s(text, sizeof text) && !strcmp(text, "MIXED") && !_strlwr_s(text, 6) && !strcmp(text, "mixed"));
    CHECK(strxfrm(text, "order", sizeof text) == 5 && !strcmp(text, "order") && wcscoll(L"a", L"b") < 0);
    CHECK(iswctype(L'x', wctype("alpha")) && !iswctype(L'x', wctype("digit")) && !wctype("none"));

    // One byte for each character, as in every program that sets no locale.
    mbstate_t state = {0};
    const char *bytes = "ab\xe9";
    CHECK(mbrtowc(wide, bytes + 2, 1, &state) == 1 && *wide == 0xe9 && mbtowc(wide, "", 1) == 0);
    CHECK(mbsrtowcs(wide, &bytes, 16, &state) == 3 && !bytes && !wcscmp(wide, L"ab\u00e9"));
    CHECK(wcrtomb(text, 0xe9, &state) == 1 && *text == (char)0xe9);
    errno = 0;
    CHECK(wcrtomb(text, 0x20ac, &state) == (size_t)-1 && errno == EILSEQ);

    CHECK(_fullpath(text, "C:\\one\\..\\two", sizeof text) && !strcmp(text, "C:\\two"));
    _makepath(text, "D", "\\folder", "file", "txt");
    CHECK(!strcmp(text, "D:\\folder\\file.txt"));
    char *folder = _getcwd(0, 0);
    CHECK(folder && folder[1] == ':' && !_chdir(folder) && _chdir("Q:\\nowhere") == -1);
    free(folder);
    CHECK(!_putenv("BLACK_PROBE=yes") && getenv("BLACK_PROBE") && !strcmp(getenv("BLACK_PROBE"), "yes"));
    CHECK(!_putenv("BLACK_PROBE=") && !getenv("BLACK_PROBE") && _putenv("=") == -1);

    time_t now = 86400 * 365;
    struct tm *parts = gmtime(&now);
    CHECK(parts && parts->tm_year == 71 && parts->tm_mon == 0 && parts->tm_mday == 1 && !strncmp(asctime(parts), "Fri Jan ", 8));
    parts = localtime(&now);
    CHECK(parts && mktime(parts) == now && difftime(now, 0) == 31536000 && strlen(ctime(&now)) == 25);

    CHECK(rint(angle * 5) == 2 && rint(angle * 7) == 4 && lrint(-angle * 5) == -2 && llrint(angle * 7) == 4);
    CHECK(hypot(angle * 6, angle * 8) == 5 && hypot(angle * 0x6p600, angle * 0x8p600) == 0x5p600);
    CHECK(fabs(cbrt(-angle * 54) + 3) < 1e-15 && fabs(acosh(angle * 4) - 1.3169578969248167) < 1e-15);
    CHECK(fabs(atanh(angle) - 0.5493061443340548) < 1e-15 && fdim(angle, 1) == 0 && fdim(1, angle) == 0.5);
    ldiv_t halves = ldiv(-7, 2);
    CHECK(halves.quot == -3 && halves.rem == -1 && _abs64(-(1ll << 40)) == 1ll << 40);

    // A name is only found once, in a folder where nothing else begins so.
    struct _finddatai64_t file;
    FILE *made = fopen("narrow-start-found.txt", "wb");
    CHECK(made && fputs("12345", made) >= 0 && !fclose(made));
    intptr_t search = _findfirsti64("narrow-start-f*.txt", &file);
    CHECK(search != -1 && file.size == 5 && !strcmp(file.name, "narrow-start-found.txt") && !(file.attrib & _A_SUBDIR));
    CHECK(llabs(file.time_write - _time64(0)) < 60);
    errno = 0;
    CHECK(_findnexti64(search, &file) == -1 && errno == ENOENT && !_findclose(search) && !remove(file.name));
    CHECK(_findfirsti64("narrow-start-f*.txt", &file) == -1);
    return strtoul("77", &end, 8) == 63 && !*end ? 0 : __LINE__;
}

// A size and an address have 32 bits here. What lies behind a number that is
// read belongs to something else.
static int sizes(void) {
    char text[64];
    struct { size_t value; int after; } size = {0x80000001u, 0x5a5a5a5a};
    // The compiler does not know these letters, which are of Microsoft.
    const char *format = "%Iu %Ix %Id";
    CHECK(_snprintf(text, sizeof text, format, size.value, size.value, (ptrdiff_t)-5) == 22);
    CHECK(!strcmp(text, "2147483649 80000001 -5"));
    // The address of a function of Windows too.
    void *address = (void *)GetProcAddress(GetModuleHandleA("kernel32.dll"), "Sleep");
    CHECK(address && _snprintf(text, sizeof text, "%p", address) == 8 && strtoul(text, 0, 16) == (size_t)address);
    CHECK(__ms_sscanf("77", "%Iu", &size.value) == 1 && size.value == 77 && size.after == 0x5a5a5a5a);
    CHECK(__ms_sscanf("00401000", "%p", (void **)&size.value) == 1 && size.value == 0x401000 && size.after == 0x5a5a5a5a);
#ifdef _UCRT
    CHECK(sprintf(text, "%zu %tx", size.value, (ptrdiff_t)-2) == 16 && !strcmp(text, "4198400 fffffffe"));
    CHECK(sscanf("-3", "%td", (ptrdiff_t *)&size.value) == 1 && size.value == (size_t)-3 && size.after == 0x5a5a5a5a);
#endif

    // The secure forms have the size of a text behind its address.
    char key[8], value[8];
    int number = 0;
    CHECK(sscanf_s("key = ab 7", "%[a-z] = %s %d", key, 8u, value, 8u, &number) == 3);
    CHECK(!strcmp(key, "key") && !strcmp(value, "ab") && number == 7);
    CHECK(sscanf_s("x9", "%c%d", key, 1u, &number) == 2 && *key == 'x' && number == 9);
    CHECK(!sscanf_s("four 7", "%s %d", value, 4u, &number) && number == 9);
    return 0;
}

static DWORD WINAPI split(void *unused) {
    (void)unused;
    char text[] = "x;y;z";
    wchar_t wide[] = L"x;y;z";
    return strtok(text, ";") && strtok(0, ";") && _wcstok(wide, L";") && _wcstok(0, L";");
}

// Each thread is at its own place of its own text.
static int threads(void) {
    char text[] = "a;b;c", *at = strtok(text, ";");
    wchar_t wide[] = L"a;b;c", *next = _wcstok(wide, L";");
    HANDLE thread = CreateThread(0, 0, split, 0, 0, 0);
    DWORD code = 0;
    CHECK(at == text && next == wide && thread && !WaitForSingleObject(thread, INFINITE));
    CHECK(GetExitCodeThread(thread, &code) && code == 1 && CloseHandle(thread));
    SetLastError(ERROR_INVALID_NAME);
    CHECK((at = strtok(0, ";")) && !strcmp(at, "b") && (next = _wcstok(0, L";")) && !wcscmp(next, L"b"));
    CHECK(GetLastError() == ERROR_INVALID_NAME);
    CHECK(strtok(0, ";") && !strtok(0, ";") && !strtok(0, ";"));
    return 0;
}

static int letters(void) {
    int (*const kinds[])(wint_t) = {iswalpha, iswupper, iswlower, iswdigit, iswspace, iswpunct, iswprint, iswcntrl};
    static const struct { wint_t unit; const char *kinds; } expected[] = {
        {'a', "10100010"}, {'7', "00010010"}, {0xe9, "10100010"}, {0x42f, "11000010"}, {0x4e00, "10000010"},
        {0xbf, "00000110"}, {0x85, "00001001"}, {WEOF, "00000000"}};
    for (unsigned i = 0; i < sizeof expected / sizeof *expected; ++i)
        for (unsigned k = 0; k < 8; ++k)
            CHECK(!kinds[k](expected[i].unit) == (expected[i].kinds[k] == '0'));
    CHECK(iswspace(0x3000) && iswctype(0x44f, _LOWER) && !iswctype(0x44f, _UPPER) && !iswctype(WEOF, _LOWER));
    // The C locale only has one class for a byte outside of ASCII.
    CHECK(!isalpha(0xe9) && !isprint(0xe9) && !isspace(0xa0));
    return 0;
}

static int with(void *calls, const void *a, const void *b) {
    ++*(int *)calls;
    return *(const int *)a - *(const int *)b;
}

static int caught;
static void catch(int number) {
    caught = number;
}

// What nobody had before a program called it.
static int others(void) {
    int numbers[50], calls = 0, key = 33;
    unsigned count = 49;
    for (int i = 0; i < 50; ++i)
        numbers[i] = i * 37 % 50;
    CHECK(_lfind(&numbers[7], numbers, &count, 4, compare) == &numbers[7] && !_lfind(&calls, &numbers[1], &count, 4, compare));
    qsort_s(numbers, 50, 4, with, &calls);
    for (int i = 0; i < 50; ++i)
        CHECK(numbers[i] == i);
    CHECK(calls > 50 && bsearch_s(&key, numbers, 50, 4, with, &calls) == &numbers[33]);
    count = 3;
    CHECK(_lsearch(&key, numbers, &count, 4, compare) == &numbers[3] && count == 4 && numbers[3] == 33);

    char *room = _recalloc(0, 2, 5), text[32];
    CHECK(room && !room[9] && memset(room, 1, 10) && (room = _recalloc(room, 100, 5)) && room[9] == 1 && !room[10] && !room[499]);
    free(room);
    CHECK(signal(SIGINT, catch) == SIG_DFL && !raise(SIGINT) && caught == SIGINT && signal(SIGINT, SIG_IGN) == SIG_DFL);
    CHECK(!raise(SIGINT) && signal(SIGABRT, catch) == SIG_DFL && !raise(SIGABRT) && caught == SIGABRT);
    CHECK(signal(SIGABRT, SIG_DFL) == SIG_DFL && signal(99, catch) == SIG_ERR && errno == EINVAL);
    CHECK(!system(0) && system("dir") == -1 && errno == ENOENT);

    time_t now = time(0);
    struct tm *parts;
    struct __timeb64 stamp;
    _ftime64(&stamp);
    CHECK(stamp.time - now >= 0 && stamp.time - now < 5 && stamp.millitm < 1000);
    _tzset();
    CHECK(stamp.timezone == _timezone / 60 && *_tzname[0] && (parts = localtime(&now)));
    // What the clock on the wall is ahead, in summer too.
    long west = _timezone + (parts->tm_isdst > 0 ? _dstbias : 0);
    CHECK(_mkgmtime(parts) - now == -west);
    CHECK(strlen(_strdate(text)) == 8 && text[2] == '/' && strlen(_strtime(text)) == 8 && text[5] == ':');
    CHECK(_putenv("BLACK_PROBE=no") == 0 && !_wputenv(L"BLACK_PROBE=yes") && !strcmp(getenv("BLACK_PROBE"), "yes"));
    CHECK(!_wputenv(L"BLACK_PROBE=") && !getenv("BLACK_PROBE") && _heapchk() == _HEAPOK && _umask(_S_IWRITE) == 0);
    return _umask(0) == _S_IWRITE ? 0 : __LINE__;
}

static int files(void) {
    static const char name[] = "narrow-start-file.txt";
    char text[64];
    wchar_t wide[16];
    int file = _open(name, _O_CREAT | _O_TRUNC | _O_RDWR | _O_BINARY, _S_IREAD | _S_IWRITE);
    CHECK(file > 2 && _write(file, "one\ntwo", 7) == 7 && !_lseek(file, 0, SEEK_SET) && _read(file, text, 8) == 7);
    CHECK(!_close(file) && (file = _wopen(L"narrow-start-file.txt", _O_RDONLY)) > 2 && _read(file, text, 3) == 3);
    CHECK(!_close(file) && (file = _sopen(name, _O_RDONLY, _SH_DENYNO)) > 2 && !_close(file));
    CHECK(_open("narrow-start-none.txt", _O_RDONLY) == -1 && errno == ENOENT);

    FILE *stream = fopen(name, "r");
    CHECK(stream && fgetws(wide, 16, stream) == wide && !wcscmp(wide, L"one\n"));
    CHECK(fgetws(wide, 3, stream) == wide && !wcscmp(wide, L"tw") && fgetws(wide, 1, stream) == wide && !*wide);
    CHECK(fgetws(wide, 16, stream) == wide && !wcscmp(wide, L"o") && !fgetws(wide, 16, stream) && *wide == 'o');
    CHECK(feof(stream) && !fclose(stream));

    // The library of the compiler takes the lock of the stream by itself.
    stream = _fdopen(_open(name, _O_WRONLY | _O_TRUNC), "w");
    CHECK(stream && __mingw_fprintf(stream, "%d %s", 12, "words") == 8);
    CHECK((stream = freopen(name, "r", stream)) && fgets(text, sizeof text, stream) && !strcmp(text, "12 words"));
    CHECK(!fclose(stream) && !_wfopen_s(&stream, L"narrow-start-file.txt", L"a"));
    CHECK(__mingw_fprintf(stream, ".") == 1 && !fclose(stream));
    CHECK(fopen_s(&stream, "narrow-start-none.txt", "r") == ENOENT && !stream);
    struct _stat64 info;
    struct _stat32 old;
    CHECK(!_stat64(name, &info) && info.st_size == 9 && info.st_mode & _S_IWRITE);
    CHECK(!_stat32(name, &old) && old.st_size == 9 && old.st_mode == info.st_mode && old.st_mtime == (long)info.st_mtime);
    CHECK(!_chmod(name, _S_IREAD) && !_stat64(name, &info) && !(info.st_mode & _S_IWRITE) && !fopen(name, "a"));
    CHECK(!_chmod(name, _S_IREAD | _S_IWRITE) && _chmod("narrow-start-none.txt", _S_IREAD) == -1 && errno == ENOENT);

    // A program can write to the default itself.
    _fmode = _O_BINARY;
    CHECK((stream = fopen(name, "w")) && fputs("a\nb\n", stream) >= 0 && !fclose(stream));
    CHECK(!_stat64(name, &info) && info.st_size == 4 && (file = _open(name, _O_RDONLY)) > 2 && _read(file, text, 9) == 4);
    _fmode = _O_TEXT;
    CHECK(!_close(file) && (file = _open(name, _O_WRONLY | _O_TRUNC)) > 2 && _write(file, "a\nb\n", 4) == 4);
    CHECK(!_close(file) && !_stat64(name, &info) && info.st_size == 6);
    CHECK((stream = fopen(name, "w")) && fputs("12 words.", stream) >= 0 && !fclose(stream));
#ifndef _UCRT
    // Older headers have macros that look into it.
    stream = fopen(name, "r");
    CHECK(stream && stream->_file == _fileno(stream) && stdout->_file == 1 && !(stream->_flag & _IOEOF));
    CHECK(fread(text, 1, sizeof text, stream) == 9 && (stream->_flag & (_IOEOF | _IOERR)) == _IOEOF);
    CHECK(!fseek(stream, 8, SEEK_SET) && !(stream->_flag & _IOEOF) && fgetc(stream) == '.');
    CHECK(fgetc(stream) == EOF && stream->_flag & _IOEOF);
    rewind(stream);
    CHECK(!(stream->_flag & _IOEOF) && fputc('x', stream) == EOF && stream->_flag & _IOERR);
    CHECK(_wfreopen(L"narrow-start-file.txt", L"w+", stream) == stream && !(stream->_flag & _IOERR));
    for (int i = 0; i < 3; ++i)
        CHECK((--stream->_cnt >= 0 ? 0 : _flsbuf('a' + i, stream)) == 'a' + i);
    rewind(stream);
    for (int i = 0; i < 4; ++i)
        CHECK((--stream->_cnt >= 0 ? 0 : _filbuf(stream)) == (i < 3 ? 'a' + i : EOF));
    CHECK(!fclose(stream));
#endif
    CHECK(!remove(name));

    CHECK(_snwprintf_s(wide, 16, _TRUNCATE, L"%d-%d", 12, 34) == 5 && !wcscmp(wide, L"12-34"));
    CHECK(_snwprintf_s(wide, 4, _TRUNCATE, L"%d-%d", 12, 34) == -1 && !wcscmp(wide, L"12-"));
    CHECK(_snwprintf_s(wide, 16, 2, L"%d-%d", 12, 34) == -1 && !wcscmp(wide, L"12"));
#ifdef _UCRT
    __time32_t then = 1000000000, none = -1;
    struct tm parts;
    CHECK(!_gmtime32_s(&parts, &then) && parts.tm_year == 101 && parts.tm_sec == 40 && !_localtime32_s(&parts, &then));
    CHECK(parts.tm_sec == 40 && _gmtime32_s(&parts, 0) == EINVAL && parts.tm_year == -1 && _gmtime32_s(0, &none) == EINVAL);
#endif
    return 0;
}

#ifdef _UCRT
// What the 32-bit library of C++ that comes with a program calls. Few of these
// are in a header.
#define UCRT __declspec(dllimport)
typedef void (*Handler)(void);
typedef int (*NewHandler)(size_t);
UCRT int _get_stream_buffer_pointers(FILE *, char ***, char ***, int **), _callnewh(size_t), rand_s(unsigned *);
UCRT void _lock_locales(void), _unlock_locales(void);
UCRT char *_Getdays(void);
UCRT wchar_t *_W_Getmonths(void), **___lc_locale_name_func(void);
UCRT void *_Gettnames(void);
UCRT size_t _Strftime(char *, size_t, const char *, const struct tm *, void *), __strncnt(const char *, size_t);
UCRT unsigned ___lc_collate_cp_func(void);
UCRT short _ldclass(double);
UCRT NewHandler _set_new_handler(NewHandler), _query_new_handler(void);
UCRT Handler set_terminate(Handler), _get_terminate(void);
UCRT int _wsopen_dispatch(const wchar_t *, int, int, int, int *, int);

static size_t asked;
static int again(size_t n) {
    asked = n;
    return n == 5;
}

static int library(void) {
    char **base = 0, **next = 0, text[64];
    int *left = 0, file = 0;
    CHECK(!_get_stream_buffer_pointers(stdout, &base, &next, &left));
    CHECK(base && next && left && !*base && !*next && !*left);
    _lock_locales();
    _unlock_locales();
    char *days = _Getdays();
    wchar_t *months = _W_Getmonths();
    CHECK(days && !strncmp(days, ":Sun:Sunday:Mon", 15) && months && !wcsncmp(months, L":Jan:January:Feb", 16));
    free(days);
    free(months);
    time_t zero = 0;
    void *names = _Gettnames();
    CHECK(names && _Strftime(text, sizeof text, "%Y-%m-%d %a", gmtime(&zero), names) == 14);
    CHECK(!strcmp(text, "1970-01-01 Thu"));
    free(names);
    wchar_t **locales = ___lc_locale_name_func();
    CHECK(!locales[LC_CTYPE] && !___lc_collate_cp_func());
    CHECK(setlocale(LC_ALL, "en-US") && !wcscmp(___lc_locale_name_func()[LC_CTYPE], L"en-US") && setlocale(LC_ALL, "C"));
    CHECK(__strncnt("four", 9) == 4 && __strncnt("four", 2) == 2 && _ldclass(angle) == -1);
    CHECK(!_set_new_handler(again) && _query_new_handler() == again && _callnewh(5) == 1 && asked == 5);
    CHECK(!_callnewh(6) && asked == 6 && _set_new_handler(0) == again && !_callnewh(5) && asked == 6);
    set_terminate(leave);
    CHECK(_get_terminate() == leave && set_terminate(0) == leave);
    unsigned number = 0, other = 0;
    CHECK(!rand_s(&number) && !rand_s(&other) && number != other);
    CHECK(_wsopen_dispatch(L"nowhere/nothing", 0, 0x40, 0, &file, 0) == ENOENT && file == -1);
    return 0;
}
#else
static int library(void) {
    return 0;
}
#endif

int main(int argc, char **argv, char **envp) {
    int line = run(argc, argv, envp);
    if (!line) line = smaller();
    if (!line) line = sizes();
    if (!line) line = threads();
    if (!line) line = letters();
    if (!line) line = others();
    if (!line) line = files();
    if (!line) line = library();
    if (line) return line;
    atexit(leave);
    atexit(first);
    return 0;
}
