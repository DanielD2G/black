#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// Each word has a distinct cache line. The two workers publish completion
// after their unfenced store/load pair. The coordinator resets only at rest.
typedef struct { volatile LONG word; char pad[124]; } Line;
static Line x[2], ready[2], done[2], start;
static LONG observed[2];
enum { rounds = 32768 };

// PAUSE is only a hint. Yield the host CPU after a bounded spin if the
// other pthread is descheduled. Keep the measured pair free of calls.
static inline void wait_for(Line *line, LONG round) {
    for (unsigned spins = 0; line->word != round; ++spins) {
        YieldProcessor();
        if ((spins & 1023) == 1023) SwitchToThread();
    }
}

static DWORD WINAPI worker(void *arg) {
    unsigned id = (unsigned)(uintptr_t)arg;
    for (LONG i = 1; i <= rounds; ++i) {
        InterlockedExchange(&ready[id].word, i);
        wait_for(&start, i);
        LONG value;
        __asm__ volatile("movl $1,%1\n\tmovl %2,%0"
            : "=r"(value), "=m"(x[id].word) : "m"(x[id ^ 1].word) : "memory");
        observed[id] = value;
        InterlockedExchange(&done[id].word, i);
    }
    return 0;
}

DWORD entry(void) {
    HANDLE threads[2];
    for (uintptr_t id = 0; id < 2; ++id) {
        threads[id] = CreateThread(NULL, 0, worker, (void *)id, 0, NULL);
        if (!threads[id]) return 1;
    }
    DWORD both_zero = 0;
    for (LONG i = 1; i <= rounds; ++i) {
        wait_for(&ready[0], i);
        wait_for(&ready[1], i);
        x[0].word = x[1].word = 0;
        InterlockedExchange(&start.word, i);
        wait_for(&done[0], i);
        wait_for(&done[1], i);
        MemoryBarrier();
        if (x[0].word != 1 || x[1].word != 1 ||
            (unsigned)observed[0] > 1 || (unsigned)observed[1] > 1) return 2;
        both_zero += !(observed[0] | observed[1]);
    }
    if (WaitForMultipleObjects(2, threads, TRUE, 5000)) return 3;
    CloseHandle(threads[0]);
    CloseHandle(threads[1]);
    return 0x53540000u | both_zero;
}
