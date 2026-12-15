#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

enum { WIDTH = 13, HEIGHT = 7, LEVELS = 4, PITCH = WIDTH * 16 + 3 };
static BYTE pixels[LEVELS][HEIGHT][PITCH];
static BYTE patch[2][PITCH];
static const struct {
    DXGI_FORMAT format;
    unsigned bytes;
    int required;
} formats[] = {
    {DXGI_FORMAT_R8_UNORM, 1, 1}, {DXGI_FORMAT_R8_SNORM, 1, 0},
    {DXGI_FORMAT_R8G8_UNORM, 2, 1}, {DXGI_FORMAT_R8G8_SNORM, 2, 0},
    {DXGI_FORMAT_R16_FLOAT, 2, 1}, {DXGI_FORMAT_R16_UNORM, 2, 0}, {DXGI_FORMAT_R16_SNORM, 2, 0},
    {DXGI_FORMAT_R16G16_FLOAT, 4, 1}, {DXGI_FORMAT_R16G16_UNORM, 4, 0}, {DXGI_FORMAT_R16G16_SNORM, 4, 0},
    {DXGI_FORMAT_R8G8B8A8_SNORM, 4, 0}, {DXGI_FORMAT_R32_FLOAT, 4, 0},
    {DXGI_FORMAT_R16G16B16A16_FLOAT, 8, 1}, {DXGI_FORMAT_R16G16B16A16_UNORM, 8, 0},
    {DXGI_FORMAT_R16G16B16A16_SNORM, 8, 0}, {DXGI_FORMAT_R32G32_FLOAT, 8, 0},
    {DXGI_FORMAT_R32G32B32A32_FLOAT, 16, 0},
};

static unsigned test(ID3D11Device *dev, ID3D11DeviceContext *ctx, unsigned i) {
    D3D11_TEXTURE2D_DESC desc = {
        .Width = WIDTH, .Height = HEIGHT, .MipLevels = LEVELS, .ArraySize = 1,
        .Format = formats[i].format, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    UINT support;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, desc.Format, &support)))
        return 1;
    if (!(support & D3D11_FORMAT_SUPPORT_SHADER_SAMPLE))
        return formats[i].required ? 2 : 0;
    if (!(support & D3D11_FORMAT_SUPPORT_TEXTURE2D) || !(support & D3D11_FORMAT_SUPPORT_TEXTURECUBE))
        return 3;
    D3D11_SUBRESOURCE_DATA data[LEVELS];
    for (unsigned j = 0; j < LEVELS; ++j)
        data[j] = (D3D11_SUBRESOURCE_DATA){.pSysMem = pixels[j], .SysMemPitch = PITCH};
    ID3D11Texture2D *src, *dst, *stage;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, data, &src)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &dst)))
        return 4;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 5;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)dst, (ID3D11Resource *)src);
    D3D11_BOX box = {1, 1, 0, 4, 3, 1};
    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)dst, 0, &box, patch, PITCH, 0);
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)stage, (ID3D11Resource *)dst);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, (ID3D11Resource *)stage, 0, 5, 2, 0,
                                              (ID3D11Resource *)src, 0, &box);
    const unsigned b = formats[i].bytes;
    for (unsigned j = 0; j < LEVELS; ++j) {
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, j, D3D11_MAP_READ, 0, &map)))
            return 6;
        unsigned rows = HEIGHT >> j;
        for (unsigned y = 0; y < (rows ? rows : 1); ++y) {
            const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
            for (unsigned x = 0; x < (WIDTH >> j) * b; ++x) {
                BYTE expected = pixels[j][y][x];
                if (j == 0 && y >= 1 && y < 3 && x >= b && x < 4 * b)
                    expected = patch[y - 1][x - b];
                if (j == 0 && y >= 2 && y < 4 && x >= 5 * b && x < 8 * b)
                    expected = pixels[0][y - 1][x - 4 * b];
                if (row[x] != expected)
                    return 7 + j;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, j);
    }
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(src);
    ID3D11Texture2D_Release(dst);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    for (unsigned i = 0; i < sizeof(pixels); ++i)
        ((BYTE *)pixels)[i] = i * 37u + (i >> 5);
    for (unsigned i = 0; i < sizeof(patch); ++i)
        ((BYTE *)patch)[i] = 171u - i;
    for (unsigned i = 0; i < sizeof(formats) / sizeof(formats[0]); ++i) {
        unsigned err = test(dev, ctx, i);
        if (err)
            return 100 * formats[i].format + err;
    }
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x464d5431;
}
