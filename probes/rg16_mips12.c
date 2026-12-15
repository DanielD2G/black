#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { LEVELS = 7, ALLOCATION = 65536, SIDE = 64, BYTES = 126 * 256 + 4 };
static const D3D12_RESOURCE_DESC volume = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
    .DepthOrArraySize = 1, .MipLevels = LEVELS, .Format = DXGI_FORMAT_R16G16_UNORM,
    .SampleDesc = {1, 0}};
enum { VIEW = DXGI_FORMAT_R16G16_UNORM, SRGB = VIEW };

static uint32_t pattern(UINT row, UINT x) {
    return 0x16ab0000u ^ (row * 0x9e3779b9u) ^ x;
}

#include "transfer12.h"
