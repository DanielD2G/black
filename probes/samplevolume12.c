#include "pipeline12.h"

#define BLACK_SAMPLE_VOLUME
enum { ROWS = 8, ROW_BYTES = 16 * 4 };
static const UINT tag = 0x3d120000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_B8G8R8A8_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x) {
        row[4 * x] = y < H ? 32 : 224;
        row[4 * x + 1] = 16 + 32 * (y % H);
        row[4 * x + 2] = y < H ? 224 : 32;
        row[4 * x + 3] = 80 + 10 * x;
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    // The shader samples (u, v, u). Alpha tracks X and must bypass sRGB decoding.
    static const BYTE green[] = {1, 8, 20, 41, 71, 111, 161, 222};
    BYTE low = view ? 4 : 32, high = view ? 190 : 224;
    BYTE rgb[] = {u < W / 2 ? high : low, view ? green[v] : 16 + 32 * v, u < W / 2 ? low : high};
    for (UINT c = 0; c < 3; ++c) {
        int diff = (int)((pixel >> (8 * c)) & 255) - rgb[c];
        if (diff > (int)view || diff < -(int)view)
            return 0;
    }
    return (pixel >> 24) == 80 + 10 * u;
}
