#include "pipeline12.h"

enum { ROWS = 2, ROW_BYTES = 64 };
static const UINT tag = 0xbc700000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_BC7_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_BC7_UNORM_SRGB};
#include "sample_format12.h"

static const BYTE colors[8][4] = {
    {255, 1, 1, 255}, {1, 255, 1, 193}, {1, 1, 255, 129}, {255, 129, 33, 255},
    {129, 65, 193, 255}, {33, 193, 225, 255}, {225, 65, 129, 193}, {129, 129, 129, 129}};
static const BYTE linear[8][4] = {
    {255, 0, 0, 255}, {0, 255, 0, 193}, {0, 0, 255, 129}, {255, 56, 4, 255},
    {56, 13, 136, 255}, {4, 136, 192, 255}, {192, 13, 56, 193}, {56, 56, 56, 129}};

static void encode(uint64_t *block, UINT index) {
    // BC7 mode 6 has paired seven-bit channels and one shared low bit per endpoint.
    const BYTE *a = colors[index], *b = colors[(index + 3) & 7];
    uint64_t bits = 0x40 | (1ull << 63);
    for (UINT c = 0; c < 4; ++c) {
        bits |= ((uint64_t)a[c] >> 1) << (7 + 14 * c);
        bits |= ((uint64_t)b[c] >> 1) << (14 + 14 * c);
    }
    block[0] = bits;
    // Second low bit, three-bit anchor at zero, then alternating indices 15 and 0.
    block[1] = 0x0f0ff0f00f0ff0f1ull;
}

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W / 4; ++x)
        encode((uint64_t *)(row + x * 16), y * (W / 4) + x);
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    UINT index = (v / 4 * 4 + u / 4 + 3 * ((u ^ v) & 1)) & 7;
    const BYTE *expected = view ? linear[index] : colors[index];
    for (UINT c = 0; c < 4; ++c) {
        int diff = (int)((pixel >> (8 * c)) & 255) - expected[c];
        int tolerance = view && c < 3;
        if (diff > tolerance || diff < -tolerance)
            return 0;
    }
    return 1;
}
