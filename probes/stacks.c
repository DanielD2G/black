// Stacks as large as the header of the program says, or as a thread asks for. This program
// asks for 16 MiB, and all that are its own get them.
#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define HEADER ((SIZE_T)16 << 20)
#define DEEP ((SIZE_T)12 << 20)
#define BLOCKS 400
#define BLOCK 65000

static BYTE *blocks[BLOCKS];
static void *home;
static volatile LONG done;

// Goes down less than a page at a time and counts the marks that are gone on the way back.
__attribute__((noinline)) static uint32_t fill(uint32_t left, uint32_t seed) {
    volatile uint32_t mark[1000];
    for (int i = 0; i < 1000; i += 100) mark[i] = seed * (left + i);
    uint32_t lost = left > sizeof(mark) ? fill(left - sizeof(mark), seed) : 0;
    for (int i = 0; i < 1000; i += 100) lost += mark[i] != seed * (left + i);
    return lost;
}

// 0 if the stack of this thread has that many bytes and most of them hold what is written.
static DWORD WINAPI deep(void *least) {
    ULONG_PTR low, high;
    GetCurrentThreadStackLimits(&low, &high);
    if (high - low < (SIZE_T)least) return 1;
    return fill(DEEP, 0x9e3779b1) ? 2 : 0;
}

static int thread(SIZE_T size, DWORD flags, SIZE_T least) {
    HANDLE thread = CreateThread(NULL, size, deep, (void *)least, flags, NULL);
    DWORD code;
    CHECK(thread && WaitForSingleObject(thread, INFINITE) == WAIT_OBJECT_0);
    CHECK(GetExitCodeThread(thread, &code) && CloseHandle(thread));
    CHECK(!code);
    return 0;
}

static void WINAPI fiber(void *out) {
    *(DWORD *)out = deep((void *)HEADER);
    SwitchToFiber(home);
}

static void CALLBACK task(PTP_CALLBACK_INSTANCE instance, void *event) {
    done = deep((void *)HEADER) ? 2 : 1;
    SetEventWhenCallbackReturns(instance, event);
}

int WINAPI entry(void) {
    CHECK(!deep((void *)HEADER));
    // The memory of the program begins where the stack ends.
    for (int i = 0; i < BLOCKS; ++i) {
        blocks[i] = HeapAlloc(GetProcessHeap(), 0, BLOCK);
        CHECK(blocks[i]);
        FillMemory(blocks[i], BLOCK, i);
    }
    CHECK(!deep((void *)HEADER));
    for (int i = 0; i < BLOCKS; ++i)
        for (int j = 0; j < BLOCK; ++j) CHECK(blocks[i][j] == (BYTE)i);

    int line = thread(0, 0, HEADER);
    // What is to be committed at once does not make it smaller, only larger.
    if (!line) line = thread(65536, 0, HEADER);
    if (!line) line = thread(20 << 20, 0, 20 << 20);
    if (!line) line = thread(13 << 20, STACK_SIZE_PARAM_IS_A_RESERVATION, 13 << 20);
    if (line) return line;

    DWORD code = 3;
    void *other = CreateFiber(0, fiber, &code);
    home = ConvertThreadToFiber(NULL);
    CHECK(other && home);
    SwitchToFiber(other);
    CHECK(!code);
    DeleteFiber(other);

    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    CHECK(event && TrySubmitThreadpoolCallback(task, event, NULL));
    CHECK(WaitForSingleObject(event, 20000) == WAIT_OBJECT_0 && done == 1);
    return 0x5354434b;
}
