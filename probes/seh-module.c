#include <windows.h>

// A stack walker in the program can find the three return sites.
int entry(void) {
    MEMORY_BASIC_INFORMATION m;
    for (BYTE *p = 0; VirtualQuery(p, &m, sizeof(m));) {
        BYTE *next = (BYTE *)m.BaseAddress + m.RegionSize;
        if (next <= p) break;
        if (m.State == MEM_COMMIT && m.Protect == PAGE_EXECUTE_READ &&
            m.Type == MEM_PRIVATE && m.RegionSize >= 0x2000 && *(WORD *)p == IMAGE_DOS_SIGNATURE) {
            for (int i = 0; i < 3; i++) {
                DWORD64 base;
                DWORD rva = 0x1000 + i * 64;
                PRUNTIME_FUNCTION row = RtlLookupFunctionEntry((DWORD64)p + rva + 2, &base, 0);
                if (!row || base != (DWORD64)p || row->BeginAddress != rva)
                    return 2;
            }
            return 42;
        }
        p = next;
    }
    return 1;
}
