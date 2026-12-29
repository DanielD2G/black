#include "pipeline12.h"

enum { ROWS = 2, ROW_BYTES = 32 };
static const UINT tag = 0xbc400000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_BC4_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_BC4_UNORM};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W / 4; ++x) {
        UINT block = y * (W / 4) + x;
        UINT first = block * 31, second = 255 - first;
        // Six bytes of three-bit indices choose the two endpoints in a checkerboard.
        ((uint64_t *)row)[x] = 0x0412080412080000ull | (second << 8) | first;
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    (void)view;
    UINT red = ((v / 4) * 4 + u / 4) * 31;
    if ((u ^ v) & 1)
        red = 255 - red;
    return pixel == (0xff000000 | red);
}
