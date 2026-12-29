// Lets the vkd3d-proton test program run under Black with one test and no console.
// tools/check-d3d12-suite writes the name of the test over the marker, and every
// line that the program prints becomes debug output.
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

__attribute__((used)) volatile char selected[128] = "@@BLACK_TEST@@";

static int text_mode, commit_mode;
static int *file_mode(void) { return &text_mode; }
static int *file_commit(void) { return &commit_mode; }
void *import_fmode __asm__("__imp___p__fmode") = (void *)file_mode;
void *import_commode __asm__("__imp___p__commode") = (void *)file_commit;

char *getenv(const char *name) { return strcmp(name, "VKD3D_TEST_MATCH") ? NULL : (char *)selected; }
void *import_getenv __asm__("__imp_getenv") = (void *)getenv;

static void print(const char *text) {
    static char line[16384];
    static unsigned used;
    for (; *text; ++text) {
        if (used < sizeof(line) - 1)
            line[used++] = *text;
        if (*text == '\n') {
            line[used] = 0;
            OutputDebugStringA(line);
            used = 0;
        }
    }
}

static int print_line(const char *text) {
    print(text);
    print("\n");
    return 0;
}
void *import_puts __asm__("__imp_puts") = (void *)print_line;

extern int __mingw_vsnprintf(char *, size_t, const char *, va_list);
int __mingw_vprintf(const char *format, va_list args) {
    static char text[8192];
    int n = __mingw_vsnprintf(text, sizeof(text), format, args);
    print(text);
    return n;
}

int __mingw_printf(const char *format, ...) {
    va_list args;
    va_start(args, format);
    int n = __mingw_vprintf(format, args);
    va_end(args);
    return n;
}

extern int __cdecl __stdio_common_vsprintf(unsigned long long, char *, size_t, const char *, _locale_t, va_list);
static int print_file(unsigned long long options, FILE *file, const char *format, _locale_t locale, va_list args) {
    static char text[8192];
    (void)file;
    int n = __stdio_common_vsprintf(options | 2, text, sizeof(text), format, locale, args);
    print(text);
    return n;
}
void *import_vfprintf __asm__("__imp___stdio_common_vfprintf") = (void *)print_file;

extern int program(int, char **) __asm__("main");
void black_entry(void) {
    static char *args[] = {"d3d12.exe", NULL};
    ExitProcess(program(1, args));
}
