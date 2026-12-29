// Fibers of a 32-bit program: each one goes on behind its own switch, with its
// own registers, stack, exception handlers and data in the thread block.
#define _WIN32_WINNT 0x0601
#include "checked.h"

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define CODE 0xe0001234

struct worker {
    void *fiber;
    void *volatile to; // the fiber that runs after this one
    int number;
    volatile LONG steps, bad, handled;
    volatile uint32_t stack;
    INIT_ONCE once;
};

// On the stack, like the ones that a compiler makes.
struct guard {
    DWORD next;
    void *handler;
    struct worker *worker;
};

// Whether a fiber was above the stack of its thread, below it, or both.
static volatile LONG orders;

static uint32_t limits(uint32_t at) { return __readfsdword(8) <= at && at < __readfsdword(4); }

static void change(struct worker *w) {
    uint32_t argument = (uint32_t)w->to;
    checked((void *)SwitchToFiber, &argument, 1, &w->bad);
}

static int __cdecl resume(EXCEPTION_RECORD *record, void *frame, CONTEXT *context, void *other) {
    (void)context, (void)other;
    struct guard *guard = frame;
    if (record->ExceptionCode != CODE || !limits((uint32_t)frame)) return 1;
    ++guard->worker->handled;
    return 0; // go on where it was raised
}

static BOOL CALLBACK inside(INIT_ONCE *once, void *parameter, void **context) {
    struct worker *w = parameter;
    change(w);
    w->bad += once != &w->once || context != NULL;
    return TRUE;
}

static void WINAPI work(void *parameter) {
    struct worker *w = parameter;
    volatile int local = 1000 + w->number;
    w->stack = (uint32_t)&local;
    w->bad += __readfsdword(0) != ~0u;
    for (int i = 0;; ++i) {
        w->bad += GetCurrentFiber() != w->fiber || GetFiberData() != parameter || !IsThreadAFiber();
        w->bad += !limits((uint32_t)&local) || local != 1000 + w->number + i;
        ++local;
        ++w->steps;
        struct guard guard = {__readfsdword(0), resume, w};
        __writefsdword(0, (DWORD)&guard);
        // One of the switches happens while Windows calls the program.
        if (i == 1) w->bad += !InitOnceExecuteOnce(&w->once, inside, w, NULL);
        else change(w);
        RaiseException(CODE, 0, 0, NULL);
        w->bad += __readfsdword(0) != (DWORD)&guard;
        __writefsdword(0, guard.next);
    }
}

// Runs as the first fiber of its thread.
static uint32_t cycle(struct worker *pair) {
    struct worker me = {0};
    volatile int local = 5;
    me.fiber = ConvertThreadToFiber(&me);
    CHECK(me.fiber && GetCurrentFiber() == me.fiber && GetFiberData() == &me && limits((uint32_t)&local));
    DWORD handlers = __readfsdword(0), top = __readfsdword(4), bottom = __readfsdword(8);
    LONG steps = pair[0].steps;
    pair[0].to = pair[1].to = me.fiber;
    for (int i = 1; i <= 8; ++i) {
        me.to = pair[(i + 1) & 1].fiber;
        change(&me);
        CHECK(pair[0].steps == steps + (i + 1) / 2 && pair[1].steps == steps + i / 2);
        CHECK(GetCurrentFiber() == me.fiber && GetFiberData() == &me && local == 4 + i);
        CHECK(__readfsdword(0) == handlers && __readfsdword(4) == top && __readfsdword(8) == bottom);
        ++local;
    }
    // From one to the other, and back from there.
    pair[0].to = pair[1].fiber;
    me.to = pair[0].fiber;
    change(&me);
    CHECK(pair[0].steps == steps + 5 && pair[1].steps == steps + 5 && !me.bad);
    CHECK(!pair[0].bad && !pair[1].bad);
    orders |= pair[0].stack > (uint32_t)&local ? 1 : 2;
    CHECK(ConvertFiberToThread() && !IsThreadAFiber());
    return 0;
}

static DWORD WINAPI thread(void *parameter) { return cycle(parameter); }

static void WINAPI leave(void *parameter) { *(volatile LONG *)parameter = 1; }
static DWORD WINAPI last(void *parameter) {
    if (!ConvertThreadToFiber(NULL)) return 1;
    void *fiber = CreateFiber(0, leave, parameter);
    if (fiber) SwitchToFiber(fiber);
    return 2;
}

uint64_t entry(void) {
    static struct worker pairs[2][2];
    for (int k = 0; k < 4; ++k) {
        struct worker *w = &pairs[k >> 1][k & 1];
        w->number = k;
        w->fiber = CreateFiber(0, work, w);
        CHECK(w->fiber);
    }
    uint32_t line = cycle(pairs[0]);
    if (line) return line;
    // The other pair starts in a thread whose stack is behind theirs, and then
    // the first one goes on there.
    for (int k = 1; k >= 0; --k) {
        HANDLE h = CreateThread(NULL, 0, thread, pairs[k], 0, NULL);
        DWORD code = 1;
        CHECK(h && WaitForSingleObject(h, 10000) == WAIT_OBJECT_0 && GetExitCodeThread(h, &code) && CloseHandle(h));
        if (code) return code | (k + 1) << 12;
    }
    for (int k = 0; k < 4; ++k) {
        struct worker *w = &pairs[k >> 1][k & 1];
        CHECK(!w->bad && w->steps == (k < 2 ? 10 : 5) && w->handled == w->steps - 1);
        DeleteFiber(w->fiber);
    }
    CHECK(orders == 3);
    // The handle of a fiber that is gone can come back for another one.
    struct worker *w = &pairs[0][0];
    for (int i = 0; i < 8; ++i) {
        w->steps = w->handled = 0;
        w->once = (INIT_ONCE)INIT_ONCE_STATIC_INIT;
        struct worker me = {0};
        me.fiber = ConvertThreadToFiber(&me);
        me.to = w->fiber = CreateFiber(0, work, w);
        w->to = me.fiber;
        CHECK(me.fiber && w->fiber);
        change(&me);
        change(&me);
        CHECK(w->steps == 2 && !w->bad && !me.bad);
        DeleteFiber(w->fiber);
        CHECK(ConvertFiberToThread());
    }
    // A thread ends with the fiber that it runs.
    static volatile LONG left;
    HANDLE h = CreateThread(NULL, 0, last, (void *)&left, 0, NULL);
    CHECK(h && WaitForSingleObject(h, 10000) == WAIT_OBJECT_0 && left == 1 && CloseHandle(h));
    return 0x33320013;
}
