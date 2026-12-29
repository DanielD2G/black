// Functions that a 32-bit program reaches by number, as the import libraries
// of the DirectX SDK do, or by a name that no header of Black's table had.
// Each one takes its own arguments off the stack.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#define COBJMACROS
#include <windows.h>
#include <mmsystem.h>
#include <dsound.h>
#include <evntprov.h>
#include <stdint.h>
#include <wininet.h>
#include <xinput.h>
#include "checked.h"

// The compiler asks for it, and there is no runtime.
void *memset(void *to, int value, size_t size) {
    void *at = to;
    __asm__ volatile("rep stosb" : "+D"(at), "+c"(size) : "a"(value) : "memory");
    return to;
}

static volatile LONG bad;
static HMODULE library;
#define NUMBER(n) ((const char *)(n))
#define CALL(target, ...) \
    (uint32_t)checked(target, (const uint32_t[]){__VA_ARGS__}, sizeof((uint32_t[]){__VA_ARGS__}) / 4, &bad)
#define FIND(at, name) (at = (void *)GetProcAddress(library, name))
#define TAKE(at, name, ...) (FIND(at, name) ? CALL(at, __VA_ARGS__) : ~0u)

static const GUID provider = {0x5a3b1c77, 0x9d2e, 0x4f60, {0x81, 0x12, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88}};
static const GUID input8 = {0xbf798031, 0x483a, 0x4da2, {0xaa, 0x99, 0x5d, 0x64, 0xed, 0x36, 0x97, 0x00}};

static uint32_t pads(void) {
    static const WCHAR *const names[] = {L"xinput1_3.dll", L"xinput1_4.dll"};
    for (int i = 0; i < 2; ++i) {
        if (!(library = LoadLibraryW(names[i]))) return 1;
        void *at, *named;
        for (uint32_t pad = 0; pad < 5; ++pad) {
            struct { XINPUT_STATE state; uint32_t more[4]; } s = {0};
            XINPUT_CAPABILITIES all;
            uint32_t extended[8];
            XINPUT_VIBRATION none = {0, 0};
            XINPUT_BATTERY_INFORMATION battery;
            uint32_t state = TAKE(named, "XInputGetState", pad, (uint32_t)&s);
            if (state != (pad < 4 ? ERROR_DEVICE_NOT_CONNECTED : ERROR_BAD_ARGUMENTS) && state) return 2;
            if (TAKE(at, NUMBER(2), pad, (uint32_t)&s) != state) return 3;
            if (TAKE(at, NUMBER(3), pad, (uint32_t)&none) != state) return 4;
            if (TAKE(at, NUMBER(4), pad, 0, (uint32_t)&all) != state) return 5;
            if (TAKE(at, NUMBER(7), pad, 0, (uint32_t)&battery) != state) return 6;
            // The state with the guide button, which SDL asks for first.
            if (TAKE(at, NUMBER(100), pad, (uint32_t)&s) != state) return 7;
            if (!FIND(at, NUMBER(108)) && i) return 8;
            if (at && CALL(at, 1, pad, 0, (uint32_t)extended) != state) return 9;
        }
        if (!FIND(at, NUMBER(5))) return 10;
        (void)CALL(at, 1);
        if (bad) return 11;
    }
    return 0;
}

static int devices;
static BOOL CALLBACK device(GUID *id, const char *name, const char *module, void *context) {
    (void)id;
    if (context == &devices && name[0] && !module[0]) ++devices;
    return TRUE;
}

