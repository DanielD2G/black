#define INITGUID
#define COBJMACROS
#include <stdint.h>
#include <d3d11.h>

#define RES(texture) ((ID3D11Resource *)(texture))
#define MAP(texture, level, mode, out) ID3D11DeviceContext_Map(ctx, RES(texture), level, mode, 0, out)
#define UNMAP(texture, level) ID3D11DeviceContext_Unmap(ctx, RES(texture), level)
#define COPY(dst, src) ID3D11DeviceContext_CopyResource(ctx, RES(dst), RES(src))

static uint32_t *row(const D3D11_MAPPED_SUBRESOURCE *m, unsigned y) {
    return (uint32_t *)((uint8_t *)m->pData + m->RowPitch * y);
}

static const D3D11_BOX region = {7, 11, 0, 19, 20, 1};
static const uint32_t seed[2][5] = {{1, 2, 3, 0, 0}, {4, 5, 6, 0, 0}};
static const D3D11_SUBRESOURCE_DATA source = {seed, sizeof(seed[0]), 0};

// An odd first level leaves a gap before the second. Include row padding
// in the initial data and read the last mip before synchronizing level 0.
static int initialized_chain(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    static uint32_t data[3][65][69];
    D3D11_SUBRESOURCE_DATA initial[3];
    D3D11_TEXTURE2D_DESC d = {.Width = 65, .Height = 65, .MipLevels = 3, .ArraySize = 1,
                              .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
                              .Usage = D3D11_USAGE_STAGING,
                              .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE | D3D11_CPU_ACCESS_READ};
    for (unsigned i = 0; i < 3; ++i) {
        initial[i] = (D3D11_SUBRESOURCE_DATA){data[i], sizeof(data[i][0]), 0};
        for (unsigned y = 0; y < (65u >> i); ++y)
            for (unsigned x = 0; x < (65u >> i); ++x)
                data[i][y][x] = 0x55000000u | (i << 16) | (y << 8) | x;
    }
    ID3D11Texture2D *stage = NULL, *image;
    initial[2].SysMemPitch = 60;
    if (ID3D11Device_CreateTexture2D(dev, &d, initial, &stage) != E_INVALIDARG || stage)
        return 28;
    initial[2].SysMemPitch = sizeof(data[2][0]);
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, initial, &stage)))
        return 29;
    d.Usage = D3D11_USAGE_DEFAULT;
    d.CPUAccessFlags = 0;
    d.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &image)))
        return 30;
    COPY(image, stage);
    COPY(stage, image);
    COPY(image, stage);
    COPY(stage, image);
    for (int i = 2; i >= 0; --i) {
        D3D11_MAPPED_SUBRESOURCE m;
        if (FAILED(MAP(stage, i, D3D11_MAP_READ, &m)))
            return 31;
        for (unsigned y = 0; y < (65u >> i); ++y)
            for (unsigned x = 0; x < (65u >> i); ++x)
                if (row(&m, y)[x] != data[i][y][x])
                    return 32;
        UNMAP(stage, i);
    }
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(image);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *write, *read, *sample, *chain, *mips, *init;
    D3D11_TEXTURE2D_DESC d = {.Width = 64,
                              .Height = 64,
                              .MipLevels = 1,
                              .ArraySize = 1,
                              .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                              .SampleDesc = {1, 0},
                              .Usage = D3D11_USAGE_STAGING,
                              .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &write)))
        return 2;
    D3D11_TEXTURE2D_DESC desc;
    ID3D11Texture2D_GetDesc(write, &desc);
    if (desc.Width != 64 || desc.Height != 64 || desc.Usage != 3 || desc.BindFlags ||
        desc.CPUAccessFlags != D3D11_CPU_ACCESS_WRITE || desc.Format != d.Format)
        return 3;
    ID3D11Resource *res;
    if (FAILED(ID3D11Texture2D_QueryInterface(write, &IID_ID3D11Resource, (void **)&res)) ||
        res != RES(write) || ID3D11Resource_Release(res) != 1)
        return 4;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &read)))
        return 5;
    d.CPUAccessFlags |= D3D11_CPU_ACCESS_WRITE;
    d.MipLevels = 0;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &chain)))
        return 6;
    ID3D11Texture2D_GetDesc(chain, &desc);
    if (desc.MipLevels != 7)
        return 7;
    d.Usage = D3D11_USAGE_DEFAULT;
    d.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    d.Format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    d.CPUAccessFlags = 0;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &mips)))
        return 8;
    d.MipLevels = 1;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &sample)))
        return 9;
    D3D11_MAPPED_SUBRESOURCE a, b;
    if (MAP(write, 0, D3D11_MAP_READ, &a) != E_INVALIDARG ||
        MAP(read, 0, D3D11_MAP_WRITE, &a) != E_INVALIDARG ||
        MAP(chain, 7, D3D11_MAP_READ, &a) != E_INVALIDARG ||
        FAILED(MAP(write, 0, D3D11_MAP_WRITE, &a)) ||
        MAP(write, 0, D3D11_MAP_WRITE, &b) != E_INVALIDARG || a.RowPitch < 256 ||
        a.DepthPitch < 64 * a.RowPitch)
        return 10;
    for (unsigned y = 0; y < 64; y++)
        for (unsigned x = 0; x < 64; x++)
            row(&a, y)[x] = 0xff000000u | (y << 8) | x;
    UNMAP(write, 0);
    COPY(sample, write);
    COPY(read, sample);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(sample), 0, 25, 38, 0, RES(write), 0, &region);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(chain), 0, 0, 0, 0, RES(sample), 0, NULL);
    ID3D11DeviceContext_Flush(ctx);
    if (FAILED(MAP(write, 0, D3D11_MAP_WRITE, &a)))
        return 11;
    row(&a, 11)[7] = 0;
    UNMAP(write, 0);
    HRESULT ready =
        ID3D11DeviceContext_Map(ctx, RES(read), 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &a);
    if (ready == DXGI_ERROR_WAS_STILL_DRAWING)
        ready = MAP(read, 0, D3D11_MAP_READ, &a);
    if (FAILED(ready) || FAILED(MAP(chain, 0, D3D11_MAP_READ_WRITE, &b)))
        return 12;
    for (unsigned y = 0; y < 64; y++)
        for (unsigned x = 0; x < 64; x++) {
            uint32_t pixel = 0xff000000u | (y << 8) | x;
            if (row(&a, y)[x] != pixel)
                return 13;
            if (x >= 25 && x < 37 && y >= 38 && y < 47)
                pixel = 0xff000000u | ((y - 27) << 8) | (x - 18);
            if (row(&b, y)[x] != pixel)
                return 14;
        }
    UNMAP(read, 0);
    // CPU copies and a later partial GPU write must agree on the same
    // staging bytes even if the first full transfer replaced its backing.
    COPY(read, write);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(read), 0, 25, 38, 0, RES(sample), 0, &region);
    if (FAILED(MAP(read, 0, D3D11_MAP_READ, &a)))
        return 24;
    for (unsigned y = 0; y < 64; ++y)
        for (unsigned x = 0; x < 64; ++x) {
            uint32_t pixel = (x == 7 && y == 11) ? 0 : (0xff000000u | (y << 8) | x);
            if (x >= 25 && x < 37 && y >= 38 && y < 47)
                pixel = 0xff000000u | ((y - 27) << 8) | (x - 18);
            if (row(&a, y)[x] != pixel)
                return 25;
        }
    UNMAP(read, 0);
    for (unsigned level = 1; level < 7; level++) {
        if (FAILED(MAP(chain, level, D3D11_MAP_WRITE, &a)) || a.pData == b.pData)
            return 15;
        for (unsigned y = 0; y < (64u >> level); y++)
            for (unsigned x = 0; x < (64u >> level); x++)
                row(&a, y)[x] = 0x12340000u | level;
        UNMAP(chain, level);
    }
    UNMAP(chain, 0);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(mips), 2, 0, 0, 0, RES(chain), 2, NULL);
    COPY(mips, chain);
    for (unsigned level = 0; level < 7; level++) {
        if (FAILED(MAP(chain, level, D3D11_MAP_WRITE, &a)))
            return 16;
        row(&a, 0)[0] = 0;
        UNMAP(chain, level);
    }
    COPY(chain, mips);
    for (unsigned level = 0; level < 7; level++) {
        if (FAILED(MAP(chain, level, D3D11_MAP_READ, &a)))
            return 17;
        if (row(&a, 0)[0] != (level ? 0x12340000u | level : 0xff000000u))
            return 18;
        UNMAP(chain, level);
    }
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(chain), 2, 1, 2, 0, RES(sample), 0, &region);
    if (FAILED(MAP(chain, 2, D3D11_MAP_READ, &a)) || row(&a, 0)[0] != 0x12340002 ||
        row(&a, 2)[1] != 0xff000b07u || row(&a, 10)[12] != 0xff001312u)
        return 19;
    UNMAP(chain, 2);
    d.Width = 3;
    d.Height = 2;
    d.BindFlags = 0;
    d.Usage = D3D11_USAGE_STAGING;
    d.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE | D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, &source, &init)))
        return 20;
    for (unsigned i = 0; i < 512; i++) {
        ID3D11Texture2D *other;
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &d, NULL, &other)))
            return 21;
        COPY(other, init);
        if (FAILED(MAP(other, 0, D3D11_MAP_READ_WRITE, &a)) || row(&a, 1)[2] != 6)
            return 22;
        row(&a, 1)[2] = 7;
        UNMAP(other, 0);
        if (ID3D11Texture2D_Release(other) != 0)
            return 23;
    }
    // Pending GPU data must survive a staging round trip without Map,
    // including reuse of the original staging destination before Flush.
    COPY(sample, write);
    COPY(read, sample);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(sample), 0, 25, 38, 0, RES(read), 0, &region);
    COPY(read, sample);
    COPY(sample, read);
    COPY(read, sample);
    if (FAILED(MAP(read, 0, D3D11_MAP_READ, &a)))
        return 26;
    for (unsigned y = 0; y < 64; ++y)
        for (unsigned x = 0; x < 64; ++x) {
            uint32_t u = x, v = y;
            if (x >= 25 && x < 37 && y >= 38 && y < 47) {
                u -= 18;
                v -= 27;
            }
            uint32_t pixel = (u == 7 && v == 11) ? 0 : (0xff000000u | (v << 8) | u);
            if (row(&a, y)[x] != pixel)
                return 27;
        }
    UNMAP(read, 0);
    COPY(read, sample);
    ID3D11Texture2D_Release(init);
    ID3D11Texture2D_Release(read);
    ID3D11Texture2D_Release(write);
    ID3D11Texture2D_Release(chain);
    ID3D11Texture2D_Release(sample);
    ID3D11Texture2D_Release(mips);
    int rc = initialized_chain(dev, ctx);
    if (rc)
        return rc;
    ID3D11DeviceContext_Flush(ctx);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x53544731;
}
