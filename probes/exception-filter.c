#include <windows.h>
#include <stdint.h>

static unsigned calls;
static EXCEPTION_POINTERS *expected;

static LONG WINAPI filter(EXCEPTION_POINTERS *p) {
    ++calls;
    if (p != expected || p->ExceptionRecord->ExceptionCode != 0xe0123456)
        return -2;
    p->ContextRecord->Rbx += 23;
    return calls == 1 ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

uint64_t entry(void) {
    static EXCEPTION_RECORD record = {.ExceptionCode = 0xe0123456};
    static CONTEXT ctx = {.Rbx = 50};
    EXCEPTION_POINTERS p = {&record, &ctx};
    expected = &p;
    if (UnhandledExceptionFilter(&p) != EXCEPTION_EXECUTE_HANDLER)
        return 1;
    if (SetUnhandledExceptionFilter(filter) != NULL ||
        UnhandledExceptionFilter(&p) != EXCEPTION_CONTINUE_EXECUTION || calls != 1 || ctx.Rbx != 73)
        return 2;
    record.ExceptionFlags = EXCEPTION_NESTED_CALL;
    if (UnhandledExceptionFilter(&p) != EXCEPTION_CONTINUE_SEARCH || calls != 1)
        return 3;
    record.ExceptionFlags = 0;
    if (UnhandledExceptionFilter(&p) != EXCEPTION_EXECUTE_HANDLER || calls != 2 || ctx.Rbx != 96)
        return 4;
    if (SetUnhandledExceptionFilter(NULL) != filter ||
        UnhandledExceptionFilter(&p) != EXCEPTION_EXECUTE_HANDLER || calls != 2)
        return 5;
    return 0x53454846;
}
