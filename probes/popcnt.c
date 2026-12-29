#include <stdint.h>

#ifndef ITERATIONS
#define ITERATIONS 4096
#endif

uint64_t entry(void) {
    uint64_t bits = 0xf00d0123aabbccddULL;
    uint64_t sum = 0;
    for (unsigned i = 0; i < ITERATIONS; i++) {
        bits = bits * 6364136223846793005ULL + 1;
        uint64_t x = bits;
        __asm__ volatile("popcnt %0, %0" : "+d"(x) :: "cc");
        sum += x;
    }
    return sum;
}
