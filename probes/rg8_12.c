#include "pipeline12.h"

#ifdef BLACK_RG8
enum { CHANNELS = 2 };
static const UINT tag = 0x8a200000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R8G8_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8_UNORM};
#else
enum { CHANNELS = 1 };
static const UINT tag = 0x8a100000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R8_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8_UNORM};
#endif
enum { ROWS = 8, ROW_BYTES = 16 * CHANNELS };
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x) {
        row[CHANNELS * x] = (BYTE)(17 * x + 41 * y);
        if (CHANNELS == 2)
            row[CHANNELS * x + 1] = (BYTE)(29 * y + 7 * x + 3);
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    (void)view;
    UINT red = (u * 17 + v * 41) & 255;
    UINT green = CHANNELS == 2 ? (v * 29 + u * 7 + 3) & 255 : 0;
    return pixel == (0xff000000 | (green << 8) | red);
}
