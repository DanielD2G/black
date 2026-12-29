// The runtime library of a 32-bit program: exceptions of C and C++, formats,
// values on the register stack, its data and exit tables. Compiled the way
// Microsoft's compiler does it, so that the frames are the ones of Windows.
typedef unsigned int u32;
typedef __SIZE_TYPE__ size_t;
#define IN extern "C" __declspec(dllimport)
IN int __cdecl sprintf(char *, const char *, ...);
IN int __cdecl _snprintf(char *, size_t, const char *, ...);
IN int __cdecl swprintf_s(wchar_t *, size_t, const wchar_t *, ...);
IN int __cdecl sscanf(const char *, const char *, ...);
IN int __cdecl strcmp(const char *, const char *);
IN void __cdecl qsort(void *, size_t, size_t, int(__cdecl *)(const void *, const void *));
IN void *__cdecl malloc(size_t);
IN void __cdecl free(void *);
IN int __cdecl fprintf(void *, const char *, ...);
IN int __cdecl fflush(void *);
IN int __cdecl _setjmp3(int *, int, ...);
IN __declspec(noreturn) void __cdecl longjmp(int *, int);
IN char _iob[][32];
IN void __stdcall ExitProcess(u32);
IN void __stdcall RaiseException(u32, u32, u32, const u32 *);
IN int __stdcall InitOnceExecuteOnce(void **, int(__stdcall *)(void **, void *, void **), void *, void **);
IN void __stdcall InitializeCriticalSection(void *);
IN void __stdcall EnterCriticalSection(void *);
IN void __stdcall LeaveCriticalSection(void *);
IN u32 __stdcall GetLastError();
IN void __stdcall SetLastError(u32);
extern "C" int _fltused = 0;
extern "C" void __std_terminate() {
    ExitProcess(0x333201ff);
}
// What the compiler takes from its static library.
__asm__(".data\n.globl \"??_7type_info@@6B@\"\n\"??_7type_info@@6B@\": .long 0\n.text");

static int alive, trail;
static volatile int zero;
static void mark(int n) {
    trail = trail * 10 + n;
}

struct Counted {
    int value;
    Counted(int v) : value(v) {
        ++alive;
    }
    Counted(const Counted &o) : value(o.value) {
        ++alive;
    }
    virtual ~Counted() {
        --alive;
    }
};
struct Other {
    int pad[3];
};
struct Derived : Other, Counted {
    Derived(int v) : Counted(v) {}
};

__declspec(noinline) static void thrower(int kind) {
    Counted local(kind);
    if (kind == 1)
        throw 41;
    if (kind == 2)
        throw Derived(42);
    if (kind == 3)
        throw "text";
    if (kind == 4)
        throw &local;
}

__declspec(noinline) static int catcher(int kind) {
    Counted outer(0);
    try {
        thrower(kind);
        return 1;
    } catch (int value) {
        return value;
    } catch (const Counted &object) {
        return object.value;
    } catch (const char *text) {
        return text[0];
    } catch (...) {
        return 99;
    }
}

// An exception that leaves a handler, one that a handler passes on, and one
// that begins and ends inside of a handler.
__declspec(noinline) static int nested() {
    int sum = 0;
    try {
        try {
            throw Derived(5);
        } catch (Counted &c) {
            sum += c.value;
            try {
                throw 7;
            } catch (int v) {
                sum += v * 10;
            }
            throw;
        }
    } catch (Counted copy) {
        sum += copy.value * 100;
        try {
            throw 3u;
        } catch (int) {
            sum = -1;
        } catch (u32 v) {
            sum += (int)v * 1000;
        }
    }
    return sum;
}

__declspec(noinline) static int filter(u32 code) {
    mark(1);
    return code == 0xc0000094 || code == 0xc0000005 || code == 0xe0001234;
}
// A call, because clang only protects those.
__declspec(noinline) static void fail(int kind) {
    if (kind == 0)
        trail += 100 / zero;
    else if (kind == 1)
        *(volatile int *)zero = 1;
    else
        RaiseException(0xe0001234, 0, 0, 0);
}
__declspec(noinline) static void inside(int kind) {
    __try {
        fail(kind);
    } __finally {
        mark(2);
    }
}
__declspec(noinline) static int guarded(int kind) {
    trail = 0;
    __try {
        inside(kind);
    } __except (filter(__exception_code())) {
        mark(3);
    }
    return trail;
}

