// What a program finds when it reads the memory at the handle of a system
// library: the image of a library, with the same functions as GetProcAddress.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#define PSAPI_VERSION 2
#include <windows.h>
#include <psapi.h>
#include <unknwn.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

NTSYSAPI PVOID NTAPI RtlPcToFileHeader(PVOID, PVOID *);

typedef struct {
    const BYTE *base;
    const IMAGE_NT_HEADERS *nt;
    const IMAGE_EXPORT_DIRECTORY *exports;
    DWORD start, end;
} LIBRARY;

static int compare(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return (BYTE)*a - (BYTE)*b;
}

static int same(const void *a, const void *b, DWORD size) {
    const BYTE *x = a, *y = b;
    for (DWORD i = 0; i < size; i++)
        if (x[i] != y[i]) return 0;
    return 1;
}

static LIBRARY open_library(HMODULE handle) {
    LIBRARY l = {(const BYTE *)((uintptr_t)handle & ~(uintptr_t)3), 0, 0, 0, 0};
    l.nt = (const IMAGE_NT_HEADERS *)(l.base + ((const IMAGE_DOS_HEADER *)l.base)->e_lfanew);
    const IMAGE_DATA_DIRECTORY *dir = &l.nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
    l.start = dir->VirtualAddress;
    l.end = l.start + dir->Size;
    l.exports = (const IMAGE_EXPORT_DIRECTORY *)(l.base + l.start);
    return l;
}

static void *find(const LIBRARY *l, const char *name, DWORD *ordinal) {
    const DWORD *names = (const DWORD *)(l->base + l->exports->AddressOfNames);
    const DWORD *functions = (const DWORD *)(l->base + l->exports->AddressOfFunctions);
    const WORD *ordinals = (const WORD *)(l->base + l->exports->AddressOfNameOrdinals);
    // Names are in order, so a program can halve the distance.
    DWORD low = 0, high = l->exports->NumberOfNames;
    while (low < high) {
        DWORD middle = (low + high) / 2;
        int order = compare(name, (const char *)l->base + names[middle]);
        if (!order) {
            if (ordinal) *ordinal = l->exports->Base + ordinals[middle];
            return (void *)(l->base + functions[ordinals[middle]]);
        }
        if (order < 0) high = middle; else low = middle + 1;
    }
    return NULL;
}