static uint32_t sound(void) {
    struct { IDirectSound8 *object; uint32_t guard; } made = {0, 0x5a5a5a5a};
    if (CALL((void *)DirectSoundCreate8, 0, (uint32_t)&made.object, 0) || !made.object) return 20;
    if (made.guard != 0x5a5a5a5a) return 21;
    DSCAPS caps = {.dwSize = sizeof caps};
    if (IDirectSound8_GetCaps(made.object, &caps) || !(caps.dwFlags & DSCAPS_PRIMARY16BIT)) return 22;
    if (IDirectSound8_Release(made.object)) return 23;
    if (!(library = LoadLibraryW(L"dsound.dll"))) return 24;
    void *at;
    made.object = 0;
    if (TAKE(at, NUMBER(1), 0, (uint32_t)&made.object, 0) || !made.object) return 25;
    if (made.guard != 0x5a5a5a5a) return 26;
    IDirectSound_Release(made.object);
    if (TAKE(at, NUMBER(2), (uint32_t)device, (uint32_t)&devices) || !devices) return 27;
    GUID played;
    if (TAKE(at, NUMBER(9), (uint32_t)&DSDEVID_DefaultPlayback, (uint32_t)&played)) return 28;
    return bad ? 29 : 0;
}

static uint32_t input(void) {
    struct { IUnknown *object; uint32_t guard; } made = {0, 0x5a5a5a5a};
    void *at;
    if (!(library = LoadLibraryW(L"dinput8.dll"))) return 30;
    if (TAKE(at, NUMBER(1), (uint32_t)GetModuleHandleW(0), 0x800, (uint32_t)&input8, (uint32_t)&made.object, 0))
        return 31;
    if (!made.object || made.guard != 0x5a5a5a5a || IUnknown_AddRef(made.object) != 2) return 32;
    IUnknown_Release(made.object);
    IUnknown_Release(made.object);
    return bad ? 33 : 0;
}

