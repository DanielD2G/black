#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

static ID3D11Resource *texture(ID3D11Device *dev, int volume, int stage) {
    UINT usage = stage ? D3D11_USAGE_STAGING : D3D11_USAGE_DEFAULT;
    UINT access = stage ? D3D11_CPU_ACCESS_READ : 0;
    UINT bind = stage ? 0 : D3D11_BIND_UNORDERED_ACCESS;
    if (volume) {
        D3D11_TEXTURE3D_DESC desc = {32, 32, 16, 2, DXGI_FORMAT_R8G8B8A8_UNORM, usage, bind, access, 0};
        ID3D11Texture3D *t;
        if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, NULL, &t)))
            return NULL;
        return (ID3D11Resource *)t;
    }
    D3D11_TEXTURE2D_DESC desc = {32, 32, 2, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, usage, bind, access, 0};
    ID3D11Texture2D *t;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t)))
        return NULL;
    return (ID3D11Resource *)t;
}

static UINT run(ID3D11Device *dev, ID3D11DeviceContext *ctx, int volume) {
    ID3D11Resource *out = texture(dev, volume, 0);
    ID3D11Resource *stage = texture(dev, volume, 1);
    ID3D11ComputeShader *cs;
    if (!out || !stage || FAILED(ID3D11Device_CreateComputeShader(
            dev, volume ? volume_cs : tile_cs, volume ? sizeof(volume_cs) : sizeof(tile_cs), NULL, &cs)))
        return 1;
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11ComputeShader_Release(cs);
    for (UINT i = 0; i < 2; ++i) {
        D3D11_UNORDERED_ACCESS_VIEW_DESC desc = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM};
        desc.ViewDimension = volume ? D3D11_UAV_DIMENSION_TEXTURE3D : D3D11_UAV_DIMENSION_TEXTURE2D;
        if (volume) {
            desc.Texture3D.MipSlice = i;
            desc.Texture3D.WSize = 16 >> i;
        } else {
            desc.Texture2D.MipSlice = i;
        }
        ID3D11UnorderedAccessView *view;
        if (FAILED(ID3D11Device_CreateUnorderedAccessView(dev, out, &desc, &view)))
            return 2;
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &view, NULL);
        ID3D11UnorderedAccessView_Release(view);
        UINT side = volume ? 4 : 2;
        for (UINT j = 0; j < 3; ++j)
            ID3D11DeviceContext_Dispatch(ctx, side, 2 * side >> i, volume ? (4 >> i) : 1);
    }
    ID3D11UnorderedAccessView *empty = NULL;
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &empty, NULL);
    ID3D11DeviceContext_CSSetShader(ctx, NULL, NULL, 0);
    ID3D11DeviceContext_CopyResource(ctx, stage, out);
    ID3D11Resource_Release(out);
    for (UINT i = 0; i < 2; ++i) {
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, stage, i, D3D11_MAP_READ, 0, &map)))
            return 3;
        UINT n = 32 >> i, depth = volume ? 16 >> i : 1;
        for (UINT z = 0; z < depth; ++z) {
            for (UINT y = 0; y < n; ++y) {
                const BYTE *row = (const BYTE *)map.pData + z * map.DepthPitch + y * map.RowPitch;
                for (UINT x = 0; x < n; ++x) {
                    UINT color = 0xff000000 | ((x & 1) ? 0 : 255) | ((x & 2) ? 0xff00 : 0)
                                 | (((volume ? z : y) & 1) ? 0xff0000 : 0);
                    if (((const UINT *)row)[x] != (x < 16 ? color : 0))
                        return 4 + i;
                }
            }
        }
        ID3D11DeviceContext_Unmap(ctx, stage, i);
    }
    ID3D11Resource_Release(stage);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 0;
    for (int volume = 0; volume <= 1; ++volume) {
        UINT error = run(dev, ctx, volume);
        if (error)
            return error + volume * 16;
    }
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x4d00;
}
