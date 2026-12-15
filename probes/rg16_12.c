#include "pipeline12.h"

enum { ROWS = 32, ROW_BYTES = 32 * 4 };
#ifdef BLACK_TYPED_RG16
static const UINT tag = 0x16210000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R16G16_UNORM;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R16G16_UNORM};
#else
static const UINT tag = 0x16220000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R16G16_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16G16_UNORM};
#endif
#define BLACK_SMALL_PLACED
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    static const UINT16 values[] = {0, 0x3400, 0x3800, 0x3c00};
    for (UINT x = 0; x < W; ++x) {
        UINT16 r = values[(x + 3 * y) & 3], g = values[((x >> 2) + y) & 3];
        row[x * 4] = (BYTE)r;
        row[x * 4 + 1] = (BYTE)(r >> 8);
        row[x * 4 + 2] = (BYTE)g;
        row[x * 4 + 3] = (BYTE)(g >> 8);
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    static const UINT unorm[] = {0, 52, 56, 60}, half[] = {0, 64, 128, 255};
    const UINT *values = formats[view] == DXGI_FORMAT_R16G16_UNORM ? unorm : half;
    return pixel == (0xff000000 | values[(u + 3 * v) & 3] | (values[((u >> 2) + v) & 3] << 8));
}
