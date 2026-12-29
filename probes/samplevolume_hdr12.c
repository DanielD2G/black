#include "pipeline12.h"

#define BLACK_SAMPLE_VOLUME
enum { ROWS = 8, ROW_BYTES = 16 * 4 };
static const UINT tag = 0x3d150000;
#ifdef BLACK_VOLUME_RG16
#define VOLUME_FORMAT DXGI_FORMAT_R16G16_FLOAT
#else
#define VOLUME_FORMAT DXGI_FORMAT_R11G11B10_FLOAT
#endif
static const DXGI_FORMAT source_format = VOLUME_FORMAT;
static const DXGI_FORMAT formats[] = {VOLUME_FORMAT};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x)
#ifdef BLACK_VOLUME_RG16
        ((UINT *)row)[x] = (x & 1 ? 0x3c00 : 0) | (y >= H ? 0x3c000000 : 0);
#else
        ((UINT *)row)[x] = (x & 1 ? 0x3c0 : 0) | (y & 1 ? 0x3c0 << 11 : 0) | (y >= H ? 0x1e0u << 22 : 0);
#endif
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    // The pixel shader also uses U as the depth coordinate.
#ifdef BLACK_VOLUME_RG16
    (void)v;
    return !view && pixel == (0xff000000u | (u & 1 ? 255 : 0) | (u >= W / 2 ? 0xff00 : 0));
#else
    return !view && pixel == (0xff000000u | (u & 1 ? 255 : 0) | (v & 1 ? 0xff00 : 0) | (u >= W / 2 ? 0xff0000 : 0));
#endif
}