static int walk(const WCHAR *file, const char *own, DWORD least) {
    HMODULE module = LoadLibraryW(file);
    CHECK(module);
    // The first look, without a word to Windows.
    const IMAGE_DOS_HEADER *dos = (const IMAGE_DOS_HEADER *)module;
    CHECK(dos->e_magic == IMAGE_DOS_SIGNATURE);
    LIBRARY l = open_library(module);
    CHECK(l.nt->Signature == IMAGE_NT_SIGNATURE);
    CHECK(l.nt->FileHeader.Machine == (sizeof(void *) == 8 ? IMAGE_FILE_MACHINE_AMD64 : IMAGE_FILE_MACHINE_I386));
    CHECK(l.nt->FileHeader.SizeOfOptionalHeader == sizeof(IMAGE_OPTIONAL_HEADER));
    CHECK((l.nt->FileHeader.Characteristics & (IMAGE_FILE_DLL | IMAGE_FILE_EXECUTABLE_IMAGE)) ==
          (IMAGE_FILE_DLL | IMAGE_FILE_EXECUTABLE_IMAGE));
    CHECK(l.nt->OptionalHeader.Magic == IMAGE_NT_OPTIONAL_HDR_MAGIC);
    CHECK(l.nt->OptionalHeader.ImageBase == (uintptr_t)module);
    CHECK(l.nt->OptionalHeader.NumberOfRvaAndSizes == IMAGE_NUMBEROF_DIRECTORY_ENTRIES);
    DWORD size = l.nt->OptionalHeader.SizeOfImage;
    CHECK(l.start && l.end > l.start && l.end <= size && !(size & 4095));

    // Each section with its protection, one behind the other.
    const IMAGE_SECTION_HEADER *section = IMAGE_FIRST_SECTION(l.nt);
    DWORD last = l.nt->OptionalHeader.SizeOfHeaders;
    MEMORY_BASIC_INFORMATION info;
    CHECK(VirtualQuery(module, &info, sizeof info) == sizeof info);
    CHECK(info.AllocationBase == module && info.BaseAddress == module && info.Type == MEM_IMAGE);
    CHECK(info.State == MEM_COMMIT && info.Protect == PAGE_READONLY);
    for (WORD i = 0; i < l.nt->FileHeader.NumberOfSections; i++, section++) {
        CHECK(section->VirtualAddress >= last && section->Misc.VirtualSize);
        last = section->VirtualAddress + section->Misc.VirtualSize;
        CHECK(last <= size);
        CHECK(VirtualQuery(l.base + section->VirtualAddress, &info, sizeof info));
        CHECK(info.AllocationBase == module && info.Type == MEM_IMAGE);
        int code = !!(section->Characteristics & IMAGE_SCN_MEM_EXECUTE);
        CHECK(info.Protect == (DWORD)(code ? PAGE_EXECUTE_READ : PAGE_READONLY) || section->Characteristics & IMAGE_SCN_MEM_WRITE);
    }

    MODULEINFO about;
    CHECK(GetModuleInformation(GetCurrentProcess(), module, &about, sizeof about));
    CHECK(about.lpBaseOfDll == module && about.SizeOfImage == size);
    HMODULE all[256], owner = NULL;
    DWORD bytes, listed = 0;
    CHECK(EnumProcessModules(GetCurrentProcess(), all, sizeof all, &bytes) && bytes <= sizeof all);
    for (DWORD i = 0; i < bytes / sizeof *all; i++) listed += all[i] == module;
    CHECK(listed == 1);

    CHECK(l.exports->NumberOfNames >= least);
    CHECK(l.exports->NumberOfFunctions >= l.exports->NumberOfNames);
    CHECK(!lstrcmpiA((const char *)l.base + l.exports->Name, own));
    const DWORD *names = (const DWORD *)(l.base + l.exports->AddressOfNames);
    const DWORD *functions = (const DWORD *)(l.base + l.exports->AddressOfFunctions);
    const WORD *ordinals = (const WORD *)(l.base + l.exports->AddressOfNameOrdinals);
    for (DWORD i = 0; i < l.exports->NumberOfNames; i++) {
        const char *name = (const char *)l.base + names[i];
        CHECK(names[i] < size && ordinals[i] < l.exports->NumberOfFunctions);
        CHECK(!i || compare((const char *)l.base + names[i - 1], name) < 0);
        CHECK(GetProcAddress(module, name));
        CHECK(GetProcAddress(module, MAKEINTRESOURCEA(l.exports->Base + ordinals[i])));
        // One inside of the directory would be the name of another library.
        DWORD function = functions[ordinals[i]];
        if (function >= l.start && function < l.end) continue;
        CHECK(function && function < size);
        if (i % 16) continue;
        CHECK(GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                                 (const WCHAR *)(l.base + function), &owner) && owner == module);
        PVOID header;
        CHECK(RtlPcToFileHeader((PVOID)(l.base + function), &header) == module && header == module);
    }
    CHECK(!find(&l, "NotAnExport", NULL) && !GetProcAddress(module, "NotAnExport"));
    return 0;
}

typedef DWORD (WINAPI *NUMBER)(void);
typedef int (WINAPI *LENGTH)(const char *);
typedef void (WINAPI *SET)(DWORD);
typedef HRESULT (WINAPI *FACTORY)(const GUID *, void **);

