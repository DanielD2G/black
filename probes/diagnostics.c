#define _WIN32_WINNT 0x0602
#define PSAPI_VERSION 1
#include <windows.h>
#include <dbghelp.h>
#include <psapi.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
__declspec(dllimport) int WINAPI ReportFault(EXCEPTION_POINTERS *, DWORD);

static CONTEXT context;
static STACKFRAME64 frame;
static IMAGEHLP_MODULE64 module;
static IMAGEHLP_LINE64 line;
static SYMBOL_INFO_PACKAGE symbol;
static struct { IMAGEHLP_SYMBOL64 info; char extra[64]; } legacy;

__declspec(dllexport) __attribute__((noinline,noclone)) int capture(HANDLE process) {
    DWORD64 parent = (DWORD64)__builtin_return_address(0);
    RtlCaptureContext(&context);
    frame.AddrPC.Mode = frame.AddrStack.Mode = frame.AddrFrame.Mode = AddrModeFlat;
    frame.AddrPC.Offset = context.Rip;
    frame.AddrStack.Offset = context.Rsp;
    frame.AddrFrame.Offset = context.Rbp;
    HANDLE thread = GetCurrentThread();
    CHECK(StackWalk64(IMAGE_FILE_MACHINE_AMD64, process, thread, &frame, &context, 0,
                      SymFunctionTableAccess64, SymGetModuleBase64, 0));
    CHECK(frame.AddrPC.Offset == context.Rip && frame.AddrReturn.Offset == parent);
    CHECK(StackWalk64(IMAGE_FILE_MACHINE_AMD64, process, thread, &frame, &context, 0, 0, 0, 0));
    CHECK(frame.AddrPC.Offset == parent && context.Rip == parent);
    CHECK(!StackWalk64(IMAGE_FILE_MACHINE_I386, process, thread, &frame, &context, 0, 0, 0, 0));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER);
    return 0;
}

uint64_t entry(void) {
    HANDLE h = GetCurrentProcess();
    DWORD64 pc = (DWORD64)capture, base = (DWORD64)GetModuleHandleA(NULL), disp;
    PROCESS_MEMORY_COUNTERS_EX counters;
    CHECK(!GetProcessMemoryInfo(h, (void *)&counters, 1) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(GetProcessMemoryInfo(h, (void *)&counters, sizeof counters));
    CHECK(counters.cb == sizeof counters && counters.WorkingSetSize && counters.PrivateUsage);
    CHECK(!SymGetModuleBase64(h, pc) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(SymSetOptions(SYMOPT_UNDNAME) == SYMOPT_UNDNAME && SymGetOptions() == SYMOPT_UNDNAME);
    CHECK(SymInitialize(h, "symbols", TRUE) && SymInitialize(h, NULL, TRUE));
    char path[16];
    CHECK(!SymGetSearchPath(h, path, 3) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(SymGetSearchPath(h, path, sizeof path) && path[0] == 's' && !path[7]);
    CHECK(SymGetModuleBase64(h, pc) == base && SymFunctionTableAccess64(h, pc));
    module.SizeOfStruct = sizeof module;
    CHECK(SymGetModuleInfo64(h, pc, &module) && module.BaseOfImage == base && module.ImageSize);
    symbol.si.SizeOfStruct = sizeof(SYMBOL_INFO);
    symbol.si.MaxNameLen = 64;
    CHECK(SymFromAddr(h, pc+2, &disp, &symbol.si) && disp == 2 && symbol.si.Address == pc);
    CHECK(symbol.si.NameLen == 7 && symbol.si.Name[0] == 'c' && !((const char *)&symbol)[offsetof(SYMBOL_INFO, Name) + 7]);
    legacy.info.SizeOfStruct = sizeof(legacy.info);
    legacy.info.MaxNameLength = 64;
    CHECK(SymGetSymFromAddr64(h, pc, &disp, &legacy.info) && legacy.info.Address == pc && !disp);
    DWORD delta;
    line.SizeOfStruct = sizeof line;
    CHECK(!SymGetLineFromAddr64(h, pc, &delta, &line) && GetLastError() == ERROR_INVALID_ADDRESS);
    int r = capture(h);
    if (r) return r;
    CHECK(!MiniDumpWriteDump(h, GetCurrentProcessId(), INVALID_HANDLE_VALUE, MiniDumpNormal, 0, 0, 0));
    CHECK(GetLastError() == (DWORD)HRESULT_FROM_WIN32(ERROR_INVALID_HANDLE));
    CHECK(!ReportFault(NULL, 0));
    CHECK(SymCleanup(h) && !SymCleanup(h) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(SymInitialize(h, 0, FALSE) && !SymGetModuleBase64(h, pc));
    CHECK(SymLoadModule64(h, 0, 0, 0, base, 0) == base && SymGetModuleBase64(h, pc) == base);
    CHECK(SymCleanup(h));
    return 0x44424731;
}
