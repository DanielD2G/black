#define _WIN32_WINNT 0x0602
#define PSAPI_VERSION 1
#include <windows.h>
#include <psapi.h>
#include <bcrypt.h>
#include <stdint.h>

__declspec(dllimport) BOOL WINAPI K32EnumProcessModulesEx(HANDLE, HMODULE *, DWORD, LPDWORD, DWORD);

_Static_assert(sizeof(MODULEINFO) == 24 && sizeof(RUNTIME_FUNCTION) == 12, "x64 module ABI");

static int modules(HMODULE main, const IMAGE_OPTIONAL_HEADER64 *pe) {
    HANDLE self = GetCurrentProcess();
    DWORD needed = 0, bytes = 0;
    if (self != (HANDLE)-1 || !EnumProcessModules(self, NULL, 0, &needed) ||
        needed < sizeof(HMODULE) || needed % sizeof(HMODULE))
        return 1;
    HMODULE guard = (HMODULE)(uintptr_t)0x1234;
    HMODULE list[2] = {guard, guard};
    if (!EnumProcessModules(self, list, sizeof(HMODULE) - 1, &bytes) ||
        bytes != needed || list[0] != guard)
        return 2;
    if (!K32EnumProcessModulesEx(self, list, sizeof(list), &bytes, LIST_MODULES_32BIT) ||
        bytes || list[0] != guard || list[1] != guard)
        return 3;
    if (!K32EnumProcessModulesEx(self, list, sizeof(HMODULE), &bytes, LIST_MODULES_64BIT) ||
        bytes != needed || list[0] != main || list[1] != guard)
        return 4;
    list[0] = guard;
    if (!EnumProcessModules(self, list, sizeof(HMODULE), &bytes) ||
        bytes != needed || list[0] != main || list[1] != guard)
        return 5;

    MODULEINFO info;
    if (GetModuleInformation(self, main, &info, sizeof(info) - 1) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER)
        return 6;
    if (!GetModuleInformation(self, main, &info, sizeof(info)) || info.lpBaseOfDll != main ||
        info.SizeOfImage != pe->SizeOfImage || info.EntryPoint != (BYTE *)main + pe->AddressOfEntryPoint)
        return 7;
    WCHAR path[MAX_PATH], out[MAX_PATH];
    DWORD len = GetModuleFileNameW(NULL, path, MAX_PATH);
    if (!len || len >= MAX_PATH || path[len] ||
        GetModuleFileNameExW(self, main, out, MAX_PATH) != len || out[len])
        return 8;
    DWORD start = 0;
    for (DWORD i = 0; i < len; ++i) {
        if (path[i] != out[i])
            return 9;
        if (path[i] == L'\\')
            start = i + 1;
    }
    if (!start || start == len || GetModuleBaseNameW(self, main, out, MAX_PATH) != len - start)
        return 10;
    for (DWORD i = start; i <= len; ++i)
        if (path[i] != out[i - start])
            return 11;
    WCHAR small[5] = {0, 0, 0, 1, 2};
    if (GetModuleFileNameExW(self, main, small, 4) != 4 || small[3] || small[4] != 2 ||
        small[0] != path[0] || small[1] != path[1] || small[2] != path[2])
        return 12;
    return 0;
}

static int lookup(DWORD64 base, DWORD rva, PRUNTIME_FUNCTION expected) {
    DWORD64 found = 0;
    PRUNTIME_FUNCTION record = RtlLookupFunctionEntry(base + rva, &found, NULL);
    return record == expected && (!record || found == base);
}

static int image_table(DWORD64 base, const IMAGE_OPTIONAL_HEADER64 *pe) {
    IMAGE_DATA_DIRECTORY dir = pe->DataDirectory[IMAGE_DIRECTORY_ENTRY_EXCEPTION];
    if (!dir.VirtualAddress || !dir.Size || dir.Size % sizeof(RUNTIME_FUNCTION) ||
        (DWORD64)dir.VirtualAddress + dir.Size > pe->SizeOfImage || !lookup(base, 0, NULL))
        return 13;
    PRUNTIME_FUNCTION records = (PRUNTIME_FUNCTION)(base + dir.VirtualAddress);
    for (DWORD i = 0; i < dir.Size / sizeof(*records); ++i) {
        PRUNTIME_FUNCTION row = &records[i];
        if (row->BeginAddress == pe->AddressOfEntryPoint && row->EndAddress > row->BeginAddress &&
            lookup(base, row->BeginAddress, row) && lookup(base, row->EndAddress - 1, row))
            return 0;
    }
    return 14;
}

