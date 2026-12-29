#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { LEVELS = 6, ALLOCATION = 393216, SIDE = 512, BYTES = 351040 };
static const D3D12_RESOURCE_DESC volume = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
    .DepthOrArraySize = 1, .MipLevels = LEVELS, .Format = DXGI_FORMAT_BC7_TYPELESS,
    .SampleDesc = {1, 0}};
enum { VIEW = DXGI_FORMAT_BC7_UNORM, SRGB = DXGI_FORMAT_BC7_UNORM_SRGB };

static uint32_t pattern(UINT row, UINT x) {
    return 0xbc700000u ^ (row * 0x9e3779b9u) ^ x;
}

#include "transfer12.h"
