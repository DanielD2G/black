#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(p) ((ID3D11Resource *)(p))
#define HDR DXGI_FORMAT_R16G16B16A16_FLOAT
#define TYPELESS DXGI_FORMAT_R16G16B16A16_TYPELESS
#define LDR DXGI_FORMAT_R8G8B8A8_UNORM

typedef struct {
    ID3D11Texture2D *texture;
    ID3D11RenderTargetView *rtv;
    ID3D11ShaderResourceView *srv;
} Target;

static int target(ID3D11Device *dev, Target *t, UINT w, UINT h, DXGI_FORMAT fmt) {
    D3D11_TEXTURE2D_DESC desc = {.Width = w, .Height = h, .MipLevels = 1, .ArraySize = 1,
        .Format = fmt, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (fmt != LDR)
        desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t->texture) != S_OK)
        return 0;
    D3D11_RENDER_TARGET_VIEW_DESC rt = {.Format = HDR, .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = HDR, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D,
                                         .Texture2D = {0, 1}};
    ID3D11Resource *r = RES(t->texture);
    if (ID3D11Device_CreateRenderTargetView(dev, r, fmt == TYPELESS ? &rt : NULL, &t->rtv) != S_OK)
        return 0;
    if (fmt == LDR)
        return 1;
    if (ID3D11Device_CreateShaderResourceView(dev, r, fmt == TYPELESS ? &sr : NULL, &t->srv) != S_OK)
        return 0;
    ID3D11RenderTargetView_GetDesc(t->rtv, &rt);
    ID3D11ShaderResourceView_GetDesc(t->srv, &sr);
    if (rt.Format != HDR || sr.Format != HDR || sr.Texture2D.MipLevels != 1)
        return 0;
    rt.Format = sr.Format = LDR;
    return ID3D11Device_CreateRenderTargetView(dev, r, &rt, NULL) == E_INVALIDARG &&
           ID3D11Device_CreateShaderResourceView(dev, r, &sr, NULL) == E_INVALIDARG;
}

static int release(Target t) {
    if (t.srv && ID3D11ShaderResourceView_Release(t.srv))
        return 0;
    return !ID3D11RenderTargetView_Release(t.rtv) && !ID3D11Texture2D_Release(t.texture);
}

static void draw(ID3D11DeviceContext *ctx, Target dst, Target src, UINT x, UINT w, UINT h) {
    D3D11_VIEWPORT viewport = {x, 0, w, h, 0, 1};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &dst.rtv, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &src.srv);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    ID3D11ShaderResourceView *none = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
}

static uint64_t verify(ID3D11Device *dev, ID3D11DeviceContext *ctx, Target t, UINT pass) {
    static const uint16_t half[][4] = {
        {0x4000, 0xb800, 0x3400, 0x3a00}, {0xb400, 0x3800, 0x4400, 0x3c00},
        {0x4400, 0xbc00, 0x3800, 0x3e00}, {0, 0, 0, 0}};
    static const BYTE rgba[][4] = {
        {255, 0, 64, 191}, {0, 128, 255, 255}, {255, 0, 128, 255}, {0, 0, 0, 0}};
    D3D11_TEXTURE2D_DESC desc = {.Width = pass == 1 ? 32 : 64, .Height = pass == 1 ? 16 : 32,
        .MipLevels = 1, .ArraySize = 1, .Format = pass == 3 ? LDR : HDR, .SampleDesc = {1, 0},
        .Usage = D3D11_USAGE_STAGING, .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    ID3D11Texture2D *stage;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 0x100 + pass;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(t.texture));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)) ||
        !map.pData || map.RowPitch < desc.Width * (pass == 3 ? 4 : 8))
        return 0x200 + pass;
    for (UINT y = 0; y < desc.Height; ++y) {
        const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
        for (UINT x = 0; x < desc.Width; ++x) {
            UINT i = x >= 32 ? 2 : y >= 16 ? 3 : x >= 16;
            for (UINT c = 0; c < 4; ++c) {
                UINT got = pass == 3 ? row[x * 4 + c] : ((const uint16_t *)row)[x * 4 + c];
                UINT want = pass == 3 ? rgba[i][c] : half[i][c];
                if (got != want)
                    return (0xeeull << 56) | ((uint64_t)(pass * 4 + c) << 48) |
                           ((uint64_t)y << 40) | ((uint64_t)x << 32) | (want << 16) | got;
            }
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11Texture2D_Release(stage);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    UINT required = D3D11_FORMAT_SUPPORT_RENDER_TARGET | D3D11_FORMAT_SUPPORT_TEXTURE2D |
                    D3D11_FORMAT_SUPPORT_SHADER_SAMPLE | D3D11_FORMAT_SUPPORT_BLENDABLE;
    D3D11_FEATURE_DATA_FORMAT_SUPPORT info = {.InFormat = HDR};
    UINT flags, levels;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, HDR, &flags)) || (flags & required) != required ||
        (flags & (D3D11_FORMAT_SUPPORT_DISPLAY | D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW)) ||
        FAILED(ID3D11Device_CheckFeatureSupport(dev, D3D11_FEATURE_FORMAT_SUPPORT, &info, sizeof(info))) ||
        info.OutFormatSupport != flags ||
        FAILED(ID3D11Device_CheckFormatSupport(dev, TYPELESS, &flags)) || flags != D3D11_FORMAT_SUPPORT_TEXTURE2D ||
        FAILED(ID3D11Device_CheckMultisampleQualityLevels(dev, HDR, 1, &levels)) || levels != 1 ||
        FAILED(ID3D11Device_CheckMultisampleQualityLevels(dev, HDR, 4, &levels)) || levels)
        return 2;

    Target point = {0}, small = {0}, large = {0}, main = {0};
    if (!target(dev, &point, 1, 1, HDR) || !target(dev, &small, 32, 16, TYPELESS) ||
        !target(dev, &large, 64, 32, HDR) || !target(dev, &main, 64, 32, LDR))
        return 3;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    static const D3D11_BLEND_DESC blend = {.RenderTarget = {{TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}}};
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    ID3D11SamplerState *linear;
    ID3D11BlendState *add;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &verts, &data, &vb)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)) ||
        FAILED(ID3D11Device_CreateBlendState(dev, &blend, &add)))
        return 4;
    UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);

    const FLOAT a[] = {2, -0.5f, 0.25f, 0.75f}, b[] = {-0.25f, 0.5f, 4, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, point.rtv, a);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, small.rtv, b);
    draw(ctx, small, point, 0, 16, 16);
    uint64_t error = verify(dev, ctx, small, 1);
    if (error)
        return error;
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(large.texture), 0, 0, 0, 0, RES(small.texture), 0, NULL);
    if (!release(small))
        return 5;
    ID3D11DeviceContext_OMSetBlendState(ctx, add, NULL, UINT32_MAX);
    draw(ctx, large, point, 32, 32, 32);
    draw(ctx, large, point, 32, 32, 32);
    ID3D11DeviceContext_OMSetBlendState(ctx, NULL, NULL, UINT32_MAX);
    if ((error = verify(dev, ctx, large, 2)))
        return error;
    draw(ctx, main, large, 0, 64, 32);
    if ((error = verify(dev, ctx, main, 3)))
        return error;
    ID3D11DeviceContext_ClearState(ctx);
    if (!release(point) || !release(large) || !release(main))
        return 6;
    ID3D11BlendState_Release(add);
    ID3D11SamplerState_Release(linear);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xf16b0000 | (32 * 16 + 2 * 64 * 32);
}
