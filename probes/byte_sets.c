#include <stdint.h>
#include <string.h>

#ifndef ITERATIONS
#define ITERATIONS 32
#endif

static __attribute__((noinline)) uint64_t check_sets(void) {
    static const char bytes[] = { 'a', 'b', (char)0x80, 'c', (char)0xff, '/', 'x', 0 };
    const char *sets[] = {"", "?", "/", "c", "x/", "\x80\xff", "x\x80\xff", "ab", "ab\x80", "ab\x80" "c\xff/x"};
    const uint8_t rejected[] = {7, 7, 5, 3, 5, 2, 2, 0, 0, 0};
    const uint8_t accepted[] = {0, 0, 0, 0, 0, 0, 0, 2, 3, 7};
    if (strlen(bytes) != 7 || strpbrk("", bytes) || strspn("", bytes) || strcspn("", bytes)) return 1;
    for (unsigned i = 0; i < sizeof(sets)/sizeof(*sets); ++i) {
        const char *set = sets[i];
        if (strpbrk(bytes, set) != (rejected[i] == 7 ? NULL : bytes + rejected[i])) return 10 + i;
        if (strcspn(bytes, set) != rejected[i]) return 20 + i;
        if (strspn(bytes, set) != accepted[i]) return 30 + i;
    }
    return 0x42595445;
}

uint64_t entry(void) {
    for (unsigned i = 0; i < ITERATIONS; i++) {
        __asm__ volatile("" ::: "memory");
        uint64_t result = check_sets();
        if (result != 0x42595445) return result;
    }
    return 0x42595445;
}
