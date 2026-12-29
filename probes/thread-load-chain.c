#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// The writer updates x, then y, then publishes a node which holds the same
// round. The reader loads the pointer, the node through it and then x. x86
// keeps the three loads in order, so x and y can never be older than the
// pointer, nor may the node. Each location has a distinct cache line.
typedef struct { volatile LONG64 word; char pad[120]; } Line;
enum { nodes = 64, rounds = 20000000 };
static Line x, y, node[nodes];
static volatile LONG64 *volatile published = &node[0].word;
static volatile LONG stop;

static DWORD WINAPI writer(void *unused) {
    (void)unused;
    for (LONG64 i = 1; i <= rounds; ++i) {
        volatile LONG64 *next = &node[i % nodes].word;
        __asm__ volatile(
            "movq %4,%0\n\tmovq %4,%1\n\tmovq %4,(%3)\n\tmovq %3,%2"
            : "=m"(x.word), "=m"(y.word), "=m"(published)
            : "r"(next), "r"(i) : "memory");
    }
    stop = 1;
    return 0;
}

DWORD entry(void) {
    HANDLE thread = CreateThread(NULL, 0, writer, NULL, 0, NULL);
    if (!thread) return 1;
    DWORD seen = 0;
    LONG64 last = 0;
    while (!stop) {
        LONG64 a, b, c;
        // Loads 1 and 2 form the chain. The other two follow it.
        __asm__ volatile(
            "movq %3,%%rax\n\tmovq (%%rax),%0\n\tmovq %4,%1\n\tmovq %5,%2"
            : "=&r"(a), "=&r"(b), "=&r"(c)
            : "m"(published), "m"(y.word), "m"(x.word) : "rax", "memory");
        if (b < a || c < b) return 2;
        if (a < last) return 3;
        seen += a != last;
        last = a;
    }
    if (WaitForSingleObject(thread, 5000)) return 4;
    CloseHandle(thread);
    return seen > 1000 ? 0x4c430000u : 5;
}
