#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

#define RES(t) ((ID3D11Resource *)(t))
enum { SIDE = 8192, LEVELS = 14 };

// A padded 256 MiB level needs four transfers. Read the two rows of
// compressed blocks that straddle each split, away from the left edge.
static UINT atlas(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    enum { PITCH = 65536 + 32, STRIP = 1024 };
    BYTE *pixels = VirtualAlloc(NULL, 4 * STRIP * PITCH, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!pixels) return 50;
    for (UINT i = 1; i < 4; ++i) {
        pixels[(i * STRIP - 1) * PITCH + 16] = 41 + i;
        pixels[i * STRIP * PITCH + 16] = 73 + i;
    }
    D3D11_TEXTURE2D_DESC desc = {.Width = 16384, .Height = 16384, .MipLevels = 15, .ArraySize = 1,
        .Format = DXGI_FORMAT_BC3_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *image, *read;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &image))) return 51;
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(image), 0, NULL, pixels, PITCH, 0);
    desc.Width = 4;
    desc.Height = 8;
    desc.MipLevels = 1;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &read))) return 52;
    for (UINT i = 1; i < 4; ++i) {
        UINT split = i * STRIP * 4;
        D3D11_BOX box = {4, split - 4, 0, 8, split + 4, 1};
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(read), 0, 0, 0, 0, RES(image), 0, &box);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(read), 0, D3D11_MAP_READ, 0, &map))) return 53;
        const BYTE *data = map.pData;
        if (!data || data[0] != 41 + i || data[map.RowPitch] != 73 + i) return 54;
        ID3D11DeviceContext_Unmap(ctx, RES(read), 0);
    }
    ID3D11Texture2D_Release(read);
    ID3D11Texture2D_Release(image);
    VirtualFree(pixels, 0, MEM_RELEASE);
    return 0;
}

// The first BC3 level fills the upload buffer by itself. Check both sides
// of the split and the three final levels, each just one compressed block.
uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = LEVELS,
        .ArraySize = 1, .Format = DXGI_FORMAT_BC3_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *src, *dst, *stage;
    D3D11_SUBRESOURCE_DATA initial[LEVELS];
    BYTE *data = VirtualAlloc(NULL, 90u << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!data) return 2;
    BYTE *p = data;
    for (UINT i = 0; i < LEVELS; ++i) {
        UINT blocks = ((SIDE >> i) + 3) / 4;
        initial[i] = (D3D11_SUBRESOURCE_DATA){.pSysMem = p, .SysMemPitch = blocks * 16};
        *p = 1 + i;
        p += blocks * blocks * 16;
        p[-1] = 99 + i;
    }
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, initial, &src))) return 3;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &dst))) return 4;
    ID3D11ShaderResourceView *view;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)src, NULL, &view))) return 5;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage))) return 6;
    ID3D11DeviceContext_CopyResource(ctx, RES(dst), RES(src));
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(dst));
    for (UINT i = 0; i < LEVELS; ++i) {
        D3D11_MAPPED_SUBRESOURCE map;
        UINT blocks = ((SIDE >> i) + 3) / 4;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), i, D3D11_MAP_READ, 0, &map))) return 10 + i;
        const BYTE *row = map.pData;
        if (!row || map.RowPitch < blocks * 16 || *row != 1 + i ||
            row[(blocks - 1) * map.RowPitch + blocks * 16 - 1] != 99 + i) return 30 + i;
        ID3D11DeviceContext_Unmap(ctx, RES(stage), i);
    }
    ID3D11ShaderResourceView_Release(view);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(dst);
    ID3D11Texture2D_Release(src);
    UINT error = atlas(dev, ctx);
    if (error) return error;
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    VirtualFree(data, 0, MEM_RELEASE);
    return 0xd1100000u | LEVELS;
}
