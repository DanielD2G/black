// Lists that Windows fills for a 32-bit program: their elements have its own
// size, and nothing outside the buffer that it offers may change.
#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <mfapi.h>
#include <oleauto.h>
#include <psapi.h>
#include <shellapi.h>
#include <stdint.h>

// The compiler asks for these, and there is no runtime.
void *memset(void *to, int value, size_t size) {
    void *at = to;
    __asm__ volatile("rep stosb" : "+D"(at), "+c"(size) : "a"(value) : "memory");
    return to;
}
void *memcpy(void *to, const void *from, size_t size) {
    void *at = to;
    __asm__ volatile("rep movsb" : "+D"(at), "+S"(from), "+c"(size) : : "memory");
    return to;
}
static int same(const WCHAR *a, const WCHAR *b) {
    while (*a && *a == *b) ++a, ++b;
    return *a == *b;
}

// On the stack of the caller, as many programs have it.
typedef struct { uint8_t before[256], data[8192], after[256]; } Box;
#define FILL 0xa5
static int kept(const Box *box, uint32_t used) {
    for (int i = 0; i < 256; ++i)
        if (box->before[i] != FILL || box->after[i] != FILL) return 0;
    for (uint32_t i = used; i < sizeof box->data; ++i)
        if (box->data[i] != FILL) return 0;
    return 1;
}

static uint32_t processors(void) {
    Box box;
    DWORD_PTR ours, all;
    if (!GetProcessAffinityMask(GetCurrentProcess(), &ours, &all) || !ours) return 1;
    DWORD length = 0;
    if (GetLogicalProcessorInformation(0, &length) || GetLastError() != ERROR_INSUFFICIENT_BUFFER) return 2;
    if (!length || length % sizeof(SYSTEM_LOGICAL_PROCESSOR_INFORMATION) || length > sizeof box.data) return 3;
    memset(&box, FILL, sizeof box);
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION *info = (void *)box.data;
    if (!GetLogicalProcessorInformation(info, &length) || !kept(&box, length)) return 4;
    DWORD_PTR cores = 0, packages = 0;
    int line = 0;
    for (uint32_t i = 0; i < length / sizeof *info; ++i) {
        if (!info[i].ProcessorMask) return 5;
        if (info[i].Relationship == RelationProcessorCore) cores |= info[i].ProcessorMask;
        if (info[i].Relationship == RelationProcessorPackage) packages |= info[i].ProcessorMask;
        if (info[i].Relationship == RelationCache && info[i].Cache.Level == 1) line = info[i].Cache.LineSize;
    }
    if (cores != all || packages != all || line != 64) return 6;

    length = 0;
    if (GetLogicalProcessorInformationEx(RelationAll, 0, &length) || length > sizeof box.data) return 7;
    memset(&box, FILL, sizeof box);
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX *at = (void *)box.data;
    if (!GetLogicalProcessorInformationEx(RelationAll, at, &length) || !kept(&box, length)) return 8;
    uint8_t *end = box.data + length;
    cores = packages = 0;
    uint32_t seen = 0;
    for (; (uint8_t *)at < end; at = (void *)((uint8_t *)at + at->Size)) {
        if (at->Size < 32 || at->Size > 128) return 9;
        seen |= 1u << at->Relationship;
        if (at->Relationship == RelationProcessorCore) {
            if (at->Processor.GroupCount != 1) return 10;
            cores |= at->Processor.GroupMask[0].Mask;
        } else if (at->Relationship == RelationProcessorPackage) {
            packages |= at->Processor.GroupMask[0].Mask;
        } else if (at->Relationship == RelationCache) {
            if (at->Cache.LineSize != 64 || !at->Cache.GroupMask.Mask) return 11;
        } else if (at->Relationship == RelationNumaNode) {
            if (at->NumaNode.GroupMask.Mask != all) return 12;
        } else if (at->Relationship == RelationGroup) {
            if (at->Group.ActiveGroupCount != 1 || at->Group.GroupInfo[0].ActiveProcessorMask != all) return 13;
        }
    }
    return (uint8_t *)at == end && cores == all && packages == all && seen == 31 ? 0 : 14;
}