static uint32_t names(void) {
    void *at;
    library = GetModuleHandleW(L"ntdll.dll");
    OSVERSIONINFOEXW version = {.dwOSVersionInfoSize = sizeof version};
    if (TAKE(at, "RtlGetVersion", (uint32_t)&version) || version.dwMajorVersion < 6) return 40;
    if (TAKE(at, "RtlVerifyVersionInfo", (uint32_t)&version, VER_MAJORVERSION, VER_GREATER_EQUAL << 3, 0)) return 41;
    if (bad) return 42;

    library = LoadLibraryW(L"advapi32.dll");
    uint32_t random[6] = {0};
    if (!(TAKE(at, "SystemFunction036", (uint32_t)(random + 1), 16) & 0xff)) return 43;
    if (random[0] || random[5] || !(random[1] | random[2]) || !(random[3] | random[4])) return 44;
    // The handle of a provider has 8 bytes in both modes.
    REGHANDLE handle = 0;
    if (TAKE(at, "EventRegister", (uint32_t)&provider, 0, 0, (uint32_t)&handle)) return 45;
    EVENT_DESCRIPTOR event = {.Id = 1};
    if (TAKE(at, "EventWrite", (uint32_t)handle, (uint32_t)(handle >> 32), (uint32_t)&event, 0, 0)) return 46;
    if (TAKE(at, "EventUnregister", (uint32_t)handle, (uint32_t)(handle >> 32))) return 47;
    struct { void *security; uint32_t guard; } made = {0, 0x5a5a5a5a};
    if (!TAKE(at, "ConvertStringSecurityDescriptorToSecurityDescriptorA", (uint32_t)"D:(A;;GA;;;WD)", 1,
              (uint32_t)&made, 0) || !made.security || made.guard != 0x5a5a5a5a) return 48;
    LocalFree(made.security);
    if (bad) return 49;

    library = GetModuleHandleW(L"user32.dll");
    RECT a = {0, 0, 10, 10}, b = {4, 5, 20, 20}, both;
    if (!TAKE(at, "IntersectRect", (uint32_t)&both, (uint32_t)&a, (uint32_t)&b)) return 50;
    if (both.left != 4 || both.top != 5 || both.right != 10 || both.bottom != 10 || bad) return 51;

    library = LoadLibraryW(L"psapi.dll");
    WCHAR text[MAX_PATH], other[MAX_PATH];
    HMODULE self = GetModuleHandleW(0);
    uint32_t length = TAKE(at, "GetModuleFileNameExW", (uint32_t)GetCurrentProcess(), (uint32_t)self,
                           (uint32_t)text, MAX_PATH);
    if (!length || length != GetModuleFileNameW(0, other, MAX_PATH) ||
        CompareStringOrdinal(text, -1, other, -1, TRUE) != CSTR_EQUAL) return 52;
    length = TAKE(at, "GetModuleBaseNameW", (uint32_t)GetCurrentProcess(), (uint32_t)self, (uint32_t)text, MAX_PATH);
    if (!length || bad) return 53;

    library = LoadLibraryW(L"wininet.dll");
    HINTERNET net = (void *)TAKE(at, "InternetOpenW", (uint32_t)L"Black", INTERNET_OPEN_TYPE_DIRECT, 0, 0, 0);
    if (!net) return 54;
    DWORD state = 0;
    (void)TAKE(at, "InternetGetConnectedState", (uint32_t)&state, 0);
    if (!TAKE(at, "InternetCloseHandle", (uint32_t)net) || bad) return 55;

    library = LoadLibraryW(L"shell32.dll");
    uint32_t shell[5] = {sizeof shell};
    if (TAKE(at, "DllGetVersion", (uint32_t)shell) || shell[1] < 5 || bad) return 56;

    // Headers forget to say that these take their arguments off the stack.
    library = LoadLibraryW(L"ole32.dll");
    if (TAKE(at, "IsEqualGUID", (uint32_t)&provider, (uint32_t)&provider) != 1 ||
        TAKE(at, "IsEqualGUID", (uint32_t)&provider, (uint32_t)&input8) || bad) return 58;
    library = LoadLibraryW(L"api-ms-win-core-winrt-string-l1-1-0.dll");
    struct { WCHAR *text; void *buffer; void *string; uint32_t guard; } made2 = {0, 0, 0, 0x5a5a5a5a};
    if (TAKE(at, "WindowsPreallocateStringBuffer", 5, (uint32_t)&made2.text, (uint32_t)&made2.buffer) ||
        !made2.text || !made2.buffer) return 59;
    memset(made2.text, 'a', 10);
    if (TAKE(at, "WindowsPromoteStringBuffer", (uint32_t)made2.buffer, (uint32_t)&made2.string) ||
        TAKE(at, "WindowsGetStringLen", (uint32_t)made2.string) != 5 || made2.guard != 0x5a5a5a5a) return 34;
    if (TAKE(at, "WindowsDeleteString", (uint32_t)made2.string) ||
        TAKE(at, "WindowsPreallocateStringBuffer", 5, (uint32_t)&made2.text, (uint32_t)&made2.buffer) ||
        TAKE(at, "WindowsDeleteStringBuffer", (uint32_t)made2.buffer) || bad) return 35;

    // The runtime library has some of its functions under a second name.
    library = LoadLibraryW(L"api-ms-win-crt-private-l1-1-0.dll");
    int(__cdecl *upper)(int) = (void *)GetProcAddress(library, "_o_toupper");
    if (!upper || upper('b') != 'B') return 57;
    return 0;
}

// What the 32-bit Windows has not, or Black cannot give to such a program, is
// missing, and the program finds out when it asks.
static uint32_t missing(void) {
    static const struct { const WCHAR *library; const char *name; } none[] = {
        {L"kernel32.dll", "RtlLookupFunctionEntry"},
        {L"user32.dll", "SetWindowLongPtrW"},
        {L"d3d12.dll", "D3D12CreateDevice"},
        {L"d3d12.dll", NUMBER(101)},
    };
    for (unsigned i = 0; i < sizeof none / sizeof *none; ++i) {
        library = LoadLibraryW(none[i].library);
        SetLastError(0);
        if (library && (GetProcAddress(library, none[i].name) || GetLastError() != ERROR_PROC_NOT_FOUND))
            return 60 + i;
    }
    return 0;
}

static uint32_t run(void) {
    uint32_t status = pads();
    if (!status) status = names();
    if (!status) status = sound();
    if (!status) status = input();
    if (!status) status = missing();
    return status ? status : 0x33320010;
}

uint32_t __stdcall entry(void) { ExitProcess(run()); }