static int call(void) {
    HMODULE kernel = GetModuleHandleW(L"kernel32.dll");
    LIBRARY l = open_library(kernel);
    DWORD ordinal = 0;
    NUMBER process = (NUMBER)find(&l, "GetCurrentProcessId", &ordinal);
    NUMBER error = (NUMBER)find(&l, "GetLastError", NULL);
    SET set = (SET)find(&l, "SetLastError", NULL);
    LENGTH length = (LENGTH)find(&l, "lstrlenA", NULL);
    CHECK(process && error && set && length);
    CHECK(process() == GetCurrentProcessId() && process() == ((NUMBER)GetProcAddress(kernel, "GetCurrentProcessId"))());
    NUMBER by_number = (NUMBER)GetProcAddress(kernel, MAKEINTRESOURCEA(ordinal));
    CHECK(by_number && by_number() == GetCurrentProcessId());
    set(1234);
    CHECK(GetLastError() == 1234);
    SetLastError(4321);
    CHECK(error() == 4321);
    // Many times, as a program that keeps the address does.
    for (int i = 0; i < 20000; i++) CHECK(length("exports") == 7);

    HMODULE dxgi = GetModuleHandleW(L"dxgi.dll");
    l = open_library(dxgi);
    static const GUID factory1 = {0x770aae78, 0xf26f, 0x4dba, {0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87}};
    static const GUID nothing = {0x12345678, 0, 0, {0}};
    FACTORY table = (FACTORY)find(&l, "CreateDXGIFactory1", NULL);
    FACTORY asked = (FACTORY)GetProcAddress(dxgi, "CreateDXGIFactory1");
    IUnknown *object = NULL;
    CHECK(table && asked && table(&factory1, (void **)&object) == S_OK && object);
    CHECK(!object->lpVtbl->Release(object));
    CHECK(table(&nothing, (void **)&object) == E_NOINTERFACE && asked(&nothing, (void **)&object) == E_NOINTERFACE);

    // Programs import these by number.
    HMODULE sockets = GetModuleHandleW(L"ws2_32.dll");
    l = open_library(sockets);
    CHECK(find(&l, "WSAStartup", &ordinal) && ordinal == 115);
    CHECK(find(&l, "htons", &ordinal) && ordinal == 9);
    return 0;
}

// A program that wants to know of every call puts its own code over the function.
static int patch(void) {
    HMODULE kernel = GetModuleHandleW(L"kernel32.dll");
    LIBRARY l = open_library(kernel);
    BYTE *code = find(&l, "GetCurrentProcessId", NULL), old[16];
    static const BYTE answer[] = {0xb8, 0x78, 0x56, 0x34, 0x12, 0xc3};
    DWORD before = 0, again = 0;
    CHECK(((NUMBER)code)() == GetCurrentProcessId());
    CHECK(VirtualProtect(code, 16, PAGE_EXECUTE_READWRITE, &before) && before == PAGE_EXECUTE_READ);
    for (int i = 0; i < 16; i++) old[i] = code[i];
    for (unsigned i = 0; i < sizeof answer; i++) code[i] = answer[i];
    CHECK(FlushInstructionCache(GetCurrentProcess(), code, 16));
    CHECK(((NUMBER)code)() == 0x12345678);
    CHECK(VirtualProtect(code, 16, before, &again) && again == PAGE_EXECUTE_READWRITE);
    CHECK(((NUMBER)code)() == 0x12345678);
    CHECK(VirtualProtect(code, 16, PAGE_EXECUTE_READWRITE, &again));
    for (int i = 0; i < 16; i++) code[i] = old[i];
    CHECK(VirtualProtect(code, 16, before, &again));
    CHECK(FlushInstructionCache(GetCurrentProcess(), code, 16));
    CHECK(((NUMBER)code)() == GetCurrentProcessId());
    // All of it at once, with the protections of both sections.
    DWORD size = l.nt->OptionalHeader.SizeOfImage;
    CHECK(VirtualProtect(kernel, size, PAGE_EXECUTE_READWRITE, &before) && before == PAGE_READONLY);
    MEMORY_BASIC_INFORMATION info;
    CHECK(VirtualQuery(kernel, &info, sizeof info) && info.Protect == PAGE_EXECUTE_READWRITE);
    CHECK(info.RegionSize == size && info.AllocationBase == kernel);
    CHECK(((NUMBER)code)() == GetCurrentProcessId());
    return 0;
}

static BYTE *protected_page;
static volatile DWORD faults;
static DWORD protection;

static LONG CALLBACK allow_read(EXCEPTION_POINTERS *exception) {
    EXCEPTION_RECORD *record = exception->ExceptionRecord;
    DWORD old;
    if (record->ExceptionCode != EXCEPTION_ACCESS_VIOLATION || record->NumberParameters < 2 ||
        record->ExceptionInformation[0] || record->ExceptionInformation[1] != (uintptr_t)protected_page ||
        faults || !VirtualProtect(protected_page, 0x4000, protection, &old) || old != PAGE_NOACCESS)
        return EXCEPTION_CONTINUE_SEARCH;
    faults++;
    return EXCEPTION_CONTINUE_EXECUTION;
}