static int dynamic_tables(BYTE *data) {
    DWORD64 base = (DWORD64)data, other = base + 0x400;
    RUNTIME_FUNCTION grow[3] = {{0x20, 0x38, 0x80}, {0x40, 0x48, 0x80}, {0x48, 0x60, 0x80}};
    RUNTIME_FUNCTION fixed[] = {{0x10, 0x28, 0x80}, {0x30, 0x40, 0x80}};
    data[0x80] = data[0x480] = 1;
    PVOID handle = NULL;
    if (!lookup(base, 0x20, NULL) || !lookup(other, 0x30, NULL))
        return 15;
    if (RtlAddGrowableFunctionTable(&handle, grow, 1, 3, base, base + 0x100) || !handle)
        return 16;
    if (!lookup(base, 0x1f, NULL) || !lookup(base, 0x20, grow) || !lookup(base, 0x37, grow) ||
        !lookup(base, 0x38, NULL) || !lookup(base, 0x40, NULL) || !lookup(base, 0x100, NULL))
        return 17;
    if (!RtlAddFunctionTable(fixed, 2, other) ||
        !lookup(other, 0x10, fixed) || !lookup(other, 0x28, NULL) ||
        !lookup(other, 0x3f, fixed + 1) || !lookup(other, 0x40, NULL))
        return 18;
    RtlGrowFunctionTable(handle, 2);
    if (!lookup(base, 0x40, grow + 1) || !lookup(base, 0x47, grow + 1) ||
        !lookup(base, 0x48, NULL))
        return 19;
    RtlGrowFunctionTable(handle, 3);
    if (!lookup(base, 0x20, grow) || !lookup(base, 0x48, grow + 2) ||
        !lookup(base, 0x5f, grow + 2) || !lookup(base, 0x60, NULL))
        return 20;
    RtlDeleteGrowableFunctionTable(handle);
    if (!lookup(base, 0x20, NULL) || !lookup(base, 0x40, NULL) ||
        !lookup(base, 0x48, NULL) || !lookup(other, 0x30, fixed + 1))
        return 21;
    if (!RtlDeleteFunctionTable(fixed) || !lookup(other, 0x10, NULL) || !lookup(other, 0x30, NULL))
        return 22;
    return 0;
}

uint64_t entry(void) {
    HMODULE main = GetModuleHandleW(NULL);
    if (!main)
        return 23;
    const IMAGE_DOS_HEADER *dos = (const IMAGE_DOS_HEADER *)main;
    const IMAGE_NT_HEADERS64 *nt = (const IMAGE_NT_HEADERS64 *)((BYTE *)main + dos->e_lfanew);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || nt->Signature != IMAGE_NT_SIGNATURE ||
        (BYTE *)main + nt->OptionalHeader.AddressOfEntryPoint != (BYTE *)entry)
        return 24;
    int result = modules(main, &nt->OptionalHeader);
    if (result)
        return result;
    result = image_table((DWORD64)main, &nt->OptionalHeader);
    if (result)
        return result;
    BYTE *data = VirtualAlloc(NULL, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!data)
        return 25;
    result = dynamic_tables(data);
    if (result)
        return result;
    if (!VirtualFree(data, 0, MEM_RELEASE))
        return 26;
    BYTE bytes[16];
    if (BCryptGenRandom(NULL, bytes, sizeof(bytes), BCRYPT_USE_SYSTEM_PREFERRED_RNG))
        return 27;
    HMODULE crypto = GetModuleHandleW(L"BCRYPT.dll");
    if (!crypto)
        return 28;
    FARPROC random = GetProcAddress(crypto, "BCryptGenRandom");
    if (!random || GetProcAddress(crypto, "BCryptGenRandom") != random)
        return 29;
    SetLastError(0);
    if (GetProcAddress(crypto, "NotAnExport") || GetLastError() != ERROR_PROC_NOT_FOUND)
        return 30;
    if (GetProcAddress(crypto, "bcryptgenrandom") || GetProcAddress(crypto, MAKEINTRESOURCEA(1234)))
        return 31;
    return 0x4d4f4431;
}
