#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#ifdef BLACK_ARRAY_IMPLICIT
#define shader array_ps
#else
#define shader array_lod
#endif

static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0},   {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0},
};
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
};
enum { DEFAULT = 1, CUBE = 2, COPY = 4, SPARSE = 8, UPDATE = 16 };
typedef struct {
    UINT layers, first, count, base, levels, slice, lod, flags;
} Case;
static const Case cases[] = {{17, 0, 17, 0, 4, 16, 2, DEFAULT}, {17, 2, 3, 1, 2, 2, 1, 0},
                             {17, 6, 3, 1, 2, 2, 1, 0},         {17, 6, 1, 1, 2, 0, 0, UPDATE},
                             {17, 16, ~0u, 3, ~0u, 0, 0, COPY}, {6, 0, 6, 0, 4, 5, 1, DEFAULT},
                             {6, 2, 4, 0, 4, 3, 1, CUBE},       {6, 0, 6, 0, 4, 0, 3, DEFAULT},
                             {1, 0, 1, 0, 4, 0, 1, 0},          {2048, 2047, 1, 1, 1, 0, 0, SPARSE},
                             {17, 0, 17, 0, 4, 15, 3, COPY},    {17, 2, 3, 1, 2, 0, 1, 0}};

static uint32_t pixels[17 * 4][8][11];
static D3D11_SUBRESOURCE_DATA sources[17 * 4];

static int invalid(ID3D11Device *dev, ID3D11Resource *resource, D3D11_TEXTURE2D_DESC desc) {
    ID3D11Texture2D *bad = (void *)1;
    desc.ArraySize = 2049;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &bad) != E_INVALIDARG || bad)
        return 1;
    desc.ArraySize = 0;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &bad) != E_INVALIDARG || bad)
        return 2;
    desc.ArraySize = 6;
    desc.MiscFlags = D3D11_RESOURCE_MISC_TEXTURECUBE;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &bad) != E_INVALIDARG || bad)
        return 3;
    static const D3D11_TEX2D_ARRAY_SRV wrong[] = {{4, 1, 0, 1},  {3, 2, 0, 1},  {0, 0, 0, 1},
                                                  {0, 1, 17, 1}, {0, 1, 16, 2}, {0, 1, 0, 0}};
    for (unsigned i = 0; i < sizeof(wrong) / sizeof(*wrong); ++i) {
        ID3D11ShaderResourceView *result = (void *)1;
        D3D11_SHADER_RESOURCE_VIEW_DESC v = {.Format = desc.Format,
                                             .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
                                             .Texture2DArray = wrong[i]};
        if (ID3D11Device_CreateShaderResourceView(dev, resource, &v, &result) != E_INVALIDARG || result)
            return 10 + i;
    }
    return 0;
}

static inline uint32_t color(unsigned layer, unsigned mip, unsigned x, unsigned y) {
    return 0xff000000 | ((layer & 255) << 16) | ((mip + 1) << 12) | (y << 4) | x;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 64,
                                 .Height = 64,
                                 .MipLevels = 1,
                                 .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                 .SampleDesc = {1, 0},
                                 .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 3;
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
                                 .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .ComparisonFunc = D3D11_COMPARISON_NEVER,
                                 .MaxLOD = D3D11_FLOAT32_MAX};
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps, *load;
    ID3D11InputLayout *input;
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, array_load_ps, sizeof(array_load_ps), NULL, &load)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, shader, sizeof(shader), NULL, &ps)) ||
        FAILED(
            ID3D11Device_CreateInputLayout(dev, layout, 2, material_vs, sizeof(material_vs), &input)))
        return 4;

    ID3D11Buffer *vb, *vs_data, *ps_data;
    const float scale[4] = {1, 1, 1, 1};
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad),
                               .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC cb = {
        .ByteWidth = 16, .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    D3D11_SUBRESOURCE_DATA vertices = {quad, 0, 0}, identity = {scale, 0, 0};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &verts, &vertices, &vb)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &cb, &identity, &vs_data)))
        return 5;
    cb.ByteWidth = 32;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &cb, NULL, &ps_data)))
        return 6;
    UINT stride = sizeof(quad[0]), offset = 0;
    D3D11_VIEWPORT vp = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &vs_data);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &ps_data);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);

    desc.Width = 8;
    desc.MipLevels = 4;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.CPUAccessFlags = 0;
    for (unsigned i = 0; i < 17 * 4; ++i) {
        for (unsigned y = 0; y < 8; ++y)
            for (unsigned x = 0; x < 8; ++x)
                pixels[i][y][x] = color(i / 4, i % 4, x, y);
        sources[i] = (D3D11_SUBRESOURCE_DATA){pixels[i], sizeof(pixels[i][0]), 0};
    }
    const FLOAT clear[4] = {1, 0, 1, 1};
    unsigned verified = 0;
    for (unsigned pass = 0; pass < sizeof(cases) / sizeof(*cases); ++pass) {
        const Case *p = &cases[pass];
        desc.Height = p->layers == 6 ? 8 : 4;
        desc.ArraySize = p->layers;
        desc.MiscFlags = p->flags & CUBE ? D3D11_RESOURCE_MISC_TEXTURECUBE : 0;
        ID3D11Texture2D *tex;
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, p->flags & SPARSE ? NULL : sources, &tex)))
            return 0x100 + pass;
        if (p->flags & COPY) {
            ID3D11Texture2D *other;
            if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &other)))
                return 0x110 + pass;
            ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)other, (ID3D11Resource *)tex);
            ID3D11Texture2D_Release(tex);
            tex = other;
        }
        D3D11_TEXTURE2D_DESC got;
        ID3D11Texture2D_GetDesc(tex, &got);
        if (got.ArraySize != desc.ArraySize || got.MiscFlags != desc.MiscFlags ||
            got.MipLevels != desc.MipLevels)
            return 0x120 + pass;
        if (!pass) {
            int rc = invalid(dev, (ID3D11Resource *)tex, desc);
            if (rc)
                return 0x130 + rc;
        }