typedef BOOL(WINAPI *Modules)(HANDLE, HMODULE *, DWORD, DWORD *);
static uint32_t modules(void) {
    Modules own = (void *)GetProcAddress(LoadLibraryW(L"psapi.dll"), "EnumProcessModules");
    Modules both[] = {EnumProcessModules, own};
    for (int i = 0; i < 2; ++i) {
        Box box;
        HMODULE *list = (void *)box.data;
        DWORD needed = 0;
        memset(&box, FILL, sizeof box);
        if (!both[i] || !both[i](GetCurrentProcess(), list, sizeof box.data, &needed)) return 20;
        if (!needed || needed % 4 || !kept(&box, needed) || list[0] != GetModuleHandleW(0)) return 21;
        WCHAR name[MAX_PATH];
        for (uint32_t k = 0; k < needed / 4; ++k)
            if (!GetModuleFileNameW(list[k], name, MAX_PATH)) return 24;
        // Room for one, and a size that is no multiple.
        memset(&box, FILL, sizeof box);
        DWORD again = 0;
        if (!both[i](GetCurrentProcess(), list, 7, &again) || again != needed || !kept(&box, 4)) return 22;
        if (list[0] != GetModuleHandleW(0)) return 23;
    }
    // Windows ignores the filter of a 32-bit program.
    BOOL(WINAPI *filtered)(HANDLE, HMODULE *, DWORD, DWORD *, DWORD) =
        (void *)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "K32EnumProcessModulesEx");
    DWORD all = 0;
    if (!filtered || !EnumProcessModules(GetCurrentProcess(), 0, 0, &all)) return 25;
    for (DWORD filter = LIST_MODULES_DEFAULT; filter <= LIST_MODULES_ALL; ++filter) {
        HMODULE first = 0;
        DWORD needed = 0;
        if (!filtered(GetCurrentProcess(), &first, sizeof first, &needed, filter) || needed != all) return 26;
        if (first != GetModuleHandleW(0)) return 27;
    }
    return 0;
}

static uint32_t keyboards(void) {
    Box box;
    HKL *list = (void *)box.data;
    HKL other = LoadKeyboardLayoutW(L"00020409", KLF_NOTELLSHELL);
    if (!other) return 33;
    int count = GetKeyboardLayoutList(0, 0);
    if (count < 2) return 30;
    memset(&box, FILL, sizeof box);
    if (GetKeyboardLayoutList(64, list) != count || !kept(&box, 4 * count)) return 31;
    for (int i = 0; i < count; ++i)
        if (!LOWORD(list[i]) || (i && list[i] == list[0])) return 32;
    // Its number looks like the address of a function of Windows.
    HKL first = GetKeyboardLayout(0);
    if (ActivateKeyboardLayout(other, 0) != first || GetKeyboardLayout(0) != other) return 34;
    if (MapVirtualKeyExW(VK_OEM_7, MAPVK_VK_TO_CHAR, other) != 0x80000027) return 35;
    return ActivateKeyboardLayout(first, 0) == other ? 0 : 36;
}

static uint32_t strings(void) {
    int count = 0;
    WCHAR **words = CommandLineToArgvW(L"game.exe -window \"a b\" last", &count);
    if (!words || count != 4 || words[4]) return 40;
    if (!same(words[0], L"game.exe") || !same(words[1], L"-window") || !same(words[2], L"a b") ||
        !same(words[3], L"last")) return 41;
    LocalFree(words);
    struct { uint32_t before; WCHAR *text; uint32_t after; } made = {0x5a5a5a5a, 0, 0x5a5a5a5a};
    DWORD length = FormatMessageW(FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM |
                                  FORMAT_MESSAGE_IGNORE_INSERTS, 0, ERROR_ACCESS_DENIED, 0, (WCHAR *)&made.text, 0, 0);
    if (!length || !made.text || lstrlenW(made.text) != (int)length) return 42;
    if (made.before != 0x5a5a5a5a || made.after != 0x5a5a5a5a) return 43;
    LocalFree(made.text);
    return 0;
}

