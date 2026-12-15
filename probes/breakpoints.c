#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#ifndef BLACK_UNHANDLED
static volatile unsigned count;

static LONG CALLBACK resume(EXCEPTION_POINTERS *p) {
    if (p->ExceptionRecord->ExceptionCode != EXCEPTION_BREAKPOINT ||
        (uintptr_t)p->ExceptionRecord->ExceptionAddress != p->ContextRecord->Rip ||
        *(BYTE *)p->ContextRecord->Rip != 0xcc)
        return EXCEPTION_CONTINUE_SEARCH;
    count++;
    p->ContextRecord->Rip++;
    return EXCEPTION_CONTINUE_EXECUTION;
}
#endif

uint64_t entry(void) {
#ifdef BLACK_UNHANDLED
    __asm__ volatile ("int3");
    return 1;
#else
    void *handler = AddVectoredExceptionHandler(1, resume);
    if (!handler)
        return 1;
    for (unsigned i = 0; i < 1024; ++i)
        __asm__ volatile ("int3" ::: "memory");
    if (!RemoveVectoredExceptionHandler(handler) || count != 1024)
        return 2;
    return 0x494e5433;
#endif
}
