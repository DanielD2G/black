#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define LOAD(type, name) \
    union { FARPROC raw; type fn; } name = { .raw = GetProcAddress(mod, #name) }; \
    CHECK(name.raw && name.raw == GetProcAddress(mod, #name))

typedef SIZE_T (WINAPI *Compare)(const void *, const void *, SIZE_T);
typedef SIZE_T (WINAPI *CompareWord)(const void *, SIZE_T, ULONG);
typedef void (WINAPI *Copy)(void *, const void *, SIZE_T);
typedef void (WINAPI *Fill)(void *, SIZE_T, BYTE);
typedef void (WINAPI *Words)(void *, ULONG, ULONG);
typedef void (WINAPI *Zero)(void *, SIZE_T);
typedef void *(__cdecl *Move)(void *, const void *, size_t);
typedef void *(__cdecl *Set)(void *, int, size_t);
typedef void *(__cdecl *Find)(const void *, int, size_t);
typedef int (__cdecl *Cmp)(const void *, const void *, size_t);
typedef LONG (NTAPI *ThreadInfo)(HANDLE, ULONG, void *, ULONG);

static BYTE buf[16384];
static BYTE other[16384];

uint64_t entry(void) {
    HMODULE mod = GetModuleHandleW(L"ntdll.dll");
    CHECK(mod);
    for (int i = 0; i < 4200; ++i) {
        char key[] = "RtlMissing0000";
        for (int j = 0; j < 4; ++j) key[13-j] += (i >> (4*j)) & 15;
        CHECK(!GetProcAddress(mod, key) && GetLastError() == ERROR_PROC_NOT_FOUND);
    }
    CHECK(!GetProcAddress(mod, "rtlGetVersion") && GetLastError() == ERROR_PROC_NOT_FOUND);
    CHECK(!GetProcAddress(mod, MAKEINTRESOURCEA(999)) && GetLastError() == ERROR_PROC_NOT_FOUND);
    CHECK(GetProcAddress(mod, "RtlGetVersion"));
    LOAD(ThreadInfo, NtSetInformationThread);
    CHECK(NtSetInformationThread.fn(GetCurrentThread(), 0xFFFFFFFFu, NULL, 0) == (LONG)0xC0000002);
    LOAD(Compare, RtlCompareMemory);
    LOAD(CompareWord, RtlCompareMemoryUlong);
    LOAD(Copy, RtlMoveMemory);
    LOAD(Copy, RtlCopyMemory);
    LOAD(Copy, RtlCopyMemoryNonTemporal);
    LOAD(Fill, RtlFillMemory);
    LOAD(Words, RtlFillMemoryUlong);
    LOAD(Zero, RtlZeroMemory);
    LOAD(Move, memmove);
    LOAD(Move, memcpy);
    LOAD(Cmp, memcmp);
    LOAD(Find, memchr);
    LOAD(Set, memset);
    CHECK(!RtlCompareMemory.fn(NULL, NULL, 0));
    CHECK(!RtlCompareMemoryUlong.fn(NULL, 3, 1));
    RtlZeroMemory.fn(NULL, 0);
    RtlFillMemoryUlong.fn(NULL, 3, 0x99);
    CHECK(!memchr.fn(NULL, 0, 0));
    RtlFillMemory.fn(buf, sizeof(buf), 0x55);
    RtlFillMemoryUlong.fn(buf+1, 8195, 0x44556677);
    CHECK(buf[0] == 0x55 && buf[1] == 0x77 && buf[8192] == 0x44 && buf[8193] == 0x55);
    CHECK(RtlCompareMemoryUlong.fn(buf+1, 8195, 0x44556677) == 8192);
    buf[4096] = 0;
    CHECK(RtlCompareMemoryUlong.fn(buf+1, 8195, 0x44556677) == 4092);
    RtlCopyMemory.fn(other+3, buf, 9000);
    CHECK(RtlCompareMemory.fn(buf, other+3, 9000) == 9000);
    other[4099] = 1;
    CHECK(RtlCompareMemory.fn(buf, other+3, 9000) == 4096);
    CHECK(memcmp.fn(buf, other+3, 9000) < 0 && memchr.fn(buf, 0, 9000) == buf+4096);
    RtlCopyMemoryNonTemporal.fn(other, buf, 9000);
    CHECK(!memcmp.fn(buf, other, 9000));
    RtlMoveMemory.fn(other+1, other, 9000);
    CHECK(RtlCompareMemory.fn(buf, other+1, 9000) == 9000);
    CHECK(memmove.fn(other, other+1, 9000) == other && !memcmp.fn(buf, other, 9000));
    CHECK(memset.fn(buf, 0x1ff, 9000) == buf && buf[8999] == 0xff);
    CHECK(memcpy.fn(other, buf, 9000) == other && !memcmp.fn(buf, other, 9000));
    RtlZeroMemory.fn(buf+1, 8998);
    CHECK(buf[0] == 0xff && buf[8999] == 0xff && !memchr.fn(buf+1, 0xff, 8998));
    return 0x4e544d45;
}
