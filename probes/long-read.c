// Files that a program reads whole with a single call, however large they are, while its
// other threads go on. The memory for it has no room for more. tools/check-reads makes the file. It is all zeros, but the last word
// of every mebibyte holds its number times 0x9e3779b1.
#define _WIN32_WINNT 0x0602
#include <io.h>
#include <stdint.h>
#include <stdio.h>
#include <windows.h>

#define STEP (1u << 18)
#define STEPS 200u
#define SIZE (STEPS * STEP * 4)
#define TURNS 10
#ifdef _WIN64
#define WAYS 6
#else
#define WAYS 4
#endif

static uint32_t *memory;
static volatile LONG turns, stop;

// Every turn changes the memory map, for which the whole program has to stand still.
static DWORD WINAPI work(void *unused) {
    (void)unused;
    while (!stop) {
        volatile uint32_t *p = VirtualAlloc(NULL, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (!p || *p)
            return 1;
        *p = 1;
        if (!VirtualFree((void *)p, 0, MEM_RELEASE))
            return 1;
        InterlockedIncrement(&turns);
    }
    return 0;
}

static BOOL arrived(void) {
    for (uint32_t i = 1; i <= STEPS; ++i)
        if (memory[i * STEP - 1] != i * 0x9e3779b1u || memory[i * STEP - 2])
            return FALSE;
    return TRUE;
}

static HANDLE find(DWORD flags) {
    return CreateFileW(L"long.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, flags, NULL);
}

static DWORD plain(void) {
    DWORD bytes = 0;
    HANDLE file = find(0);
    BOOL ok = ReadFile(file, memory, SIZE, &bytes, NULL) && SetFilePointer(file, 0, NULL, FILE_CURRENT) == SIZE;
    return CloseHandle(file) && ok ? bytes : 0;
}

static DWORD event(void) {
    DWORD bytes = 0;
    HANDLE file = find(FILE_FLAG_OVERLAPPED);
    OVERLAPPED ov = {.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL)};
    BOOL ok = (ReadFile(file, memory, SIZE, NULL, &ov) || GetLastError() == ERROR_IO_PENDING) &&
              !WaitForSingleObject(ov.hEvent, 20000) && GetOverlappedResult(file, &ov, &bytes, FALSE);
    return CloseHandle(ov.hEvent) && CloseHandle(file) && ok ? bytes : 0;
}

static DWORD port(void) {
    DWORD bytes = 0;
    ULONG_PTR key = 0;
    OVERLAPPED ov = {0}, *done = NULL;
    HANDLE file = find(FILE_FLAG_OVERLAPPED), queue = CreateIoCompletionPort(file, NULL, 7, 0);
    BOOL ok = (ReadFile(file, memory, SIZE, NULL, &ov) || GetLastError() == ERROR_IO_PENDING) &&
              GetQueuedCompletionStatus(queue, &bytes, &key, &done, 20000) && key == 7 && done == &ov;
    return CloseHandle(file) && CloseHandle(queue) && ok ? bytes : 0;
}

static DWORD told;

static void CALLBACK note(DWORD error, DWORD bytes, OVERLAPPED *ov) {
    told = error || !ov ? 0 : bytes;
}

static DWORD callback(void) {
    HANDLE file = find(FILE_FLAG_OVERLAPPED);
    OVERLAPPED ov = {0};
    told = 0;
    // Nobody hears of it before this thread waits.
    BOOL ok = ReadFileEx(file, memory, SIZE, &ov, note) && !told && SleepEx(20000, TRUE) == WAIT_IO_COMPLETION;
    return CloseHandle(file) && ok ? told : 0;
}

#ifdef _WIN64
static DWORD stream(void) {
    FILE *file = fopen("long.bin", "rb");
    if (!file)
        return 0;
    // One byte more than there is.
    size_t bytes = fread(memory, 1, SIZE + 1, file);
    BOOL ok = feof(file) && !ferror(file);
    return !fclose(file) && ok ? bytes : 0;
}

static DWORD descriptor(void) {
    FILE *file = fopen("long.bin", "rb");
    if (!file)
        return 0;
    int bytes = _read(_fileno(file), memory, SIZE);
    return fclose(file) ? 0 : bytes;
}
#endif

static DWORD (*const ways[])(void) = {plain, event, port, callback,
#ifdef _WIN64
                                      stream, descriptor
#endif
};

static DWORD WINAPI ask(void *unused) {
    (void)unused;
    return plain();
}

// Nothing may arrive any more once the thread that asked is gone.
static BOOL ended(void) {
    memory = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    HANDLE reader = memory ? CreateThread(NULL, 0, ask, NULL, 0, NULL) : NULL;
    if (!reader)
        return FALSE;
    while (!*(volatile uint32_t *)&memory[STEP - 1])
        Sleep(0);
    if (!TerminateThread(reader, 5) || WaitForSingleObject(reader, 20000))
        return FALSE;
    for (uint32_t i = 1; i <= STEPS; ++i)
        memory[i * STEP - 1] = 0;
    Sleep(200);
    for (uint32_t i = 1; i <= STEPS; ++i)
        if (memory[i * STEP - 1])
            return FALSE;
    return CloseHandle(reader) && VirtualFree(memory, 0, MEM_RELEASE);
}

int entry(void) {
#ifdef _WIN64
    // The same with no other thread.
    memory = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!memory || stream() != SIZE || !arrived() || !VirtualFree(memory, 0, MEM_RELEASE))
        return 8;
#endif
    HANDLE worker = CreateThread(NULL, 0, work, NULL, 0, NULL);
    DWORD code;
    if (!worker)
        return 1;
    for (int way = 0; way < WAYS; ++way) {
        // A busy machine may not let the other thread run just then.
        for (int round = 0, seen = 0; seen < TURNS; ++round) {
            memory = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            if (!memory || round == 50)
                return 10 * way + 2;
            LONG before = turns;
            DWORD bytes = ways[way]();
            seen += turns - before;
            if (bytes != SIZE)
                return 10 * way + 3;
            if (!arrived())
                return 10 * way + 4;
            if (!VirtualFree(memory, 0, MEM_RELEASE))
                return 10 * way + 5;
        }
    }
    if (!ended())
        return 6;
    stop = 1;
    if (WaitForSingleObject(worker, 20000) || !GetExitCodeThread(worker, &code) || code)
        return 7;
    return 0x4c4f4e47;
}
