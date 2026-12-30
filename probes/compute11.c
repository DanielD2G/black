#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

enum { HALF_VOLUME = 2 };

static ID3D11Resource *texture(ID3D11Device *dev, int volume, int stage, UINT levels) {
    UINT usage = stage ? D3D11_USAGE_STAGING : D3D11_USAGE_DEFAULT;
    UINT access = stage ? D3D11_CPU_ACCESS_READ : 0;
    UINT bind = stage ? 0 : D3D11_BIND_UNORDERED_ACCESS;
    if (volume) {
        D3D11_TEXTURE3D_DESC desc = {32, 32, 16, levels, DXGI_FORMAT_R8G8B8A8_UNORM, usage, bind, access, 0};
        if (volume == HALF_VOLUME) {
            desc.Format = stage ? DXGI_FORMAT_R16G16B16A16_FLOAT : DXGI_FORMAT_R16G16B16A16_TYPELESS;
            if (!stage)
                desc.BindFlags |= D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        }
        ID3D11Texture3D *t;
        if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, NULL, &t)))
            return NULL;
        return (ID3D11Resource *)t;
    }
    D3D11_TEXTURE2D_DESC desc = {32, 32, levels, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, usage, bind, access, 0};
    ID3D11Texture2D *t;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t)))
        return NULL;
    return (ID3D11Resource *)t;
}

static UINT run(ID3D11Device *dev, ID3D11DeviceContext *ctx, int volume) {
    ID3D11Resource *out = texture(dev, volume, 0, 2);
    ID3D11Resource *stage = texture(dev, volume, 1, 2);
    ID3D11ComputeShader *cs;
    if (!out || !stage || FAILED(ID3D11Device_CreateComputeShader(
            dev, volume ? volume_cs : tile_cs, volume ? sizeof(volume_cs) : sizeof(tile_cs), NULL, &cs)))
        return 1;
    if (volume == HALF_VOLUME) {
        D3D11_RENDER_TARGET_VIEW_DESC d = {.Format = DXGI_FORMAT_R16G16B16A16_FLOAT,
                                           .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE3D};
        ID3D11RenderTargetView *rtv;
        d.Texture3D.WSize = 17;
        if (ID3D11Device_CreateRenderTargetView(dev, out, &d, &rtv) != E_INVALIDARG || rtv)
            return 6;
        d.Texture3D.WSize = ~0u;
        if (FAILED(ID3D11Device_CreateRenderTargetView(dev, out, &d, &rtv)))
            return 7;
        ID3D11RenderTargetView_GetDesc(rtv, &d);
        if (d.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE3D || d.Format != DXGI_FORMAT_R16G16B16A16_FLOAT ||
            d.Texture3D.MipSlice || d.Texture3D.FirstWSlice || d.Texture3D.WSize != 16)
            return 8;
        ID3D11RenderTargetView_Release(rtv);
        d.Texture3D.FirstWSlice = 15;
        d.Texture3D.WSize = 1;
        if (FAILED(ID3D11Device_CreateRenderTargetView(dev, out, &d, &rtv)))
            return 9;
        d.Texture3D.FirstWSlice = 0;
        ID3D11RenderTargetView_GetDesc(rtv, &d);
        if (d.Texture3D.FirstWSlice != 15 || d.Texture3D.WSize != 1)
            return 10;
        ID3D11RenderTargetView_Release(rtv);
    }
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11ComputeShader_Release(cs);
    for (UINT i = 0; i < 2; ++i) {
        D3D11_UNORDERED_ACCESS_VIEW_DESC desc = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM};
        if (volume == HALF_VOLUME)
            desc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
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
    // With the output detached, stores must leave the previous volume intact.
    ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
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
                    if (volume == HALF_VOLUME) {
                        const uint16_t *texel = (const uint16_t *)row + 4 * x;
                        for (UINT lane = 0; lane < 4; ++lane) {
                            UINT one = x < 16 && ((color >> (8 * lane)) & 255);
                            if (texel[lane] != (one ? 0x3c00 : 0)) return 6 + i;
                        }
                    } else if (((const UINT *)row)[x] != (x < 16 ? color : 0))
                        return 4 + i;
                }
            }
        }
        ID3D11DeviceContext_Unmap(ctx, stage, i);
    }
    ID3D11Resource_Release(stage);
    return 0;
}

