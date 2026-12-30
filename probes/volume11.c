#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

#define W 33u
#define H 21u
#define D 25u
#define LEVELS 5u
#ifdef BLACK_VOLUME_R8
typedef BYTE Texel;
#define FORMAT DXGI_FORMAT_R8_UNORM
#else
typedef UINT Texel;
#define FORMAT DXGI_FORMAT_R8G8B8A8_UNORM
#endif
static Texel pixels[LEVELS][(W + 4) * (H + 1) * D];
static D3D11_SUBRESOURCE_DATA source[LEVELS];

static Texel value(UINT pass, UINT level, UINT x, UINT y, UINT z) {
#ifdef BLACK_VOLUME_R8
    return (Texel)(pass * 73 + level * 43 + x + y * 5 + z * 11);
#else
    return 0xb0000000u | (pass << 26) | (level << 21) | (z << 14) | (y << 7) | x;
#endif
}

static void fill(UINT pass) {
    for (UINT i = 0; i < LEVELS; ++i) {
        UINT w = W >> i, h = H >> i, d = D >> i;
        UINT pitch = w + (i % 2 ? 0 : 3);
        UINT slice = pitch * h + (i == 2 ? 0 : 7);
        for (UINT j = 0; j < d * slice; ++j)
            pixels[i][j] = (Texel)(0xdeadc0de ^ j);
        for (UINT z = 0; z < d; ++z)
            for (UINT y = 0; y < h; ++y)
                for (UINT x = 0; x < w; ++x)
                    pixels[i][z * slice + y * pitch + x] = value(pass, i, x, y, z);
        source[i] = (D3D11_SUBRESOURCE_DATA){pixels[i], pitch * sizeof(Texel), slice * sizeof(Texel)};
    }
}

static int verify(ID3D11DeviceContext *ctx, ID3D11Texture3D *stage, UINT pass) {
    for (UINT i = 0; i < LEVELS; ++i) {
        D3D11_MAPPED_SUBRESOURCE m;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, i, D3D11_MAP_READ, 0, &m)))
            return 0;
        if (m.RowPitch < (W >> i) * sizeof(Texel) || m.DepthPitch < (H >> i) * m.RowPitch)
            return 0;
        for (UINT z = 0; z < (D >> i); ++z) {
            for (UINT y = 0; y < (H >> i); ++y) {
                const BYTE *row = (const BYTE *)m.pData + z * m.DepthPitch + y * m.RowPitch;
                for (UINT x = 0; x < (W >> i); ++x)
                    if (((const Texel *)row)[x] != value(pass, i, x, y, z))
                        return 0;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, i);
    }
    return 1;
}

#define COPY(dst, src) ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)(dst), (ID3D11Resource *)(src))

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture3D *a, *b, *stage, *cpu;
    D3D11_TEXTURE3D_DESC desc = {W, H, D, LEVELS, FORMAT, D3D11_USAGE_DEFAULT,
                                 D3D11_BIND_SHADER_RESOURCE, 0, 0};
#ifdef BLACK_VOLUME_SRGB
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
#endif
    fill(0);
#ifdef BLACK_BAD_SLICE
    source[0].SysMemSlicePitch = (H - 1) * source[0].SysMemPitch + W * sizeof(Texel) - 1;
#endif
    if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, source, &a)) ||
        FAILED(ID3D11Device_CreateTexture3D(dev, &desc, NULL, &b)))
        return 2;
    ID3D11ShaderResourceView *view;
    D3D11_SHADER_RESOURCE_VIEW_DESC info;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)a, NULL, &view)))
        return 8;
    ID3D11ShaderResourceView_GetDesc(view, &info);
    ID3D11ShaderResourceView_Release(view);
    if (info.Format != desc.Format || info.ViewDimension != D3D11_SRV_DIMENSION_TEXTURE3D ||
        info.Texture3D.MostDetailedMip || info.Texture3D.MipLevels != LEVELS)
        return 9;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, NULL, &stage)))
        return 3;
    COPY(b, a);
    COPY(stage, b);
    if (!verify(ctx, stage, 0)) return 4;
    fill(1);
    for (UINT i = 0; i < LEVELS; ++i)
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)a, i, NULL, source[i].pSysMem,
                                             source[i].SysMemPitch, source[i].SysMemSlicePitch);
    COPY(stage, a);
    if (!verify(ctx, stage, 1)) return 5;
    fill(2);
    desc.CPUAccessFlags |= D3D11_CPU_ACCESS_WRITE;
    if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, source, &cpu)) || !verify(ctx, cpu, 2))
        return 6;
    COPY(b, cpu);
    COPY(stage, b);
    if (!verify(ctx, stage, 2)) return 7;
    ID3D11Texture3D_Release(cpu);
    ID3D11Texture3D_Release(stage);
    ID3D11Texture3D_Release(b);
    ID3D11Texture3D_Release(a);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x564f4c31;
}
