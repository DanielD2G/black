// Prints what probes/matrix12/values.h makes of the formats that come in, one per line: number, name and parent.
// tools/tests/test_check_matrix12.py works the same out on its own.
#include <stdarg.h>
#include <stdio.h>
typedef unsigned int UINT;
#include "../../probes/matrix12/values.h"

static char line[1024];
static void say(const char *text, ...) {
    va_list args;
    va_start(args, text);
    vsnprintf(line, sizeof(line), text, args);
    va_end(args);
    puts(line);
}
static void words(const char *name, const UINT *v, UINT count) {
    printf(" %s=", name);
    for (UINT i = 0; i < count; ++i)
        printf(i ? ":%x" : "%x", v[i]);
}

int main(void) {
    static char names[256][40];
    UINT id, parent, formats = 0;
    while (formats < 256 && scanf("%u %39s %u", &id, names[formats], &parent) == 3) {
        Format f;
        if (!read_format(&f, id, names[formats], parent))
            return printf("%s has a name that nobody can read\n", names[formats]), 1;
        ++formats;
        UINT mask[4];
        mask_of(&f, mask);
        printf("format %u bytes=%u wide=%u high=%u planes=%u", id, f.bytes, f.wide, f.high, f.planes);
        words("mask", mask, 4);
        for (UINT i = 0; i < 80; ++i) {
            const UINT x = i % 9, y = i / 9, z = i % 3, level = i % 2;
            UINT raw[4], again[4];
            Value v, slack;
            pattern(&f, x, y, z, level, raw);
            texel(&f, x, y, z, level, &v, slack.f);
            encode(&f, &v, again);
            printf("\ntexel x=%u y=%u", x, y);
            words("raw", raw, 4);
            words("value", v.u, 4);
            words("slack", slack.u, 4);
            words("again", again, 4);
        }
        puts("");
    }
    // What the comparison says when all is right, when something is wrong, and when a value is spoiled.
    const UINT at[5] = {1, 2, 3, 4, 5}, is[2] = {7, 0x1ff}, must[2] = {7, 0xff}, mask[2] = {~0u, 0xff};
    const float got[2] = {.5f, 2}, want[2] = {.5f, 2.01f}, near[2] = {0, .1f}, none[2] = {0};
    for (spoil = 0; spoil < 5; ++spoil) {
        Check a = {.cell = 9, .step = "bits", .total = 3}, b = {.cell = 9, .step = "numbers", .total = 3};
        for (UINT i = 0; i < 3; ++i) {
            same(&a, at, is, must, i == 2 && !spoil ? NULL : mask, 2);
            near_to(&b, at, got, want, i == 2 && !spoil ? none : near, 2);
        }
        finish(&a), finish(&b);
    }
    Check c = {.cell = 9, .step = "short", .total = 2};
    same(&c, at, is, must, mask, 2);
    finish(&c);
    // The nearest number of 10, 11 and 16 bits, to the even one in a tie.
    static const float some[] = {0, 1, 1.00048828125f, 1.0009765625f, 1.00146484375f, 65504, 65519, 65520, 5.9604645e-8f, 2.9802322e-8f,
                                 3.1e-8f, 6.1035156e-5f, 6.0975552e-5f, -2, .1f, 1e-10f, 1e10f, -.3f};
    for (UINT i = 0; i < sizeof(some) / sizeof(*some); ++i) {
        const Value v = {.f = {some[i]}};
        printf("half %x %x %x %x\n", v.u[0], pack_float(some[i], 10, 1), pack_float(some[i], 6, 0), pack_float(some[i], 5, 0));
    }
    // Bits that a device made out of numbers: what is one step away, and what is spoiled.
    static const struct { const char *name; UINT got, want; } pairs[] = {
        {"R8_UNORM", 0x33, 0x34}, {"R8_UNORM", 0x33, 0x35}, {"R8_UNORM", 0xff, 0}, {"R8_SNORM", 0x80, 0x81}, {"R8_SNORM", 0xff, 0},
        {"R8_SNORM", 0xff, 1}, {"R8_UINT", 1, 2}, {"R16_FLOAT", 0x3bff, 0x3c00}, {"R16_FLOAT", 0x8000, 0}, {"R16_FLOAT", 0x8001, 1},
        {"R16_FLOAT", 0xbc01, 0xbc00}, {"R32_FLOAT", 0x3f800001, 0x3f800000}, {"R11G11B10_FLOAT", 0x3bf, 0x3c0},
        {"R10G10B10A2_UNORM", 0xc0000000, 0x80000000}, {"R10G10B10A2_UNORM", 0x100400, 0}, {"B8G8R8X8_UNORM", 0xff000000, 0},
        {"D24_UNORM_S8_UINT", 0x5a000001, 0x5a000000}, {"D24_UNORM_S8_UINT", 0x5b000000, 0x5a000000}};
    for (UINT i = 0; i < sizeof(pairs) / sizeof(*pairs); ++i) {
        const UINT is[4] = {pairs[i].got}, must[4] = {pairs[i].want};
        Format f;
        UINT bad[3];
        read_format(&f, 0, pairs[i].name, 0);
        for (UINT k = 0; k < 3; ++k) {              // As it is, with no step allowed, and the same bits with a spoiled value.
            Check c = {.total = 1};
            spoil = k == 2;
            nearly(&c, at, &f, is, k == 2 ? is : must, k != 1);
            bad[k] = c.bad;
        }
        printf("near %s %x %x %u%u%u\n", pairs[i].name, pairs[i].got, pairs[i].want, bad[0], bad[1], bad[2]);
    }
    // Numbers between two steps of a target: what may be there, exactly, with .6 of a step and with 1.5.
    static const struct { const char *name; UINT got; float want; } drawn[] = {
        {"R8_UNORM", 0x80, .5f}, {"R8_UNORM", 0x7f, .5f}, {"R8_UNORM", 0x7e, .5f}, {"R8_UNORM", 0x81, .5f}, {"R8_UNORM", 0xff, 7},
        {"R8_UNORM", 0x40, .25f}, {"R8_UNORM", 0x3f, .25f}, {"R8_SNORM", 0xc0, -.5f}, {"R8_SNORM", 0x81, -7}, {"R8_SNORM", 0x40, -.5f},
        {"R8G8B8A8_UNORM_SRGB", 0xbc, .5f}, {"R8G8B8A8_UNORM_SRGB", 0x80, .5f}, {"R16_FLOAT", 0x3800, .5f}, {"R16_FLOAT", 0x3801, .5f},
        {"R16_FLOAT", 0x3802, .5f}, {"R16_FLOAT", 0x7e00, .5f}, {"R32_FLOAT", 0x3f000001, .5f}, {"R32_FLOAT", 0x3f000000, .5f},
        {"R8_UINT", 0, .5f}, {"R8_UINT", 1, .5f}};
    for (UINT i = 0; i < sizeof(drawn) / sizeof(*drawn); ++i) {
        static const float steps[4] = {0, .6f, 1.5f, 0};
        const UINT is[4] = {drawn[i].got};
        const Value want = {.f = {drawn[i].want}};
        Format f;
        UINT bad[4];
        read_format(&f, 0, drawn[i].name, 0);
        for (UINT k = 0; k < 4; ++k) {              // The last one is the same answer with a spoiled value.
            Check c = {.total = 1};
            spoil = k == 3;
            lands(&c, at, &f, is, &want, steps[k]);
            bad[k] = c.bad;
        }
        printf("lands %s %x %g %u%u%u%u\n", drawn[i].name, drawn[i].got, drawn[i].want, bad[0], bad[1], bad[2], bad[3]);
    }
    return 0;
}
