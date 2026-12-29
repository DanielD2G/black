#include <stdint.h>
#include <windows.h>

typedef void *(*Alloc)(size_t);
typedef void (*Free)(void *);

uint64_t entry(void) {
    HMODULE player = LoadLibraryW(L"UnityPlayer.dll");
    if (!player || !GetProcAddress(player, "UnityMain"))
        return 1;
    HMODULE assembly = LoadLibraryW(L"GameAssembly.dll");
    if (!assembly)
        return 0xa0000000u | GetLastError();
    if (!GetProcAddress(assembly, "il2cpp_init") || !GetProcAddress(assembly, "il2cpp_domain_get") ||
        !GetProcAddress(assembly, "il2cpp_thread_attach") || !GetProcAddress(assembly, "il2cpp_shutdown"))
        return 2;
    Alloc allocate = (Alloc)(uintptr_t)GetProcAddress(assembly, "il2cpp_alloc");
    Free release = (Free)(uintptr_t)GetProcAddress(assembly, "il2cpp_free");
    if (!allocate || !release)
        return 3;
    static const size_t sizes[] = {13, 4097, 65536};
    BYTE *blocks[3];
    for (unsigned i = 0; i < 3; ++i) {
        blocks[i] = allocate(sizes[i]);
        if (!blocks[i])
            return 4;
        for (size_t j = 0; j < sizes[i]; ++j)
            blocks[i][j] = (BYTE)(i * 11 + j * 17);
    }
    for (unsigned i = 0; i < 3; ++i) {
        for (size_t j = 0; j < sizes[i]; ++j)
            if (blocks[i][j] != (BYTE)(i * 11 + j * 17))
                return 5;
        release(blocks[i]);
    }
    if (!FreeLibrary(assembly) || !FreeLibrary(player))
        return 6;
    return 0x424c4143;
}
