#include <stddef.h>
#include <stdint.h>
#define DLL __declspec(dllimport)
DLL int _stricmp(const char *, const char *);
DLL int _strnicmp(const char *, const char *, size_t);
DLL int __stdio_common_vsscanf(uint64_t, const char *, size_t, const char *, void *, const void *);

uint64_t entry(void) {
    char key[12], value[20];
    unsigned n;
    void *fields[] = {key, value, &n};
    // The secure functions also pass the room of each text.
    void *rooms[] = {key, (void *)5, value, (void *)20, &n};
    for (unsigned i = 0; i < 12000; i++) {
        key[5] = value[6] = '!';
        if (__stdio_common_vsscanf(0, "nAME =sample; 12", SIZE_MAX, "%11[^; =] =%19[^;]%*c%u", NULL, fields) != 3 ||
            _stricmp(key, "name") || _stricmp(value, "sample") || n != 12 || key[5] != '!') return 2;
        if (__stdio_common_vsscanf(0, "file444 data", SIZE_MAX, "%*[^0-9]%3s %4c", NULL, fields) != 2 ||
            _stricmp(key, "444") || _strnicmp(value, "data", 4) || value[4] != 'l') return 3;
        if (__stdio_common_vsscanf(1, "nAME =sample; 7", SIZE_MAX, "%[^; =] =%[^;]%*c%u", NULL, rooms) != 3 ||
            _stricmp(key, "name") || _stricmp(value, "sample") || n != 7 || key[5] != '!') return 4;
    }
    return 0x464c4453;
}
