#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { LEVELS = 1, ALLOCATION = 131072, SIDE = 32, PITCH = 256, ROWS = SIDE * SIDE, BYTES = (ROWS - 1) * PITCH + SIDE * 4 };
static const D3D12_RESOURCE_DESC volume = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D, .Width = SIDE, .Height = SIDE,
    .DepthOrArraySize = SIDE, .MipLevels = 1, .Format = DXGI_FORMAT_B8G8R8A8_TYPELESS,
    .SampleDesc = {1, 0}};
enum { VIEW = DXGI_FORMAT_B8G8R8A8_UNORM, SRGB = DXGI_FORMAT_B8G8R8A8_UNORM_SRGB };

static uint32_t pattern(UINT row, UINT x) {
    return 0xff000000u | ((row / SIDE) << 16) | ((row % SIDE) << 8) | x;
}

#include "transfer12.h"
