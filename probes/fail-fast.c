// A program that gives up with RaiseFailFastException. None of its handlers is asked, and its code
// is the one of the exception it hands over, or else STATUS_FAIL_FAST_EXCEPTION.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>

static LONG WINAPI handler(EXCEPTION_POINTERS *p) {
    (void)p;
    ExitProcess(1);
}

unsigned entry(void) {
    if (!AddVectoredExceptionHandler(1, handler)) return 2;
    SetUnhandledExceptionFilter(handler);
#ifdef RECORD
    EXCEPTION_RECORD record = {0};
    record.ExceptionCode = 0xe0001234;
    record.ExceptionFlags = EXCEPTION_NONCONTINUABLE;
    record.ExceptionAddress = (void *)handler;
    RaiseFailFastException(&record, NULL, 0);
#else
    RaiseFailFastException(NULL, NULL, FAIL_FAST_GENERATE_EXCEPTION_ADDRESS);
#endif
    return 3;
}
