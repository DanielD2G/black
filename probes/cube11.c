#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>

static uint32_t texels[36][4][8];
static D3D11_SUBRESOURCE_DATA data[36];

static unsigned array_views(ID3D11Device *device, ID3D11Texture2D *cube, D3D11_TEXTURE2D_DESC desc) {
    ID3D11Resource *source = (ID3D11Resource *)cube;
    D3D11_SHADER_RESOURCE_VIEW_DESC view = {
        .Format = desc.Format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBEARRAY};
    unsigned last = desc.ArraySize - 6, mip = desc.MipLevels - 1;
    const D3D11_TEXCUBE_ARRAY_SRV requests[] = {
        {0, ~0u, 0, ~0u}, {mip, 1, last, 1}, {mip, ~0u, last, ~0u}, {0, 1, 0, 1}};
    for (unsigned i = 0; i < sizeof(requests) / sizeof(*requests); ++i) {
        ID3D11ShaderResourceView *srv;
        view.TextureCubeArray = requests[i];
        const D3D11_SHADER_RESOURCE_VIEW_DESC *arg = !i && last ? NULL : &view;
        if (ID3D11Device_CreateShaderResourceView(device, source, arg, NULL) != S_FALSE ||
            ID3D11Device_CreateShaderResourceView(device, source, arg, &srv) != S_OK || !srv)
            return 21;
        D3D11_SHADER_RESOURCE_VIEW_DESC actual;
        ID3D11ShaderResourceView_GetDesc(srv, &actual);
        ID3D11Resource *resource;
        ID3D11ShaderResourceView_GetResource(srv, &resource);
        if (resource != source || actual.Format != desc.Format || actual.ViewDimension != view.ViewDimension ||
            actual.TextureCubeArray.MostDetailedMip != requests[i].MostDetailedMip ||
            actual.TextureCubeArray.MipLevels != (i ? 1 : desc.MipLevels) ||
            actual.TextureCubeArray.First2DArrayFace != requests[i].First2DArrayFace ||
            actual.TextureCubeArray.NumCubes != (i ? 1 : desc.ArraySize / 6))
            return 22;
        ID3D11Resource_Release(resource);
        ID3D11ShaderResourceView_Release(srv);
    }
    const D3D11_TEXCUBE_ARRAY_SRV invalid[] = {
        {0, 1, 0, 0}, {0, 1, 1, 1}, {0, 1, last, 2}, {0, 1, 0, ~1u},
        {0, 1, desc.ArraySize, 1}, {desc.MipLevels, 1, 0, 1}};
    for (unsigned i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
        ID3D11ShaderResourceView *srv = (void *)1;
        view.TextureCubeArray = invalid[i];
        if (ID3D11Device_CreateShaderResourceView(device, source, &view, &srv) != E_INVALIDARG || srv)
            return 23;
    }
    ID3D11Texture2D *bad = (void *)1;
    desc.ArraySize++;
    if (ID3D11Device_CreateTexture2D(device, &desc, NULL, &bad) != E_INVALIDARG || bad)
        return 24;
    return 0;
}