static int denied(void) {
    // Cover a whole host page even on a Mac with 16 KiB pages.
    protected_page = (BYTE *)GetModuleHandleW(L"kernel32.dll") + 0x4000;
    volatile BYTE *byte = protected_page;
    BYTE before = *byte;
    void *handler = AddVectoredExceptionHandler(1, allow_read);
    CHECK(handler && VirtualProtect(protected_page, 0x4000, PAGE_NOACCESS, &protection));
    CHECK(*byte == before && faults == 1);
    CHECK(RemoveVectoredExceptionHandler(handler));
    return 0;
}

static int data(void) {
    HMODULE all[256];
    DWORD before, after;
    CHECK(EnumProcessModules(GetCurrentProcess(), all, sizeof all, &before));
    static const DWORD kinds[][2] = {
        {LOAD_LIBRARY_AS_DATAFILE, 1},
        {LOAD_LIBRARY_AS_IMAGE_RESOURCE, 2},
        {LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE, 2},
        {LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE, 1},
    };
    for (unsigned i = 0; i < ARRAYSIZE(kinds); i++) {
        HMODULE module = LoadLibraryExW(L"winmm.dll", NULL, kinds[i][0]);
        CHECK(module && ((uintptr_t)module & 3) == kinds[i][1]);
        MEMORY_BASIC_INFORMATION info;
        CHECK(VirtualQuery((void *)((uintptr_t)module & ~(uintptr_t)3), &info, sizeof info));
        LIBRARY l = open_library(module);
        CHECK(l.nt->Signature == IMAGE_NT_SIGNATURE && l.nt->OptionalHeader.SizeOfImage);
        CHECK(EnumProcessModules(GetCurrentProcess(), all, sizeof all, &after) && after == before);
        CHECK(FreeLibrary(module));
        SetLastError(0);
        CHECK(!LoadLibraryExW(L"no-such-library.dll", NULL, kinds[i][0]) && GetLastError() == ERROR_FILE_NOT_FOUND);
    }
    SetLastError(0);
    CHECK(!LoadLibraryExW(L"no-such-library.dll", NULL, DONT_RESOLVE_DLL_REFERENCES));
    CHECK(GetLastError() == ERROR_MOD_NOT_FOUND);
    HMODULE module = LoadLibraryExW(L"winmm.dll", NULL, DONT_RESOLVE_DLL_REFERENCES);
    CHECK(module && module == GetModuleHandleW(L"winmm.dll") && FreeLibrary(module));
    return 0;
}

