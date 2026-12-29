#define WIN32_LEAN_AND_MEAN
#include <windows.h>

static RUNTIME_FUNCTION record = { .BeginAddress = 16, .EndAddress = 24, .UnwindData = 32 };
static unsigned visits;
static DWORD64 base;

static PRUNTIME_FUNCTION CALLBACK lookup(DWORD64 pc, void *context) {
    if (context != &record || pc < base || pc >= base + 64)
        ExitProcess(7);
    ++visits;
    return pc == base + 17 ? &record : NULL;
}

static EXCEPTION_DISPOSITION resume(EXCEPTION_RECORD *ex, void *frame, CONTEXT *ctx, void *dispatch) {
    (void)frame, (void)dispatch;
    if (ex->ExceptionCode != EXCEPTION_ILLEGAL_INSTRUCTION || ctx->Rip != base + 17)
        return ExceptionContinueSearch;
    ctx->Rip += 2;
    ctx->Rax = 42;
    return ExceptionContinueExecution;
}

DWORD entry(void) {
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    __typeof__(&RtlInstallFunctionTableCallback) install =
        (void *)GetProcAddress(nt, "RtlInstallFunctionTableCallback");
    if (!install)
        return 1;
    base = (DWORD64)VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    DWORD64 id = base | 3, owner = 0;
    if (!base || install(base, base, 64, lookup, &record, NULL) ||
        !install(id, base, 64, lookup, &record, NULL))
        return 2;
    if (RtlLookupFunctionEntry(base + 64, &owner, NULL) || visits)
        return 3;
    if (RtlLookupFunctionEntry(base + 24, &owner, NULL) || visits != 1)
        return 4;
    for (unsigned i = 0; i != 2; ++i) {
        if (RtlLookupFunctionEntry(base + 17, &owner, NULL) != &record ||
            owner != base || visits != i + 2)
            return 5;
    }
    // An actual search must use the callback as well. The handler is a local jump stub.
    BYTE *code = (BYTE *)base;
    code[16] = 0x90;
    code[17] = 0x0f;
    code[18] = 0x0b;
    code[19] = 0xc3;
    code[32] = 1 | (UNW_FLAG_EHANDLER << 3);
    code[36] = 48;
    code[48] = 0x48;
    code[49] = 0xb8;
    DWORD64 handler = (DWORD64)resume;
    __builtin_memcpy(code + 50, &handler, sizeof handler);
    code[58] = 0xff;
    code[59] = 0xe0;
    DWORD old;
    if (!VirtualProtect(code, 4096, PAGE_EXECUTE_READ, &old) ||
        !FlushInstructionCache(GetCurrentProcess(), code, 64) ||
        ((DWORD (*)(void))(code + 16))() != 42 || visits != 4)
        return 8;
    if (!RtlDeleteFunctionTable((PRUNTIME_FUNCTION)id) ||
        RtlDeleteFunctionTable((PRUNTIME_FUNCTION)id) ||
        RtlLookupFunctionEntry(base + 17, &owner, NULL) || visits != 4)
        return 6;
    return 42;
}
