#include "pipeline12.h"

#define BLACK_SAMPLE_LINE
enum { ROWS = 1, ROW_BYTES = 32 * 4 };
static const UINT tag = 0x1d130000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_B8G8R8A8_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    (void)y;
    for (UINT x = 0; x < W; ++x) {
        row[4 * x] = x & 1 ? 224 : 32;
        row[4 * x + 1] = 128;
        row[4 * x + 2] = x & 1 ? 32 : 224;
        row[4 * x + 3] = 64 + 5 * x;
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    (void)v;
    BYTE low = view ? 4 : 32, high = view ? 190 : 224;
    BYTE rgb[] = {u & 1 ? low : high, view ? 55 : 128, u & 1 ? high : low};
    for (UINT c = 0; c < 3; ++c) {
        int diff = (int)((pixel >> (8 * c)) & 255) - rgb[c];
        if (diff > (int)view || diff < -(int)view)
            return 0;
    }
    return (pixel >> 24) == 64 + 5 * u;
}