// A shader reads zeros from a texture that nobody wrote.
static UINT unwritten(ID3D11Device *dev, ID3D11DeviceContext *ctx, const void *code, SIZE_T bytes, UINT slot) {
    D3D11_TEXTURE2D_DESC desc = {32, 32, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, D3D11_USAGE_DEFAULT,
                                 D3D11_BIND_SHADER_RESOURCE, 0, 0};
    static const float scale[] = {1 / 32.f, 1 / 32.f, 0, 0};
    D3D11_BUFFER_DESC size = {sizeof(scale), D3D11_USAGE_IMMUTABLE, D3D11_BIND_CONSTANT_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA initial = {scale, 0, 0};
    ID3D11Buffer *constants, *no_constants = NULL;
    ID3D11Texture2D *in;
    ID3D11Resource *out = texture(dev, 0, 0, 1), *stage = texture(dev, 0, 1, 1);
    ID3D11ShaderResourceView *source, *no_source = NULL;
    ID3D11UnorderedAccessView *view, *no_view = NULL;
    ID3D11ComputeShader *fill, *copy;
    D3D11_UNORDERED_ACCESS_VIEW_DESC first = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                              .ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2D};
    if (!out || !stage || FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &in)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)in, NULL, &source)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, out, &first, &view)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, tile_cs, sizeof(tile_cs), NULL, &fill)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, code, bytes, NULL, &copy)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &size, &initial, &constants)))
        return 1;
    ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &constants);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &view, NULL);
    ID3D11DeviceContext_CSSetShader(ctx, fill, NULL, 0);
    ID3D11DeviceContext_Dispatch(ctx, 4, 4, 1);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &no_view, NULL);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, slot, 1, &view, NULL);
    ID3D11DeviceContext_CSSetShader(ctx, copy, NULL, 0);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &source);
    ID3D11DeviceContext_Dispatch(ctx, 2, 4, 1);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &no_source);
    ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &no_constants);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, slot, 1, &no_view, NULL);
    ID3D11DeviceContext_CSSetShader(ctx, NULL, NULL, 0);
    ID3D11DeviceContext_CopyResource(ctx, stage, out);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, stage, 0, D3D11_MAP_READ, 0, &map)))
        return 2;
    // The second shader wrote the left half only.
    for (UINT y = 0; y < 32; ++y)
        for (UINT x = 0; x < 32; ++x)
            if ((((const UINT *)((const BYTE *)map.pData + y * map.RowPitch))[x] == 0) != (x < 16))
                return 3;
    ID3D11DeviceContext_Unmap(ctx, stage, 0);
    ID3D11Buffer_Release(constants);
    ID3D11ComputeShader_Release(copy);
    ID3D11ComputeShader_Release(fill);
    ID3D11UnorderedAccessView_Release(view);
    ID3D11ShaderResourceView_Release(source);
    ID3D11Texture2D_Release(in);
    ID3D11Resource_Release(out);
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
    UINT support = 0;
    if (SUCCEEDED(ID3D11Device_CheckFormatSupport(dev, DXGI_FORMAT_R16G16B16A16_FLOAT, &support)) &&
        (support & D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW)) {
        UINT half = run(dev, ctx, HALF_VOLUME);
        if (half) return 48 + half;
    }
    UINT error = unwritten(dev, ctx, filter_cs, sizeof(filter_cs), 0);
    if (error)
        return error + 32;
    error = unwritten(dev, ctx, unorm_cs, sizeof(unorm_cs), 0);
    if (error)
        return error + 64;
    error = unwritten(dev, ctx, high_cs, sizeof(high_cs), 63);
    if (error)
        return error + 80;
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x4d00;
}
