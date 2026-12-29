// What the startup code of Visual Studio 2015 and later asks of ucrtbase.dll, in
// a 32-bit program that does not bring it. Compiled the way Microsoft's compiler
// does it, with its lists of constructors.
typedef unsigned int u32;
typedef __SIZE_TYPE__ size_t;
#define IN extern "C" __declspec(dllimport)
typedef void(__cdecl *Handler)();
typedef int(__cdecl *Start)();
struct Table {
    Handler *first, *last, *end;
};
IN void __cdecl _initterm(const Handler *, const Handler *);
IN int __cdecl _initterm_e(const Start *, const Start *);
IN int __cdecl _initialize_onexit_table(Table *);
IN int __cdecl _register_onexit_function(Table *, Handler);
IN int __cdecl _execute_onexit_table(Table *);
IN int __cdecl _crt_atexit(Handler);
IN void __cdecl _register_thread_local_exe_atexit_callback(void(__stdcall *)(void *, u32, void *));
IN void __cdecl _set_app_type(int);
IN int __cdecl _set_fmode(int);
IN int __cdecl _get_fmode(int *);
IN int __cdecl _set_new_mode(int);
IN int __cdecl _configthreadlocale(int);
IN int __cdecl _configure_narrow_argv(int);
IN int __cdecl _configure_wide_argv(int);
IN int __cdecl _initialize_narrow_environment();
IN int __cdecl _initialize_wide_environment();
IN int *__cdecl __p__commode();
IN int *__cdecl __p___argc();
IN char ***__cdecl __p___argv();
IN wchar_t ***__cdecl __p___wargv();
IN char **__cdecl _get_initial_narrow_environment();
IN wchar_t **__cdecl _get_initial_wide_environment();
IN char *__cdecl _get_narrow_winmain_command_line();
IN wchar_t *__cdecl _get_wide_winmain_command_line();
IN int __cdecl _seh_filter_exe(u32, void *);
IN int __cdecl _controlfp_s(u32 *, u32, u32);
IN void __cdecl _cexit();
IN __declspec(noreturn) void __cdecl exit(int);
IN void __cdecl qsort(void *, size_t, size_t, int(__cdecl *)(const void *, const void *));
IN void *__cdecl bsearch(const void *, const void *, size_t, size_t, int(__cdecl *)(const void *, const void *));
IN char *__cdecl strncpy(char *, const char *, size_t);
IN void *__cdecl __acrt_iob_func(u32);
IN int __cdecl __stdio_common_vfprintf(unsigned long long, void *, const char *, void *, char *);
IN int __cdecl __stdio_common_vsprintf(unsigned long long, char *, size_t, const char *, void *, char *);
IN short __cdecl _dclass(double);
IN short __cdecl _fdtest(float *);
IN void __cdecl _libm_sse2_sin_precise();
IN void __cdecl _libm_sse2_pow_precise();
IN void __cdecl _libm_sse2_sqrt_precise();
IN int __stdcall SetEnvironmentVariableA(const char *, const char *);
IN void *__stdcall GetModuleHandleA(const char *);
IN void *__stdcall GetProcAddress(void *, const char *);
IN const wchar_t *__stdcall GetCommandLineW();
IN __declspec(noreturn) void __stdcall ExitProcess(u32);
extern "C" int _fltused = 0;

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)

static int seen, left;

struct Object {
    int digit;
    Object(int n) : digit(n) { seen = seen * 10 + n; }
    ~Object() { left = left * 10 + digit; }
};
static int prepared() {
    seen = 7;
    return 0;
}
static int refused() { return 24; }
static int never() {
    seen = -1;
    return 0;
}

#pragma section(".CRT$XIA", long, read)
#pragma section(".CRT$XIC", long, read)
#pragma section(".CRT$XIZ", long, read)
#pragma section(".CRT$XCA", long, read)
#pragma section(".CRT$XCZ", long, read)
extern "C" {
__declspec(allocate(".CRT$XIA")) extern const Start __xi_a[] = {nullptr};
__declspec(allocate(".CRT$XIC")) extern const Start check[] = {prepared};
__declspec(allocate(".CRT$XIZ")) extern const Start __xi_z[] = {nullptr};
__declspec(allocate(".CRT$XCA")) extern const Handler __xc_a[] = {nullptr};
__declspec(allocate(".CRT$XCZ")) extern const Handler __xc_z[] = {nullptr};
int __cdecl atexit(Handler function) { return _crt_atexit(function); }
}
static Object one(1), two(2);

static int __cdecl compare(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }

static bool same(const char *a, const char *b) {
    while (*a && *a == *b) ++a, ++b;
    return *a == *b;
}

