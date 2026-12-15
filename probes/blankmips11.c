#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

#define RES(t) ((ID3D11Resource *)(t))
#ifdef BLACK_BC1
typedef uint64_t Block;
enum { DIM = 4 };
static const DXGI_FORMAT format = DXGI_FORMAT_BC1_UNORM;
static const Block fill = 0x5ca170017faabbccull, tag = 0x8ee1c777ff730000ull;
#else
typedef uint32_t Block;
enum { DIM = 1 };
static const DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
static const Block fill = 0x7faabbcc, tag = 0xff730000u;
#endif
enum { SIDE = 16, LEVELS = 5, WRITTEN = 2, WIDTH = SIDE >> WRITTEN };
static Block sentinel[SIDE][SIDE];
static Block pattern[WIDTH][WIDTH];

static uint64_t verify(ID3D11DeviceContext *ctx, ID3D11Texture2D *stage, UINT level, BOOL patched) {
    D3D11_MAPPED_SUBRESOURCE map;
    UINT side = SIDE >> level;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), level, D3D11_MAP_READ, 0, &map)) ||
        !map.pData || map.RowPitch < side * sizeof(Block))
        return 10 + level;
    uint64_t error = 0;
    for (UINT y = 0; y < side && !error; ++y) {
        const Block *row = (const Block *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < side; ++x) {
            BOOL cleared = patched && x >= 1 && x < 3 && y >= 1 && y < 3;
            Block expected = level == WRITTEN && !cleared ? pattern[y][x] : 0;
            if (row[x] != expected) {
                error = (0xeeull << 56) | ((uint64_t)(level | (patched << 4)) << 48) |
                        ((uint64_t)y << 40) | ((uint64_t)x << 32) | (UINT)row[x];
                break;
            }
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), level);
    return error;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE * DIM, .Height = SIDE * DIM, .MipLevels = LEVELS,
        .ArraySize = 1, .Format = format, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *src, *blank, *dst, *stage;
    D3D11_SUBRESOURCE_DATA initial[LEVELS];
    // Prefill the destination so a skipped level cannot masquerade as a zero copy.
    for (UINT y = 0; y < SIDE; ++y)
        for (UINT x = 0; x < SIDE; ++x)
            sentinel[y][x] = fill;
    for (UINT i = 0; i < LEVELS; ++i)
        initial[i] = (D3D11_SUBRESOURCE_DATA){.pSysMem = sentinel, .SysMemPitch = sizeof(sentinel[0])};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &src)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &blank)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, initial, &dst)))
        return 2;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 3;
    for (UINT y = 0; y < WIDTH; ++y)
        for (UINT x = 0; x < WIDTH; ++x)
            pattern[y][x] = tag | (y << 8) | x;
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(src), WRITTEN, NULL, pattern, sizeof(pattern[0]), 0);
    ID3D11DeviceContext_CopyResource(ctx, RES(dst), RES(src));
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(dst));
    UINT checked = 0;
    for (UINT level = 0; level < LEVELS; ++level) {
        uint64_t error = verify(ctx, stage, level, FALSE);
        if (error) return error;
        checked += (SIDE >> level) * (SIDE >> level);
    }
    D3D11_BOX box = {3 * DIM, 4 * DIM, 0, 5 * DIM, 6 * DIM, 1};
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(dst), WRITTEN, DIM, DIM, 0, RES(blank), 1, &box);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(stage), WRITTEN, 0, 0, 0, RES(dst), WRITTEN, NULL);
    uint64_t error = verify(ctx, stage, WRITTEN, TRUE);
    if (error) return error;
    checked += WIDTH * WIDTH;
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(dst);
    ID3D11Texture2D_Release(blank);
    ID3D11Texture2D_Release(src);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd11c0000u | checked;
}
