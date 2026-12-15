#include "pipeline12.h"

#define BLACK_SAMPLE_VOLUME
#define BLACK_VOLUME_SIDE 64
enum { ROWS = BLACK_VOLUME_SIDE, ROW_BYTES = BLACK_VOLUME_SIDE };
static const UINT tag = 0x3d130000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R8_UNORM;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8_UNORM};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x)
        row[x] = (BYTE)(17 * x + 41 * (y % H) + 7 * (y / H) + 13);
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    return !view && pixel == (0xff000000u | (BYTE)(24 * u + 41 * v + 13));
}
