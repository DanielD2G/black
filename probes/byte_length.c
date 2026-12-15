#include <stdint.h>
#include <string.h>

static char text[1024];

uint64_t entry(void) {
    for (unsigned i = 0; i < 1023; ++i)
        text[i] = (char)(31 + i % 220);
    uint64_t n = 0;
    for (unsigned i = 0; i < 10000; ++i)
        n += strlen(text + (i % 32));
    return n;
}