static int print(const char *format, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, format);
    return __stdio_common_vfprintf(0, __acrt_iob_func(1), format, nullptr, list);
}
static int text(char *out, size_t size, const char *format, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, format);
    return __stdio_common_vsprintf(2, out, size, format, nullptr, list);
}

// These take their operands in vector registers and answer in the first one.
static double precise(void(__cdecl *function)(), double x, double y = 0) {
    __asm__ volatile("movsd %0, %%xmm0\n movsd %2, %%xmm1\n calll *%1\n movsd %%xmm0, %0"
                     : "+m"(x) : "r"(function), "m"(y) : "eax", "ecx", "edx", "xmm0", "xmm1", "memory", "cc");
    return x;
}
static bool near(double a, double b) { return a - b < 1e-12 && b - a < 1e-12; }

static Table table;
static void a() { left = left * 10 + 3; }
static void b() {
    left = left * 10 + 4;
    _register_onexit_function(&table, a);
}
static void run() { _execute_onexit_table(&table); }
static void __stdcall thread(void *, u32 reason, void *) { left = left * 10 + (reason ? 9 : 5); }

static int program() {
    _set_app_type(1);
    int mode = 1;
    CHECK(!_set_fmode(0x8000) && !_get_fmode(&mode) && mode == 0x8000 && !_set_fmode(0x4000));
    CHECK(__p__commode() && !*__p__commode());
    *__p__commode() = 0;
    CHECK(!_initialize_onexit_table(&table) && !table.first && _initialize_onexit_table(nullptr) == -1);
    CHECK(!_configure_narrow_argv(1) && _configthreadlocale(0) == 2 && !_initialize_narrow_environment());
    CHECK(!_controlfp_s(nullptr, 0x10000, 0x30000) && !_set_new_mode(0) && !_seh_filter_exe(0xc0000005, nullptr));

    CHECK(!_initterm_e(__xi_a, __xi_z) && seen == 7);
    _initterm(__xc_a, __xc_z);
    CHECK(seen == 712);
    static const Start stops[] = {nullptr, refused, never};
    CHECK(_initterm_e(stops, stops + 3) == 24 && seen == 712);

    char **argv = *__p___argv(), **environment = _get_initial_narrow_environment();
    CHECK(*__p___argc() == 1 && argv && argv[0][0] && !argv[1] && environment && environment[0]);
    CHECK(!_configure_wide_argv(1) && !_initialize_wide_environment());
    wchar_t **wide = *__p___wargv();
    CHECK(wide[0][0] == argv[0][0] && !wide[1]);
    CHECK(_get_initial_wide_environment()[0][0] == environment[0][0]);
    CHECK(!*_get_narrow_winmain_command_line() && !*_get_wide_winmain_command_line());

    int values[] = {5, -3, 9, 0, 7, -8, 2};
    qsort(values, 7, sizeof *values, compare);
    for (int i = 1; i < 7; ++i) CHECK(values[i - 1] < values[i]);
    int key = 7;
    CHECK(bsearch(&key, values, 7, sizeof *values, compare) == values + 5);
    char out[24] = "xxxxxxxx";
    CHECK(strncpy(out, "ab", 4) == out && !out[2] && !out[3] && out[4] == 'x');
    CHECK(text(out, sizeof out, "%d %.2f %s", 12, 0.5, "end") == 11 && same(out, "12 0.50 end"));
    CHECK(print("%s %d\n", "sorted", values[6]) == 9);

    CHECK(near(precise(_libm_sse2_sin_precise, 0.5), 0.479425538604203));
    CHECK(near(precise(_libm_sse2_pow_precise, 3, 0.5), 1.7320508075688772));
    CHECK(near(precise(_libm_sse2_sqrt_precise, 2.25), 1.5));
    float tiny = 1e-40f;
    CHECK(_dclass(1) == -1 && _dclass(0) == 0 && _dclass(__builtin_inf()) == 1 && _dclass(__builtin_nan("")) == 2);
    CHECK(_fdtest(&tiny) == -2);

    // Also for a program that asks by name.
    void *library = GetModuleHandleA("ucrtbase.dll");
    CHECK(library && GetProcAddress(library, "qsort") && GetProcAddress(library, "malloc"));
    CHECK(!GetProcAddress(library, "no_such_function"));

    CHECK(!_register_onexit_function(&table, a) && !_register_onexit_function(&table, b));
    for (int i = 0; i < 100; ++i) CHECK(!_register_onexit_function(&table, nullptr));
    CHECK(!_crt_atexit(run));
    _register_thread_local_exe_atexit_callback(thread);
    _cexit();
    // Those of the thread, of the table with the late one, and the objects.
    CHECK(left == 543321);
    CHECK(!table.first && _execute_onexit_table(&table) == 0);
    return 0;
}

extern "C" void entry() {
    int line = program();
    exit(line ? line : 0x33320008);
}