static unsigned run(ID3D11Device *device, ID3D11DeviceContext *ctx, unsigned levels, unsigned layers) {
    unsigned side = 1u << (levels - 1);
    D3D11_TEXTURE2D_DESC desc = {
        .Width = side, .Height = side, .MipLevels = levels, .ArraySize = layers,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_SHADER_RESOURCE, .MiscFlags = D3D11_RESOURCE_MISC_TEXTURECUBE};
    for (unsigned i = 0; i < layers * levels; ++i) {
        unsigned size = side >> (i % levels);
        for (unsigned y = 0; y < size; ++y)
            for (unsigned x = 0; x < size; ++x)
                texels[i][y][x] = 0xff005500 | (i << 16) | (y << 4) | x;
        data[i].pSysMem = texels[i];
        data[i].SysMemPitch = sizeof(texels[i][0]);
    }
    ID3D11Texture2D *cube, *staging;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, data, &cube)))
        return 1;
    D3D11_TEXTURE2D_DESC got;
    ID3D11Texture2D_GetDesc(cube, &got);
    if (got.MipLevels != levels || got.ArraySize != layers || got.MiscFlags != desc.MiscFlags)
        return 2;
    unsigned result = array_views(device, cube, desc);
    if (result)
        return result;
    ID3D11ShaderResourceView *srv;
    D3D11_SHADER_RESOURCE_VIEW_DESC view = {
        .Format = desc.Format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBE,
        .TextureCube = {.MostDetailedMip = levels-1, .MipLevels = 1}};
    if (FAILED(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)cube,
                                                     levels == 1 && layers == 6 ? NULL : &view, &srv)))
        return 3;
    D3D11_SHADER_RESOURCE_VIEW_DESC actual;
    ID3D11ShaderResourceView_GetDesc(srv, &actual);
    if (actual.ViewDimension != view.ViewDimension || actual.Format != view.Format ||
        actual.TextureCube.MostDetailedMip != levels - 1 || actual.TextureCube.MipLevels != 1)
        return 4;
    ID3D11ShaderResourceView_Release(srv);
    view.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
    if (SUCCEEDED(ID3D11Device_CreateShaderResourceView(device, (ID3D11Resource *)cube, &view, &srv)))
        return 5;
#ifdef BLACK_COPY_CUBE
    ID3D11Texture2D *dest;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &dest)))
        return 20;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)dest, (ID3D11Resource *)cube);
    if (levels == 3) {
        D3D11_BOX box = {1, 1, 0, 3, 3, 1};
        ID3D11DeviceContext_CopySubresourceRegion(ctx, (ID3D11Resource *)dest, 0,
            0, 2, 0, (ID3D11Resource *)cube, levels, &box);
        for (unsigned y = 0; y < 2; ++y)
            for (unsigned x = 0; x < 2; ++x)
                texels[0][2 + y][x] = texels[levels][1 + y][1 + x];
        ID3D11DeviceContext_CopySubresourceRegion(ctx, (ID3D11Resource *)dest, levels - 1,
            0, 0, 0, (ID3D11Resource *)dest, 2 * levels - 1, NULL);
        texels[levels - 1][0][0] = texels[2 * levels - 1][0][0];
    }
    ID3D11Texture2D_Release(cube);
    cube = dest;
#endif
    desc.ArraySize = 1;
    desc.MiscFlags = desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &staging)))
        return 6;
    if (levels > 1) {
        unsigned i = (layers - 2) * levels + 1;
        texels[i][0][0] = 0xffdf0001;
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)cube, i, NULL,
                                              texels[i], data[i].SysMemPitch, 0);
    }
    for (unsigned face = 0; face < 6; ++face) {
        unsigned base = (layers - 6 + face) * levels;
        for (unsigned m = 0; m < levels; ++m)
            ID3D11DeviceContext_CopySubresourceRegion(ctx, (ID3D11Resource *)staging, m, 0, 0, 0,
                                                      (ID3D11Resource *)cube, base + m, NULL);
        for (unsigned m = 0; m < levels; ++m) {
            D3D11_MAPPED_SUBRESOURCE map;
            if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, m, D3D11_MAP_READ, 0, &map)))
                return 7;
            for (unsigned y = 0; y < side >> m; ++y) {
                const uint32_t *row = (const uint32_t *)((uint8_t *)map.pData + y * map.RowPitch);
                for (unsigned x = 0; x < side >> m; ++x)
                    if (row[x] != texels[base + m][y][x])
                        return 8 + face;
            }
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, m);
        }
    }
    ID3D11Texture2D_Release(staging);
    ID3D11Texture2D_Release(cube);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *device;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &device, NULL, &ctx)))
        return 1;
    for (unsigned i = 0; i < 4; ++i) {
        unsigned result = run(device, ctx, (i & 1) ? 3 : 1, i < 2 ? 6 : 12);
        if (result)
            return 100 * (i + 1) + result;
    }
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(device);
    return 0x43554245;
}
