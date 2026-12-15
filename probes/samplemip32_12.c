#include "pipeline12.h"

#define BLACK_MIP 3
#define BLACK_UAV_MIP
#ifdef BLACK_R32_TYPELESS_MIPS
enum { ROWS = 8, ROW_BYTES = 16 * 4 };
static const UINT tag = 0x3d270000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R32_TYPELESS;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R32_FLOAT};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x)
        ((float *)row)[x] = (float)((x ^ y) & 1);
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    return !view && pixel == (0xff000000u | ((u ^ v) & 1 ? 255 : 0));
}
#else
enum { ROWS = 8, ROW_BYTES = 16 * 8 };
static const UINT tag = 0x3d160000;
static const DXGI_FORMAT source_format = DXGI_FORMAT_R32G32_FLOAT;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R32G32_FLOAT};
#include "sample_format12.h"

static void encode_row(BYTE *row, UINT y) {
    for (UINT x = 0; x < W; ++x) {
        ((float *)row)[2 * x] = (float)(x & 1);
        ((float *)row)[2 * x + 1] = (float)(y & 1);
    }
}

static int matches(UINT pixel, UINT view, UINT u, UINT v) {
    return !view && pixel == (0xff000000u | (u & 1 ? 255 : 0) | (v & 1 ? 0xff00 : 0));
}
#endif
