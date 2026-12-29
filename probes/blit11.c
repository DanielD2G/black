#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

enum { SIDE = 256, COPIES = 64 };
static uint32_t pattern[SIDE][SIDE];

static void copy(ID3D11DeviceContext *ctx, ID3D11Texture2D *dst, ID3D11Texture2D *src) {
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)dst, (ID3D11Resource *)src);
}

static int readback(ID3D11DeviceContext *ctx, ID3D11Texture2D *stage, ID3D11Texture2D *src,
                    D3D11_MAPPED_SUBRESOURCE *map) {
    copy(ctx, stage, src);
    return SUCCEEDED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ, 0, map));
}

uint64_t entry(void) {
    ID3D11Device *device;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &device, NULL, &ctx)))
        return 1;
    for (unsigned y = 0; y < SIDE; ++y)
        for (unsigned x = 0; x < SIDE; ++x)
            pattern[y][x] = 0xff001200u | (y << 16) | x;
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = pattern, .SysMemPitch = sizeof(pattern[0])};
    D3D11_TEXTURE2D_DESC desc = {
        .Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *tex[3], *stage;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, &data, &tex[0])) ||
        FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &tex[1])) ||
        FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &tex[2])))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &stage)))
        return 3;
    D3D11_MAPPED_SUBRESOURCE map;
    if (!readback(ctx, stage, tex[0], &map))
        return 4;
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, 0);
    LARGE_INTEGER start, stop;
    QueryPerformanceCounter(&start);
    for (unsigned i = 0; i < COPIES; ++i) {
        ID3D11Texture2D *src = tex[i % 3], *dst = tex[(i + 1) % 3];
#ifdef BLACK_STAGED
        copy(ctx, stage, src);
        copy(ctx, dst, stage);
#else
        copy(ctx, dst, src);
#endif
    }
    if (!readback(ctx, stage, tex[COPIES % 3], &map))
        return 5;
    QueryPerformanceCounter(&stop);
    for (unsigned y = 0; y < SIDE; ++y) {
        const uint32_t *row = (const uint32_t *)((const BYTE *)map.pData + y * map.RowPitch);
        for (unsigned x = 0; x < SIDE; ++x)
            if (row[x] != pattern[y][x])
                return 6;
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, 0);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(tex[2]);
    ID3D11Texture2D_Release(tex[1]);
    ID3D11Texture2D_Release(tex[0]);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(device);
    return (0xb117ull << 48) | (stop.QuadPart - start.QuadPart);
}
