// REP STOS and MOVS over more memory than Black moves in one step.
#include <windows.h>
#include <stdint.h>

#define MB ((size_t)1 << 20)
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static void *fill(void *to, uint64_t value, size_t count) {
    __asm__ volatile("rep stosq" : "+D"(to), "+c"(count) : "a"(value) : "memory");
    return count ? NULL : to;
}

static BOOL copy(uint8_t *to, const uint8_t *from, size_t count) {
    uint8_t *end = to + count;
    const uint8_t *last = from + count;
    __asm__ volatile("rep movsb" : "+D"(to), "+S"(from), "+c"(count) : : "memory");
    return !count && to == end && from == last;
}

static BOOL copy_back(uint8_t *to, const uint8_t *from, size_t words) {
    uint8_t *begin = to - 8;
    const uint8_t *first = from - 8;
    to += 8 * (words - 1);
    from += 8 * (words - 1);
    __asm__ volatile("std\n\trep movsq\n\tcld" : "+D"(to), "+S"(from), "+c"(words) : : "memory", "cc");
    return !words && to == begin && from == first;
}

uint64_t entry(void) {
    const size_t size = 130 * MB + 8;
    uint8_t *a = VirtualAlloc(NULL, 2 * size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    CHECK(a);
    uint8_t *b = a + size;
    CHECK(fill(a, 0x1122334455667788, size / 8) == a + size && !b[0]);
    // Marks around the edges of the steps, in both directions.
    const size_t at[] = {0, 2 * MB + 7, 64 * MB - 1, 64 * MB, 66 * MB + 8, 128 * MB - 1, 128 * MB, size - 1};
    for (unsigned i = 0; i < 8; ++i) {
        CHECK(a[at[i]] == (uint8_t)(0x88 - 0x11 * (at[i] & 7)));
        a[at[i]] = (uint8_t)(i + 1);
    }
    CHECK(copy(b, a, size));
    for (unsigned i = 0; i < 8; ++i)
        CHECK(b[at[i]] == i + 1);
    CHECK(b[size / 2] == a[size / 2]);
    // Overlapping, towards higher addresses.
    CHECK(copy_back(a + 8, a, size / 8 - 1));
    for (unsigned i = 0; i + 1 < 8; ++i)
        CHECK(a[at[i] + 8] == i + 1);
    CHECK(VirtualFree(a, 0, MEM_RELEASE));
    return 0x5245504c;
}