// Windows itself reads from the image, before the program ever did.
static int through_calls(void) {
    HMODULE module = LoadLibraryW(L"version.dll");
    BYTE copy[64];
    SIZE_T done = 0;
    CHECK(module && ReadProcessMemory(GetCurrentProcess(), module, copy, sizeof copy, &done));
    CHECK(done == sizeof copy && same(copy, module, sizeof copy) && copy[0] == 'M' && copy[1] == 'Z');
    module = LoadLibraryW(L"imm32.dll");
    WCHAR letters[2];
    CHECK(module && MultiByteToWideChar(CP_ACP, 0, (const char *)module, 2, letters, 2) == 2);
    CHECK(letters[0] == 'M' && letters[1] == 'Z');
    module = LoadLibraryW(L"setupapi.dll");
    CHECK(module);
    WCHAR path[MAX_PATH];
    HANDLE file = CreateFileW(L"library-images.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                              FILE_FLAG_DELETE_ON_CLOSE, NULL);
    DWORD bytes = 0;
    CHECK(file != INVALID_HANDLE_VALUE && WriteFile(file, module, 64, &bytes, NULL) && bytes == 64);
    CHECK(CloseHandle(file));
    DWORD length = GetModuleFileNameW(module, path, MAX_PATH);
    static const WCHAR name[] = L"\\setupapi.dll";
    CHECK(length > ARRAYSIZE(name) && !lstrcmpiW(path + length - (ARRAYSIZE(name) - 1), name));
    return 0;
}

static int strings(void) {
    BYTE copy[64];
    const BYTE *source = (const BYTE *)LoadLibraryW(L"crypt32.dll");
    BYTE *dest = copy;
    SIZE_T count = sizeof copy;
    CHECK(source);
    __asm__ volatile("rep movsb" : "+S"(source), "+D"(dest), "+c"(count) :: "memory");
    CHECK(!count && dest == copy + sizeof copy && copy[0] == 'M' && copy[1] == 'Z');
    CHECK(same(source - sizeof copy, copy, sizeof copy));

    source = (const BYTE *)LoadLibraryW(L"winhttp.dll");
    dest = (BYTE *)LoadLibraryW(L"wininet.dll");
    CHECK(source && dest);
    count = 2;
    BYTE equal;
    __asm__ volatile("repe cmpsb; sete %0" : "=q"(equal), "+S"(source), "+D"(dest), "+c"(count) :: "memory", "cc");
    CHECK(equal && !count);

    dest = (BYTE *)LoadLibraryW(L"bcrypt.dll");
    CHECK(dest);
    count = 64;
    __asm__ volatile("repne scasb" : "+D"(dest), "+c"(count) : "a"('Z') : "memory", "cc");
    CHECK(count == 62 && dest[-1] == 'Z');
    return 0;
}

static HMODULE shared;
static HANDLE go;

static DWORD WINAPI look(void *unused) {
    (void)unused;
    WaitForSingleObject(go, INFINITE);
    LIBRARY l = open_library(shared);
    return l.nt->Signature == IMAGE_NT_SIGNATURE && find(&l, "GetFileVersionInfoSizeW", NULL) == NULL
        && l.exports->NumberOfNames ? 1 : 0;
}

// The first look of several threads at the same time.
static int together(void) {
    static const WCHAR *const files[] = {L"d3d11.dll", L"gdi32.dll", L"ole32.dll", L"shell32.dll"};
    for (unsigned i = 0; i < ARRAYSIZE(files); i++) {
        HANDLE threads[4];
        CHECK((shared = LoadLibraryW(files[i])) && (go = CreateEventW(NULL, TRUE, FALSE, NULL)));
        for (int n = 0; n < 4; n++) CHECK((threads[n] = CreateThread(NULL, 0, look, NULL, 0, NULL)));
        Sleep(5);
        CHECK(SetEvent(go) && !WaitForMultipleObjects(4, threads, TRUE, INFINITE));
        for (int n = 0; n < 4; n++) {
            DWORD code = 0;
            CHECK(GetExitCodeThread(threads[n], &code) && code == 1 && CloseHandle(threads[n]));
        }
        CloseHandle(go);
    }
    return 0;
}

uint64_t WINAPI entry(void) {
    int line;
    if ((line = strings())) return 0xe0000 + line;
    if ((line = walk(L"kernel32.dll", "kernel32.dll", 400))) return 0x10000 + line;
    if ((line = walk(L"ntdll.dll", "ntdll.dll", 20))) return 0x20000 + line;
    if ((line = walk(L"dxgi.dll", "dxgi.dll", 3))) return 0x30000 + line;
    const WCHAR *graphics = sizeof(void *) == 8 ? L"d3d12.dll" : L"d3d9.dll";
    if ((line = walk(graphics, sizeof(void *) == 8 ? "d3d12.dll" : "d3d9.dll", 1))) return 0x40000 + line;
    if ((line = walk(L"user32.dll", "user32.dll", 200))) return 0x50000 + line;
    if ((line = walk(L"advapi32.dll", "advapi32.dll", 50))) return 0x60000 + line;
    if ((line = walk(L"ws2_32.dll", "ws2_32.dll", 30))) return 0x70000 + line;
    if ((line = call())) return 0x80000 + line;
    if ((line = patch())) return 0x90000 + line;
    if ((line = data())) return 0xa0000 + line;
    if ((line = denied())) return 0xd0000 + line;
    if ((line = through_calls())) return 0xb0000 + line;
    if ((line = together())) return 0xc0000 + line;
    return 0x4c494d31;
}
