#include <stdint.h>
#include <process.h>
#include <corecrt_startup.h>

__declspec(dllimport) void __cdecl _register_thread_local_exe_atexit_callback(
    void (__stdcall *)(void *, unsigned long, void *));

static volatile unsigned order;

static void __stdcall tls(void *module, unsigned long reason, void *reserved) {
    if (module || reason || reserved || order) _exit(10);
    order = 1;
}

static void added(void) {
    order = order * 10 + 3;
}

static void second(void) {
    order = order * 10 + 2;
    if (_crt_atexit(added)) _exit(11);
}

static void first(void) {
    order = order * 10 + 4;
}

static void unexpected(void) {
    _exit(12);
}

static void finish(void) {
    // A skipped callback would expose the original exit code instead.
    _exit(order == 12344 ? (int)0xc7e01234u : 13);
}

uint64_t entry(void) {
    _register_thread_local_exe_atexit_callback(tls);
    if (_crt_at_quick_exit(unexpected) || _crt_atexit(first) || _crt_atexit(second)) return 1;
    _c_exit();
    if (order) return 2;
    _cexit();
    if (order != 1234) return 3;
    _cexit();
    if (order != 1234) return 4;
    if (_crt_atexit(unexpected) || _crt_atexit(finish) || _crt_atexit(first)) return 5;
    exit(6);
}