static uint32_t token(void) {
    Box box;
    HANDLE handle;
    DWORD length = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &handle)) return 50;
    if (GetTokenInformation(handle, TokenGroups, 0, 0, &length) || GetLastError() != ERROR_INSUFFICIENT_BUFFER)
        return 51;
    memset(&box, FILL, sizeof box);
    TOKEN_GROUPS *groups = (void *)box.data;
    if (!GetTokenInformation(handle, TokenGroups, groups, length, &length) || !kept(&box, length)) return 52;
    if (!groups->GroupCount) return 53;
    for (DWORD i = 0; i < groups->GroupCount; ++i) {
        uint8_t *sid = groups->Groups[i].Sid;
        if (sid < box.data || sid >= box.data + length || sid[0] != 1 || !groups->Groups[i].Attributes) return 54;
    }
    memset(&box, FILL, sizeof box);
    TOKEN_USER *user = (void *)box.data;
    if (!GetTokenInformation(handle, TokenUser, user, sizeof box.data, &length) || !kept(&box, length)) return 55;
    if (user->User.Attributes || (uint8_t *)user->User.Sid != box.data + sizeof *user) return 56;
    CloseHandle(handle);
    return 0;
}

// The program looks into the descriptor of an array itself.
static uint32_t arrays(void) {
    SAFEARRAYBOUND bounds[] = {{5, 3}};
    SAFEARRAY *array = SafeArrayCreate(VT_BSTR, 1, bounds);
    if (!array || array->cDims != 1 || array->cbElements != 4) return 60;
    if (array->rgsabound[0].cElements != 5 || array->rgsabound[0].lLbound != 3) return 61;
    LONG low = 0, high = 0;
    BSTR *data = 0;
    if (SafeArrayGetDim(array) != 1 || SafeArrayGetLBound(array, 1, &low) || SafeArrayGetUBound(array, 1, &high) ||
        low != 3 || high != 7) return 62;
    if (SafeArrayAccessData(array, (void **)&data) || !data || data != array->pvData || data[4]) return 63;
    for (int i = 0; i < 5; ++i) data[i] = SysAllocString(L"text");
    if (SafeArrayUnaccessData(array) || SafeArrayDestroy(array)) return 64;
    VARIANT value;
    VariantInit(&value);
    value.vt = VT_I4;
    value.lVal = -42;
    // What it reads is also what it writes.
    if (VariantChangeType(&value, &value, 0, VT_BSTR) || value.vt != VT_BSTR || !same(value.bstrVal, L"-42") ||
        VariantClear(&value)) return 66;
    value.vt = VT_ARRAY | VT_UI1;
    value.parray = SafeArrayCreate(VT_UI1, 1, bounds);
    return value.parray && !VariantClear(&value) && value.vt == VT_EMPTY ? 0 : 65;
}