#ifdef BLACK_ARRAY_IMPLICIT
        unsigned mip = p->base;
#else
        unsigned mip = p->base + p->lod;
#endif
        unsigned expected = p->first + p->slice;
        if (p->flags & (SPARSE | UPDATE)) {
            unsigned index = expected * 4 + mip;
            expected = p->flags & UPDATE ? 14 : 12;
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)tex, index, NULL,
                                                  pixels[expected * 4 + mip], sizeof(pixels[0][0]), 0);
        }
        D3D11_SHADER_RESOURCE_VIEW_DESC srv = {
            .Format = desc.Format,
            .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {p->base, p->levels, p->first, p->count}};
        ID3D11ShaderResourceView *resource;
        if (FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)tex,
                                                         p->flags & DEFAULT ? NULL : &srv, &resource)))
            return 0x150 + pass;
        ID3D11Resource *owner;
        ID3D11ShaderResourceView_GetResource(resource, &owner);
        if (owner != (ID3D11Resource *)tex)
            return 0x160 + pass;
        ID3D11Resource_Release(owner);
        ID3D11Texture2D_Release(tex);
        D3D11_SHADER_RESOURCE_VIEW_DESC info;
        ID3D11ShaderResourceView_GetDesc(resource, &info);
        if (info.ViewDimension != srv.ViewDimension || info.Format != desc.Format ||
            info.Texture2DArray.MostDetailedMip != p->base ||
            info.Texture2DArray.MipLevels != (p->levels == ~0u ? 4 - p->base : p->levels) ||
            info.Texture2DArray.FirstArraySlice != p->first ||
            info.Texture2DArray.ArraySize != (p->count == ~0u ? p->layers - p->first : p->count))
            return 0x170 + pass;
        float selection[8] = {0, 0, p->slice, p->lod};
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, selection, 0, 0);
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &resource);
        ID3D11ShaderResourceView_Release(resource);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
            return 0x180 + pass;
        for (unsigned y = 0; y < 64; ++y) {
            const uint32_t *row = (const uint32_t *)((const uint8_t *)map.pData + y * map.RowPitch);
            for (unsigned x = 0; x < 64; ++x) {
                if (row[x] !=
                    color(expected, mip, x * desc.Width >> (6 + mip), y * desc.Height >> (6 + mip)))
                    return 0x80000000u | (pass << 16) | (y << 8) | x;
                ++verified;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
        ID3D11DeviceContext_PSSetShader(ctx, load, NULL, 0);
        const UINT fetch[][8] = {{0, 0, p->slice, mip - p->base},
                                 {0, 0, info.Texture2DArray.ArraySize, 0},
                                 {0, 0, 0, info.Texture2DArray.MipLevels},
                                 {~0u, 0, p->slice, 0}};
        for (UINT j = 0; j < 4; ++j) {
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, fetch[j], 0, 0);
            ID3D11DeviceContext_Draw(ctx, 6, 0);
            ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
            if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
                return 0x190 + pass;
            if (*(const uint32_t *)map.pData != (j ? 0 : color(expected, mip, 0, 0)))
                return 0x200 + 4 * pass + j;
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
        }
        ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
        resource = NULL;
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &resource);
    }
    ID3D11Buffer_Release(vs_data);
    ID3D11Buffer_Release(ps_data);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11PixelShader_Release(load);
    ID3D11SamplerState_Release(sampler);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(staging);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return verified;
}
