#include "pipeline12.h"

enum { ROWS = 2, ROW_BYTES = 32 };
static const UINT tag = 0xbc100000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_BC1_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC1_UNORM_SRGB};
#include "sample_format12.h"

static const uint16_t rgb565[] = {0xf800, 0x07e0, 0x001f, 0x8408, 0x65ed, 0x2993, 0xf9ea, 0xa51a};
static const BYTE colors[8][3] = {
    {255, 0, 0}, {0, 255, 0}, {0, 0, 255}, {132, 130, 66},
    {99, 190, 107}, {41, 48, 156}, {255, 60, 82}, {165, 162, 214}};
static const BYTE linear[8][3] = {
    {255, 0, 0}, {0, 255, 0}, {0, 0, 255}, {59, 57, 14},
    {32, 131, 37}, {6, 8, 85}, {255, 12, 22}, {96, 92, 171}};

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W / 4; ++x) {
        UINT block = y * (W / 4) + x;
        UINT *dst = (UINT *)(row + x * 8);
        dst[0] = rgb565[block] | ((UINT)rgb565[(block + 3) & 7] << 16);
        // Block 2 has ordered endpoints and can select transparent black with index 3.
        dst[1] = block == 2 ? 0x33cc33cc : 0x11441144;
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    UINT block = (v / 4) * 4 + u / 4;
    UINT odd = (u ^ v) & 1;
    if (block == 2 && odd)
        return pixel == 0;
    UINT index = (block + 3 * odd) & 7;
    const BYTE *expected = view ? linear[index] : colors[index];
    for (UINT c = 0; c < 3; ++c) {
        int diff = (int)((pixel >> (8 * c)) & 255) - expected[c];
        if (diff > 1 || diff < -1)
            return 0;
    }
    return (pixel >> 24) == 255;
}
