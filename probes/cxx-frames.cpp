// Compile for Microsoft's ABI. Clang emits FH3 maps on x64.
#define IN extern "C" __declspec(dllimport)
IN void ExitProcess(unsigned);
IN void *SetUnhandledExceptionFilter(int (*)(void **));
IN void (*set_terminate(void (*)()))();
extern "C" int _fltused = 0;
__asm__(".data\n.globl \"??_7type_info@@6B@\"\n\"??_7type_info@@6B@\": .quad 0\n.text");

static volatile int alive;
struct First { int pad = 123; };
struct Base {
    int value;
    Base(int v) : value(v) { ++alive; }
    Base(const Base &b) : value(b.value) { ++alive; }
    ~Base() { --alive; }
};
struct Derived : First, Base {
    Derived() : Base(42) {}
};
struct Fails {
    Fails() { throw 3; }
};

__declspec(noinline) static void raise_it(int n) {
    Base local(8);
    if (n == 0)
        throw Derived();
    throw n;
}

__declspec(noinline) static void rethrow() {
    try {
        raise_it(0);
    } catch (const Base &b) {
        if (b.value == 42 && alive == 1)
            throw;
    }
}

__declspec(noinline) static int nested() {
    try {
        raise_it(1);
    } catch (int i) {
        try {
            raise_it(i + 1);
        } catch (int j) {
            if (j == 2)
                Fails object;
        }
    }
    return 0;
}

#ifdef NOEXCEPT
static void stopped() { ExitProcess(42); }
__declspec(noinline) static void no_throw() noexcept { raise_it(7); }
#elif defined(TOP)
static int top(void **p) {
    auto *record = static_cast<unsigned *>(p[0]);
    if (record[0] == 0xe06d7363 && record[6] == 4 && record[8] == 0x19930520)
        ExitProcess(42);
    return 0;
}
#endif

#ifdef MIXED
extern "C" void raise_error();
extern "C" void through_fh3() {
    Base local(9);
    raise_error();
}
extern "C" int trial();
#endif

#ifdef THREAD
IN void *CreateThread(void *, unsigned long long, unsigned (*)(void *), void *, unsigned, unsigned *);
IN unsigned WaitForSingleObject(void *, unsigned);
IN int GetExitCodeThread(void *, unsigned *);
IN int CloseHandle(void *);

struct Cleanup {
    int *result;
    ~Cleanup() {
        try {
            raise_it(17);
        } catch (int i) {
            *result = i;
        }
    }
};

__declspec(noinline) static void unwind(int *result) {
    Cleanup cleanup{result};
    raise_it(25);
}

static unsigned worker(void *) {
    int result = 0;
    try {
        unwind(&result);
    } catch (int n) {
        if (alive || n != 25 || result != 17)
            return 1;
        try {
            raise_it(n + result);
        } catch (int answer) {
            return alive ? 2 : answer;
        }
    }
    return 3;
}
#endif

extern "C" int entry() {
#ifdef THREAD
    void *thread = CreateThread(nullptr, 0, worker, nullptr, 0, nullptr);
    unsigned result;
    if (!thread || WaitForSingleObject(thread, 10000) || !GetExitCodeThread(thread, &result))
        return 5;
    CloseHandle(thread);
    return result;
#elif defined(MIXED)
    int result = trial();
    return result == 0x46483401 && !alive ? 42 : 5;
#elif defined(NOEXCEPT)
    set_terminate(stopped);
    void (*volatile call)() = no_throw;
    try { call(); } catch (...) { return 8; }
#elif defined(TOP)
    SetUnhandledExceptionFilter(top);
    raise_it(9);
#else
    try {
        rethrow();
        return 1;
    } catch (Base b) {
        if (b.value != 42 || alive != 2)
            return 2;
    }
    if (alive)
        return 3;
    try {
        return nested();
    } catch (int k) {
        if (k == 3 && !alive)
            return 42;
    }
#endif
    return 4;
}
