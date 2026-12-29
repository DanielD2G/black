#include <stdint.h>
#include <stddef.h>
#define DLL __declspec(dllimport)
DLL char *strpbrk(const char *, const char *);
DLL size_t strspn(const char *, const char *), strcspn(const char *, const char *);
DLL double strtod(const char *, char **), atof(const char *);
DLL long strtol(const char *, char **, int);
DLL int __stdio_common_vsscanf(uint64_t, const char *, size_t, const char *, void *, const void *);
DLL void *fopen(const char *, const char *);
DLL int fseek(void *, long, int), fclose(void *), feof(void *);
DLL long ftell(void *);
DLL size_t fread(void *, size_t, size_t, void *);
DLL char *fgets(char *, int, void *);
DLL void qsort(void *, size_t, size_t, int (*)(const void*, const void*));
DLL void *bsearch(const void *, const void *, size_t, size_t, int (*)(const void*, const void*));
static int compare(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}
#ifndef ROUNDS
#define ROUNDS 128
#endif
uint64_t entry(void) {
    const char *text = "alpha/beta.09";
    const char *number = "  -15.75e+1;";
    const char *integer = "0x2f.end";
    uint32_t fields[3] = {0, 0, 0x11223344};
    void *args[] = {fields, fields + 1};
    for (unsigned i = 0; i < ROUNDS; ++i) {
        char *end = NULL;
        if (strpbrk(text, "./") != text + 5 || strpbrk(text, "Q?") ||
            strspn(text, "alhp") != 5 || strcspn(text, "/.") != 5) return 1;
        if (strtod(number, &end) != -157.5 || end != number + 11 || atof("0x1.8p2") != 6.) return 2;
        if (strtol(integer, &end, 0) != 47 || end != integer + 4) return 3;
        if (__stdio_common_vsscanf(0, "31:fa", SIZE_MAX, "%u:%2x", NULL, args) != 2 ||
            fields[0] != 31 || fields[1] != 250 || fields[2] != 0x11223344) return 4;
    }
    for (unsigned i = 0; i < 10; i++) {
        int items[] = {7, 19, 1, 3, -5}, key = 3;
        qsort(items, 5, sizeof(int), compare);
        if (items[0] != -5 || items[1] != 1 || items[2] != 3 || items[3] != 7 || items[4] != 19) return 5;
        if (bsearch(&key, items, 5, sizeof(int), compare) != &items[2]) return 6;
    }
#ifdef MOUNTED
    void *f = fopen("stream.bin", "rb");
#else
    void *f = fopen("C:\\game.exe", "rb");
#endif
    if (!f) return 7;
    for (unsigned i = 0; i < ROUNDS; i++) {
        char buf[10] = {0};
        if (fseek(f, 0, 0) || fread(buf, 1, 2, f) != 2 || buf[0] != 'M' || buf[1] != 'Z' || ftell(f) != 2) return 8;
        if (fseek(f, -2, 1) || fgets(buf, 3, f) != buf || buf[0] != 'M' || buf[1] != 'Z' || buf[2]) return 9;
        if (fseek(f, -3, 2) || fread(buf, 2, 4, f) != 1 || !feof(f)) return 10;
    }
    if (fclose(f)) return 11;
    return 0x43525431;
}
