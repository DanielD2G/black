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

static uint64_t verify(ID3D11DeviceContext *ctx, ID3D11Texture2D *stage, UINT level, UINT pass,
                       const Block expected[WIDTH][WIDTH]) {
    D3D11_MAPPED_SUBRESOURCE map;
    UINT side = SIDE >> level;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), level, D3D11_MAP_READ, 0, &map)) ||
        !map.pData || map.RowPitch < side * sizeof(Block))
        return 10 + level;
    uint64_t error = 0;
    for (UINT y = 0; y < side && !error; ++y) {
        const Block *row = (const Block *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < side; ++x) {
            if (row[x] != (level == WRITTEN ? expected[y][x] : 0)) {
                error = (0xeeull << 56) | ((uint64_t)(level | (pass << 4)) << 48) |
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
    D3D11_SUBRESOURCE_DATA initial[3 * LEVELS];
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
    D3D11_TEXTURE2D_DESC sampled = desc;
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
        uint64_t error = verify(ctx, stage, level, 0, pattern);
        if (error) return error;
        checked += (SIDE >> level) * (SIDE >> level);
    }
    D3D11_BOX box = {3 * DIM, 4 * DIM, 0, 5 * DIM, 6 * DIM, 1};
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(dst), WRITTEN, DIM, DIM, 0, RES(blank), 1, &box);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(stage), WRITTEN, 0, 0, 0, RES(dst), WRITTEN, NULL);
    for (UINT y = 1; y < 3; ++y)
        for (UINT x = 1; x < 3; ++x)
            pattern[y][x] = 0;
    uint64_t error = verify(ctx, stage, WRITTEN, 1, pattern);
    if (error) return error;
    checked += WIDTH * WIDTH;
    // Recycle the image. The first tile must leave the rest blank, the second
    // must preserve the first. Try both orders on opposite diagonals.
    for (UINT pass = 0; pass < 2; ++pass) {
        ID3D11Texture2D_Release(dst);
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, NULL, &dst)))
            return 4;
        Block tiles[WIDTH][WIDTH] = {0};
        for (UINT i = 0; i < 2; ++i) {
            UINT x = 2 * i, y = 2 * (i ^ pass);
            D3D11_BOX tile = {x * DIM, y * DIM, 0, (x + 2) * DIM, (y + 2) * DIM, 1};
            if (i == pass) {
                ID3D11DeviceContext_UpdateSubresource(ctx, RES(dst), WRITTEN, &tile, sentinel, sizeof(sentinel[0]), 0);
            } else {
                ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(dst), WRITTEN, tile.left, tile.top, 0,
                                                        RES(src), WRITTEN, &tile);
            }
            for (UINT v = y; v < y + 2; ++v)
                for (UINT u = x; u < x + 2; ++u)
                    tiles[v][u] = i == pass ? fill : tag | (v << 8) | u;
        }
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(stage), WRITTEN, 0, 0, 0, RES(dst), WRITTEN, NULL);
        error = verify(ctx, stage, WRITTEN, 2 + pass, tiles);
        if (error) return error;
        checked += WIDTH * WIDTH;
    }
    // Initial data is ordered by layer. The middle layer uses a different
    // pitch for one mip, including when each row holds compressed blocks.
    ID3D11Texture2D_Release(dst);
    sampled.ArraySize = 3;
    for (UINT i = LEVELS; i < 3 * LEVELS; ++i)
        initial[i] = initial[i % LEVELS];
    initial[LEVELS + WRITTEN] = (D3D11_SUBRESOURCE_DATA){pattern, sizeof(pattern[0]), 0};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, initial, &dst)))
        return 5;
    for (UINT layer = 0; layer < 3; ++layer) {
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(stage), WRITTEN, 0, 0, 0,
                                                RES(dst), layer * LEVELS + WRITTEN, NULL);
        Block solid[WIDTH][WIDTH];
        for (UINT y = 0; y < WIDTH; ++y)
            for (UINT x = 0; x < WIDTH; ++x)
                solid[y][x] = fill;
        error = verify(ctx, stage, WRITTEN, 4 + layer, layer == 1 ? pattern : solid);
        if (error) return error;
        checked += WIDTH * WIDTH;
    }
#ifdef BLACK_BC1
    // The last two mips occupy one block even though they have fewer than four texels per axis.
    ID3D11Texture2D *small, *copy, *read;
    sampled.Width = sampled.Height = 8;
    sampled.ArraySize = 1;
    sampled.MipLevels = 4;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, initial, &small)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, NULL, &copy))) return 6;
    sampled.BindFlags = 0;
    sampled.Usage = D3D11_USAGE_STAGING;
    sampled.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, NULL, &read))) return 7;
    D3D11_BOX block = {0, 0, 0, 4, 4, 1};
    for (UINT mip = 2; mip <= 3; ++mip) {
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(copy), mip, 0, 0, 0, RES(small), mip, &block);
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(read), mip, 0, 0, 0, RES(copy), mip, &block);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(read), mip, D3D11_MAP_READ, 0, &map)) ||
            !map.pData || *(const Block *)map.pData != fill) return 8 + mip;
        ID3D11DeviceContext_Unmap(ctx, RES(read), mip);
    }
    ID3D11Texture2D_Release(read);
    ID3D11Texture2D_Release(copy);
    ID3D11Texture2D_Release(small);

    // A BC3 tile can back a smaller sRGB mip. Round-trip both halves of
    // the block through different logical extents, including a nonzero offset.
    sampled = (D3D11_TEXTURE2D_DESC){.Width = 4, .Height = 4, .MipLevels = 1,
        .ArraySize = 1, .Format = DXGI_FORMAT_BC3_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    const Block pair[2] = {tag, fill};
    D3D11_SUBRESOURCE_DATA tile = {pair, sizeof(pair), 0};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, &tile, &small))) return 12;
    sampled.Width = sampled.Height = 8;
    sampled.MipLevels = 4;
    sampled.Format = DXGI_FORMAT_BC3_UNORM_SRGB;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, NULL, &copy))) return 13;
    sampled.BindFlags = 0;
    sampled.Usage = D3D11_USAGE_STAGING;
    sampled.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &sampled, NULL, &read))) return 14;
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(copy), 2, 0, 0, 0, RES(small), 0, &block);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(copy), 0, 4, 4, 0, RES(copy), 2, NULL);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(read), 0, 0, 0, 0, RES(copy), 0, NULL);
    D3D11_MAPPED_SUBRESOURCE mapped;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(read), 0, D3D11_MAP_READ, 0, &mapped)) ||
        !mapped.pData || mapped.RowPitch < 32) return 15;
    for (UINT y = 0; y < 2; ++y) {
        const Block *row = (const Block *)((const BYTE *)mapped.pData + y * mapped.RowPitch);
        for (UINT x = 0; x < 4; ++x)
            if (row[x] != (y && x >= 2 ? pair[x - 2] : 0)) return 16;
    }
    ID3D11DeviceContext_Unmap(ctx, RES(read), 0);
    ID3D11Texture2D_Release(read);
    ID3D11Texture2D_Release(copy);
    ID3D11Texture2D_Release(small);
#endif
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(dst);
    ID3D11Texture2D_Release(blank);
    ID3D11Texture2D_Release(src);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd11c0000u | checked;
}
