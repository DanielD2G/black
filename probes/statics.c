// The libraries that a program imports by name are there before it runs a thing: their variables have an address,
// their DllMain has run, the deepest first, and GetModuleHandle finds them. Each part is a library, and the last the
// program.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#define GIVES __declspec(dllexport)
#define TAKES __declspec(dllimport)

#if defined(PART_DATA) // Nothing but a variable, and no code.
GIVES const int data[4] = {11, 22, 33, 44};

#elif defined(PART_DEEP) // Nobody but PART_MIDDLE asks for it.
GIVES int deep = 1;
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self;
    if (reason == DLL_PROCESS_ATTACH)
        deep += fixed ? 6 : 1;
    return TRUE;
}

#elif defined(PART_MIDDLE)
extern TAKES int deep;
GIVES int *middle(void) { return &deep; }

#elif defined(PART_COUNT) // Starts once, after what it takes from.
extern TAKES const int data[4];
extern TAKES int deep;
GIVES int count, seen;
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self;
    if (reason == DLL_PROCESS_ATTACH) {
        count += fixed ? 1 : 100;
        seen = data[3] + deep;
    }
    return TRUE;
}

#elif defined(PART_LEFT) || defined(PART_RIGHT) // Each takes from the other.
#ifdef PART_LEFT
#define OWN left
#define OTHER right
#else
#define OWN right
#define OTHER left
#endif
extern TAKES struct side { int fixed, seen; } OTHER;
GIVES struct side OWN = {5, 0};
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    if (reason == DLL_PROCESS_ATTACH)
        OWN.seen = OTHER.fixed + 1;
    return TRUE;
}

#elif defined(PART_UNDER)
static int started;
GIVES int under(void) { return started; }
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    started += reason == DLL_PROCESS_ATTACH;
    return TRUE;
}

#elif defined(PART_PLAIN) // Only functions.
TAKES int under(void);
static int started;
GIVES int plain(void) { return 100 * started + under(); }
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    started += reason == DLL_PROCESS_ATTACH;
    return TRUE;
}

#elif defined(PART_BELOW)
GIVES int below = 70;
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    below += reason == DLL_PROCESS_ATTACH;
    return TRUE;
}

#elif defined(PART_UPPER) || defined(PART_LOWER) // Two under the same one, each with its own imports and its own block.
#ifdef PART_UPPER
extern TAKES int below;
GIVES int upper = 1;
#define NUMBER 7
#define WORK below
#else
TAKES int plain(void);
GIVES int lower = 2;
#define NUMBER 8
#define WORK plain() + (GetCurrentProcessId() == 0)
#endif
static int block[2] = {NUMBER, 0};
static ULONG slot;
const IMAGE_TLS_DIRECTORY64 _tls_used = {(ULONG64)block, (ULONG64)(block + 2), (ULONG64)&slot, 0, 0, 0};
#ifdef PART_UPPER
GIVES int upper_works(void) {
#else
GIVES int lower_works(void) {
#endif
    return 1000 * ((int **)__readgsqword(0x58))[slot][0] + WORK;
}

#elif defined(PART_LATE) // The program asks for it with LoadLibrary.
extern TAKES int below, upper, lower;
TAKES int upper_works(void);
TAKES int lower_works(void);
static int seen;
GIVES int late(void) { return seen; }
GIVES int late_upper(void) { return 10000 * upper + upper_works(); }
GIVES int late_lower(void) { return 10000 * lower + lower_works(); }
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    if (reason == DLL_PROCESS_ATTACH)
        seen = below;
    return TRUE;
}

#elif defined(PART_REFUSE)
GIVES int refuse = 3;
BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    return reason != DLL_PROCESS_ATTACH;
}

#elif defined(REFUSED) // The program that takes from it never runs: STATUS_DLL_INIT_FAILED.
extern TAKES int refuse;
int entry(void) { return refuse; }

#else
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
struct side { int fixed, seen; };
extern TAKES const int data[4];
extern TAKES int count, seen;
extern TAKES struct side left, right;
TAKES int *middle(void);
TAKES int plain(void);

// What the first callback of the program finds.
static int early;
static void NTAPI callback(void *self, DWORD reason, void *fixed) {
    (void)self, (void)fixed;
    if (reason == DLL_PROCESS_ATTACH)
        early = count;
}
static const PIMAGE_TLS_CALLBACK callbacks[] = {callback, 0};
static char block[8];
static ULONG slot;
const IMAGE_TLS_DIRECTORY64 _tls_used = {(ULONG64)block, (ULONG64)(block + 8), (ULONG64)&slot, (ULONG64)callbacks, 0, 0};

int entry(void) {
    typedef int function(void);
    HMODULE module, same;
    CHECK(early == 1);
    CHECK(data[0] == 11 && data[3] == 44);
    CHECK(count == 1);
    CHECK(seen == 44 + 7);
    CHECK(left.fixed == 5 && left.seen == 6 && right.fixed == 5 && right.seen == 6);
    // Asked for before anybody calls it.
    CHECK(module = GetModuleHandleA("statics-plain.dll"));
    function *found = (function *)(void *)GetProcAddress(module, "plain");
    CHECK(found && found() == 101);
    CHECK(*(const WORD *)module == IMAGE_DOS_SIGNATURE);
    CHECK(GetModuleHandleW(L"statics-plain") == module);
    CHECK(GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                             (const char *)found, &same) && same == module);
    CHECK(plain() == 101);
    // This one is only below another.
    CHECK(module = GetModuleHandleA("statics-deep.dll"));
    CHECK((int *)GetProcAddress(module, "deep") == middle() && *middle() == 7);
    // What nobody imports is not there until it is loaded, and then what it needs comes with it.
    CHECK(!GetModuleHandleA("statics-late.dll") && !GetModuleHandleA("statics-below.dll"));
    CHECK(module = LoadLibraryA("statics-late.dll"));
    found = (function *)(void *)GetProcAddress(module, "late");
    CHECK(found && found() == 71);
    CHECK(GetModuleHandleA("statics-below.dll"));
    found = (function *)(void *)GetProcAddress(module, "late_upper");
    CHECK(found && found() == 17071);
    found = (function *)(void *)GetProcAddress(module, "late_lower");
    CHECK(found && found() == 28101);
    return 0x57a71c5;
}
#endif
