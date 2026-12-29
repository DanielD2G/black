#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { LEVELS = 1, SIDE = 64, ALLOCATION = SIDE * SIDE * SIDE, BYTES = (SIDE * SIDE - 1) * 256 + SIDE };
static const D3D12_RESOURCE_DESC volume = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D, .Width = SIDE, .Height = SIDE,
    .DepthOrArraySize = SIDE, .MipLevels = 1, .Format = DXGI_FORMAT_R8_UNORM,
#ifdef BLACK_VOLUME_UAV
    .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
#endif
    .SampleDesc = {1, 0}};
enum { VIEW = DXGI_FORMAT_R8_UNORM, SRGB = VIEW };

static uint32_t pattern(UINT row, UINT x) {
    return (row * 0x9e3779b9u) ^ ((x + 1) * 0x3f72ba45u);
}

#include "transfer12.h"
