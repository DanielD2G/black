#include <stddef.h>
#include <stdint.h>

__declspec(dllimport) int __stdio_common_vswscanf(uint64_t, const wchar_t *, size_t, const wchar_t *, void *, const void *);
__declspec(dllimport) int __stdio_common_vsscanf(uint64_t, const char *, size_t, const char *, void *, const void *);

#ifndef ITERATIONS
#define ITERATIONS 1
#endif

uint64_t entry(void) {
    uint32_t fields[5] = {0, 0, 0, 0, 0xdecafbad};
    const void *args[] = {fields, fields+1, fields+2, fields+3};
    const size_t all = (size_t)-1;
    for (unsigned i = 0; i < ITERATIONS; ++i) {
        if (__stdio_common_vsscanf(0, "27.04.16.09", all, "%u.%02u.%02u.%02u", NULL, args) != 4 ||
            fields[0] != 27 || fields[1] != 4 || fields[2] != 16 || fields[3] != 9) return 1;
    }
    if (__stdio_common_vswscanf(2, L"VID_c0DeA", all, L"VID_%4X", NULL, args) != 1 ||
        fields[0] != 0xc0de || fields[1] != 4) return 2;
    if (__stdio_common_vswscanf(0, L"PID_0b34", 7, L"PID_%4X", NULL, args) != 1 ||
        fields[0] != 0xb3 || fields[1] != 4) return 3;
    if (__stdio_common_vswscanf(0, L"9.07.03.81", all, L"%u.%02u.%02u.%02u", NULL, args) != 4 ||
        fields[0] != 9 || fields[1] != 7 || fields[2] != 3 || fields[3] != 81 ||
        fields[4] != 0xdecafbad) return 4;
    if (__stdio_common_vswscanf(0, L"VID_", all, L"VID_%4X", NULL, args) != -1 ||
        __stdio_common_vswscanf(0, L"PID_zz", all, L"PID_%4X", NULL, args) != 0 ||
        fields[0] != 9) return 5;
    return 0x5343414e;
}
