// Functions of Windows that Black has not, imported by name. One whose type is a status has to
// fail: zero is success, and the program would read what nobody wrote. Any other answers zero.
#define WIN32_LEAN_AND_MEAN
#define WIN32_NO_STATUS
#define RegFlushKey declared
#include <windows.h>
#undef RegFlushKey
#undef WIN32_NO_STATUS
#include <ntstatus.h>
typedef LONG NTSTATUS;
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

// An import without a library for the linker.
#define TEXT_OF(x) #x
#define PREFIX(x) TEXT_OF(x)
#define SYMBOL(name) PREFIX(__USER_LABEL_PREFIX__) #name
#ifdef _WIN64
#define LIST(name) ".rva " #name "_hint\n .long 0\n .quad 0\n"
#else
#define LIST(name) ".rva " #name "_hint\n .long 0\n"
#endif
#define IMPORT(name, library) \
    extern void *const name; \
    __asm__(".section .idata$2,\"w\"\n .rva " #name "_list\n .long 0,0\n .rva " #name "_library," SYMBOL(name) "\n" \
            ".section .idata$4,\"w\"\n" #name "_list: " LIST(name) \
            ".section .idata$5,\"w\"\n .globl " SYMBOL(name) "\n" SYMBOL(name) ": " LIST(name) \
            ".section .idata$6,\"w\"\n" #name "_hint: .short 0\n .asciz \"" #name "\"\n .balign 2\n" \
            ".section .idata$7,\"w\"\n" #name "_library: .asciz \"" library "\"\n .balign 4\n.text\n")
#define ASK(name, types, ...) (((LONG (WINAPI *) types)name)(__VA_ARGS__))

IMPORT(CM_Is_Version_Available, "cfgmgr32.dll");
IMPORT(CM_Is_Version_Available_Ex, "setupapi.dll");
IMPORT(NtRenameKey, "ntdll.dll");
IMPORT(CoRegisterChannelHook, "ole32.dll");
IMPORT(CoTestCancel, "api-ms-win-core-com-l1-1-0.dll");
IMPORT(DwmAttachMilContent, "dwmapi.dll");
IMPORT(MFCreateMFByteStreamWrapper, "mfplat.dll");
IMPORT(DoDragDrop, "ole32.dll");
IMPORT(SHCreateItemFromParsingName, "shell32.dll");
IMPORT(RegFlushKey, "advapi32.dll");
IMPORT(timeKillEvent, "winmm.dll");
IMPORT(OleBuildVersion, "ole32.dll");
IMPORT(CoBuildVersion, "ole32.dll");
IMPORT(CoIsOle1Class, "ole32.dll");
IMPORT(DwmDefWindowProc, "dwmapi.dll");
#ifdef _WIN64
// The rest of the families, with names that nobody will ever have. A 32-bit program can only
// call what the table of signatures knows.
IMPORT(RtlRunOnceExecuteOnce, "ntdll.dll");
IMPORT(RtlUTF8ToUnicodeN, "ntdll.dll");
IMPORT(RtlAcquirePrivilege, "ntdll.dll");
IMPORT(ZwBlackAbsent, "ntdll.dll");
IMPORT(LdrBlackAbsent, "ntdll.dll");
IMPORT(WerBlackAbsent, "wer.dll");
IMPORT(DXCoreBlackAbsent, "dxcore.dll");
IMPORT(DXGIBlackAbsent, "dxgi.dll");
IMPORT(CreateDXGIBlackAbsent, "dxgi.dll");
IMPORT(D3D11BlackAbsent, "d3d11.dll");
IMPORT(CreateDirect3D11BlackAbsent, "d3d11.dll");
IMPORT(D3D12BlackAbsent, "d3d12.dll");
IMPORT(D3DBlackAbsent, "d3dcompiler_47.dll");
IMPORT(OleBlackAbsent, "ole32.dll");
IMPORT(StgBlackAbsent, "ole32.dll");
IMPORT(CreateStreamBlackAbsent, "ole32.dll");
IMPORT(CLSIDFromBlackAbsent, "ole32.dll");
IMPORT(D2D1CreateBlackAbsent, "d2d1.dll");
IMPORT(DWriteCreateBlackAbsent, "dwrite.dll");
IMPORT(D3DKMTBlackAbsent, "gdi32.dll");
IMPORT(BCryptBlackAbsent, "bcrypt.dll");
IMPORT(GdiplusStartup, "gdiplus.dll");
IMPORT(GdipBlackAbsent, "gdiplus.dll");
IMPORT(UuidBlackAbsent, "rpcrt4.dll");
IMPORT(ConvertInterfaceBlackAbsent, "iphlpapi.dll");
IMPORT(NetBlackAbsent, "netapi32.dll");
IMPORT(WNetBlackAbsent, "mpr.dll");
IMPORT(DnsQuery_BlackAbsent, "dnsapi.dll");
IMPORT(CM_BlackAbsent, "cfgmgr32.dll");
IMPORT(WSABlackAbsent, "ws2_32.dll");
IMPORT(GdipAlloc, "gdiplus.dll");
IMPORT(UuidHash, "rpcrt4.dll");
IMPORT(RtlBlackAbsent, "ntdll.dll");
IMPORT(BlackAbsent, "d3d12.dll");
#endif

DWORD WINAPI entry(void) {
    static const GUID none;
    LRESULT result;
    void *out;
    // The second call of an import goes another way.
    for (int again = 0; again < 2; ++again) {
        CHECK(!ASK(CM_Is_Version_Available, (WORD), 0xffff));
        CHECK(!ASK(CM_Is_Version_Available_Ex, (WORD, void *), 0xffff, NULL));
        CHECK(ASK(NtRenameKey, (void *, void *), 0, 0) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(CoRegisterChannelHook, (const GUID *, void *), &none, 0) == E_NOTIMPL);
        CHECK(ASK(CoTestCancel, (void)) == E_NOTIMPL);
        CHECK(ASK(DwmAttachMilContent, (HWND), 0) == E_NOTIMPL);
        CHECK(ASK(MFCreateMFByteStreamWrapper, (void *, void **), 0, &out) == E_NOTIMPL);
        CHECK(ASK(DoDragDrop, (void *, void *, DWORD, DWORD *), 0, 0, 0, NULL) == E_NOTIMPL);
        CHECK(ASK(SHCreateItemFromParsingName, (const WCHAR *, void *, const GUID *, void **), L"", 0, &none, &out) ==
              E_NOTIMPL);
        CHECK(ASK(RegFlushKey, (HKEY), HKEY_CURRENT_USER) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(timeKillEvent, (UINT), 1) == 8 /* MMSYSERR_NOTSUPPORTED */);
        // Two numbers and two truths.
        CHECK(!ASK(OleBuildVersion, (void)));
        CHECK(!ASK(CoBuildVersion, (void)));
        CHECK(!ASK(CoIsOle1Class, (const GUID *), &none));
        CHECK(!ASK(DwmDefWindowProc, (HWND, UINT, WPARAM, LPARAM, LRESULT *), 0, 0, 0, 0, &result));
#ifdef _WIN64
        CHECK(ASK(RtlRunOnceExecuteOnce, (void *, void *, void *, void **), NULL, NULL, NULL, &out) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(RtlUTF8ToUnicodeN, (WCHAR *, ULONG, ULONG *, const char *, ULONG), NULL, 0, NULL, "", 0) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(RtlAcquirePrivilege, (ULONG *, ULONG, ULONG, void **), NULL, 0, 0, &out) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(ZwBlackAbsent, (void)) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(LdrBlackAbsent, (void)) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(WerBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(DXCoreBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(DXGIBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(CreateDXGIBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(D3D11BlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(CreateDirect3D11BlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(D3D12BlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(D3DBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(OleBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(StgBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(CreateStreamBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(CLSIDFromBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(D2D1CreateBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(DWriteCreateBlackAbsent, (void)) == E_NOTIMPL);
        CHECK(ASK(D3DKMTBlackAbsent, (void)) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(BCryptBlackAbsent, (void)) == STATUS_NOT_IMPLEMENTED);
        CHECK(ASK(GdiplusStartup, (ULONG_PTR *, const void *, void *), 0, 0, 0) == 6 /* NotImplemented */);
        CHECK(ASK(GdipBlackAbsent, (void)) == 6);
        CHECK(ASK(UuidBlackAbsent, (void)) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(ConvertInterfaceBlackAbsent, (void)) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(NetBlackAbsent, (void)) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(WNetBlackAbsent, (void)) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(DnsQuery_BlackAbsent, (void)) == ERROR_CALL_NOT_IMPLEMENTED);
        CHECK(ASK(CM_BlackAbsent, (void)) == 0x20 /* CR_CALL_NOT_IMPLEMENTED */);
        // INVALID_SOCKET has the width of a pointer, and SOCKET_ERROR is its lower half.
        CHECK(((INT_PTR (WINAPI *)(void))WSABlackAbsent)() == -1);
        // An address and a number.
        CHECK(!((void *(WINAPI *)(size_t))GdipAlloc)(1));
        CHECK(!ASK(UuidHash, (void *, void *), 0, 0));
        // Nobody says what these return.
        CHECK(!ASK(RtlBlackAbsent, (void)));
        CHECK(!ASK(BlackAbsent, (void)));
#endif
    }
    return 0x41425354;
}