static int __cdecl ascending(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

static int jumps() {
    static int buffer[16];
    volatile int count = 0;
    int value = _setjmp3(buffer, 0);
    if (value < 3) {
        ++count;
        longjmp(buffer, value + 1);
    }
    return count * 10 + value;
}

// Callbacks of Windows that throw and catch, with nothing but short calls on
// the way out. `kind` 5 does it again in a callback inside of the callback.
static int section[6];
struct Guard {
    Guard() {
        EnterCriticalSection(section);
    }
    ~Guard() {
        LeaveCriticalSection(section);
    }
};
struct Work {
    int kind, result;
};
static int within(int kind);
static int __stdcall once(void **, void *argument, void **) {
    Work *work = (Work *)argument;
    int kind = work->kind, sum = 0;
    if (kind == 5)
        sum = within(2) + within(6);
    if (kind == 6) {
        sum = guarded(0) + guarded(1) + guarded(2);
    } else {
        Guard outer;
        sum += catcher(kind & 3);
        try {
            Guard inner;
            throw 7;
        } catch (int value) {
            sum += value * 1000;
        }
    }
    SetLastError(GetLastError() + 1);
    work->result = sum;
    return 1;
}
static int within(int kind) {
    void *state = 0;
    Work work = {kind, 0};
    return InitOnceExecuteOnce(&state, once, &work, 0) ? work.result : -1;
}

static u32 failed;
static void check(int number, bool good) {
    if (!good && !failed)
        failed = (u32)number;
}

#ifdef UNCAUGHT
namespace std {
class exception {
    const char *text;
    bool owned;

public:
    exception(const char *text) : text(text), owned(false) {}
    virtual ~exception() {}
    virtual const char *what() const {
        return text;
    }
};
}
struct Failure : Other, std::exception {
    Failure() : std::exception("no window") {}
};
#endif

extern "C" void __cdecl entry() {
#ifdef UNCAUGHT
    throw Failure();
#endif
    char text[128];
    wchar_t wide[32];
    sprintf(text, "%s %d %5.2f %I64d %c %08x", "a", -3, 2.5, 1234567890123ll, 'z', 0xabcu);
    check(1, !strcmp(text, "a -3  2.50 1234567890123 z 00000abc"));
    check(2, _snprintf(text, 4, "%d", 123456) == -1 && text[3] == '4');
    check(3, swprintf_s(wide, 32, L"%s-%d", L"wide", 7) == 6 && wide[5] == '7');
    int a = 0, b = 0;
    double real = 0;
    check(4, sscanf("12 34 0.5", "%d %d %lf", &a, &b, &real) == 3 && a == 12 && b == 34 && real == 0.5);
    int data[] = {5, 1, 4, 2, 3};
    qsort(data, 5, 4, ascending);
    check(5, data[0] == 1 && data[2] == 3 && data[4] == 5);
    fprintf(_iob[1], "standard output\n");
    check(6, !fflush(_iob[1]));
    check(10, catcher(0) == 1 && !alive);
    check(11, catcher(1) == 41 && !alive);
    check(12, catcher(2) == 42 && !alive);
    check(13, catcher(3) == 't' && !alive);
    check(14, catcher(4) == 99 && !alive);
    int all = nested();
    check(15, all == 3000 + 500 + 70 + 5 && !alive);
    for (int i = 0; i < 1000; ++i)
        check(16, catcher(i & 3) != 0 && !alive);
    check(20, guarded(0) == 123);
    check(21, guarded(1) == 123);
    check(22, guarded(2) == 123);
    check(23, jumps() == 33);
    InitializeCriticalSection(section);
    for (int i = 0; i < 300; ++i) {
        Guard guard;
        SetLastError(GetLastError());
    }
    for (int i = 0; i < 100; ++i) {
        check(30, within(1) == 7041 && !alive);
        check(31, within(2) == 7042 && !alive);
        check(32, within(6) == 369);
        check(33, within(5) == 7042 + 369 + 7041 && !alive);
    }
    ExitProcess(failed ? 0x33320100 + failed : 0x33320003);
}