// What a VARIANT holds can fill eight bytes that are no address.
static uint32_t values(void) {
    VARIANT value, other;
    VariantInit(&value);
    VariantInit(&other);
    value.vt = VT_BSTR;
    value.bstrVal = SysAllocString(L"-12.5");
    if (VariantChangeType(&other, &value, 0, VT_R8) || other.vt != VT_R8 || other.dblVal != -12.5) return 70;
    if (VariantClear(&value) || VariantChangeType(&value, &other, 0, VT_BSTR) || !same(value.bstrVal, L"-12.5"))
        return 71;
    VariantClear(&value);
    // Seven minutes of a video in its units do not fit into 32 bits.
    static const GUID key = {0x6c990d33, 0xbb8e, 0x477a, {0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a}};
    struct { uint32_t before; PROPVARIANT item; uint32_t after; } got = {0x5a5a5a5a, {{{VT_EMPTY}}}, 0x5a5a5a5a};
    IMFAttributes *attributes = 0;
    UINT64 length = 0;
    PROPVARIANT item;
    PropVariantInit(&item);
    item.vt = VT_UI8;
    item.uhVal.QuadPart = 0xf12345678;
    if (MFCreateAttributes(&attributes, 1) || IMFAttributes_SetItem(attributes, &key, &item)) return 72;
    if (IMFAttributes_GetUINT64(attributes, &key, &length) || length != 0xf12345678) return 73;
    if (IMFAttributes_GetItem(attributes, &key, &got.item) || got.item.vt != VT_UI8 ||
        got.item.uhVal.QuadPart != 0xf12345678) return 74;
    // An address, and one behind a count.
    static uint8_t bytes[] = {1, 2, 3};
    item.vt = VT_LPWSTR;
    item.pwszVal = (WCHAR *)L"text";
    if (IMFAttributes_SetItem(attributes, &key, &item) || IMFAttributes_GetItem(attributes, &key, &got.item)) return 75;
    if (got.item.vt != VT_LPWSTR || !same(got.item.pwszVal, L"text") || PropVariantClear(&got.item)) return 76;
    item.vt = VT_VECTOR | VT_UI1;
    item.caub.cElems = sizeof bytes;
    item.caub.pElems = bytes;
    if (IMFAttributes_SetItem(attributes, &key, &item) || IMFAttributes_GetItem(attributes, &key, &got.item)) return 77;
    if (got.item.vt != item.vt || got.item.caub.cElems != 3 || got.item.caub.pElems[2] != 3) return 78;
    if (PropVariantClear(&got.item) || got.before != 0x5a5a5a5a || got.after != 0x5a5a5a5a) return 79;
    IMFAttributes_Release(attributes);
    return 0;
}

static uint32_t memory(void) {
    uint8_t *block = VirtualAlloc(0, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    WIN32_MEMORY_RANGE_ENTRY ranges[] = {{block, 4096}, {block + 65536, 4096}, {block + 131072, 0}};
    BOOL(WINAPI *prefetch)(HANDLE, ULONG_PTR, WIN32_MEMORY_RANGE_ENTRY *, ULONG) =
        (void *)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "PrefetchVirtualMemory");
    if (!block || !prefetch || !prefetch(GetCurrentProcess(), 2, ranges, 0)) return 80;
    if (prefetch(GetCurrentProcess(), 3, ranges, 0) || GetLastError() != ERROR_INVALID_PARAMETER) return 81;
    VirtualFree(block, 0, MEM_RELEASE);
    MEM_ADDRESS_REQUIREMENTS where = {0, 0, 1 << 24};
    MEM_EXTENDED_PARAMETER parameter;
    memset(&parameter, 0, sizeof parameter);
    parameter.Type = MemExtendedParameterAddressRequirements;
    parameter.Pointer = &where;
    void *(WINAPI *place)(HANDLE, void *, SIZE_T, ULONG, ULONG, MEM_EXTENDED_PARAMETER *, ULONG) =
        (void *)GetProcAddress(LoadLibraryW(L"kernelbase.dll"), "VirtualAlloc2");
    if (!place) return 82;
    block = place(0, 0, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, &parameter, 1);
    if (!block || (uintptr_t)block & ((1 << 24) - 1)) return 83;
    VirtualFree(block, 0, MEM_RELEASE);
    return 0;
}

static uint32_t run(void) {
    uint32_t (*const parts[])(void) = {strings, keyboards, processors, modules, token, arrays, values, memory};
    for (unsigned i = 0; i < sizeof parts / sizeof *parts; ++i) {
        uint32_t status = parts[i]();
        if (status) return status;
    }
    return 0x33320011;
}

uint32_t __stdcall entry(void) { ExitProcess(run()); }
