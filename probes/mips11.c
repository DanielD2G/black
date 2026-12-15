#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include <stddef.h>
#include "shaders.h"

#if defined(BLACK_HALF_INPUT) || defined(BLACK_NORMALIZED_INPUT)
#ifdef BLACK_HALF_INPUT
#define POSITION_FORMAT DXGI_FORMAT_R16G16B16A16_FLOAT
#define TEXCOORD_FORMAT DXGI_FORMAT_R16G16_FLOAT
enum { N = 0xbc00, P = 0x3c00, T = 0x3c00 };
#else
#define POSITION_FORMAT DXGI_FORMAT_R16G16B16A16_SNORM
#define TEXCOORD_FORMAT DXGI_FORMAT_R16G16_UNORM
enum { N = 0x8000, P = 0x7fff, T = 0xffff };
#endif
static const uint16_t quad[][6] = {
    {N, P, 0, P, 0, 0}, {P, P, 0, P, T, 0}, {P, N, 0, P, T, T},
    {P, N, 0, P, T, T}, {N, N, 0, P, 0, T}, {N, P, 0, P, 0, 0},
};
#else
#define POSITION_FORMAT DXGI_FORMAT_R32G32B32A32_FLOAT
#define TEXCOORD_FORMAT DXGI_FORMAT_R32G32_FLOAT
#ifdef BLACK_EXTRA_INPUT
static const float quad[][7] = {
    {-1, 1, 0, 1, -10, 0, 0}, {1, 1, 0, 1, -10, 1, 0}, {1, -1, 0, 1, -10, 1, 1},
    {1, -1, 0, 1, -10, 1, 1}, {-1, -1, 0, 1, -10, 0, 1}, {-1, 1, 0, 1, -10, 0, 0},
};
#else
static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0},   {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0},
};
#endif
#endif
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, POSITION_FORMAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
#ifdef BLACK_EXTRA_INPUT
    {"COLOR", 0, DXGI_FORMAT_R8G8B8A8_UNORM, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"NORMAL", 0, DXGI_FORMAT_R32G32B32_FLOAT, 1, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
#endif
#ifndef BLACK_MISSING_INPUT
    {"TEXCOORD", 0, TEXCOORD_FORMAT, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
#endif
};
static const float identity[8] = {0, 0, 0, 0, 1, 1, 1, 1};

_Static_assert(sizeof(D3D11_SHADER_RESOURCE_VIEW_DESC) == 24, "SRV size");
_Static_assert(offsetof(ID3D11Texture2DVtbl, GetDesc) == 80, "texture ABI");
_Static_assert(offsetof(ID3D11ShaderResourceViewVtbl, GetDesc) == 64, "SRV ABI");
_Static_assert(offsetof(ID3D11SamplerStateVtbl, GetDesc) == 56, "sampler ABI");

static uint32_t red[4][6], green[2][3];
static const uint32_t blue = 0xffff0000u;
static const uint64_t bc[3][2] = {{0xf800,0}, {0x07e0,0}, {0x001f,0}};

static int draw(ID3D11DeviceContext *ctx, ID3D11Texture2D *target, ID3D11Texture2D *staging,
                ID3D11ShaderResourceView *view, ID3D11SamplerState *sampler,
                uint32_t expected, int patched) {
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &view);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 0;
    for (unsigned y = 0; y < 16; y++) {
        const uint32_t *row = (const uint32_t *)((BYTE *)map.pData + y * map.RowPitch);
        for (unsigned x = 0; x < 16; x++) {
            uint32_t pixel = patched && x >= 8 && y < 8 ? 0xff00ffffu : expected;
            if (row[x] != pixel) return 0;
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    return 1;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging, *texture;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 16,
                                 .Height = 16,
                                 .MipLevels = 1,
                                 .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                 .SampleDesc = {1, 0},
                                 .Usage = D3D11_USAGE_DEFAULT,
                                 .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 3;

    for (unsigned y=0; y<4; ++y)
        for (unsigned x=0; x<4; ++x)
            red[y][x] = 0xff000080u;
    for (unsigned y=0; y<2; ++y)
        for (unsigned x=0; x<2; ++x)
            green[y][x] = 0xff00ff00u;
    desc = (D3D11_TEXTURE2D_DESC){.Width=4, .Height=4, .MipLevels=3, .ArraySize=1,
        .Format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, .SampleDesc={1,0}, .BindFlags=D3D11_BIND_SHADER_RESOURCE};
    D3D11_SUBRESOURCE_DATA levels[]={{red,sizeof(red[0]),0}, {green,sizeof(green[0]),0}, {&blue,4,0}};
    UINT flags = 0;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, desc.Format, &flags)) ||
        !(flags & D3D11_FORMAT_SUPPORT_MIP) || flags & D3D11_FORMAT_SUPPORT_MIP_AUTOGEN ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, levels, &texture))) return 4;
    D3D11_TEXTURE2D_DESC check;
    D3D11_RESOURCE_DIMENSION dimension;
    ID3D11Texture2D_GetDesc(texture,&check);
    ID3D11Texture2D_GetType(texture,&dimension);
    if (check.MipLevels != 3 || check.Format != desc.Format || check.Width != 4 ||
        dimension != D3D11_RESOURCE_DIMENSION_TEXTURE2D) return 5;
    ID3D11Resource *res;
    if (FAILED(ID3D11Texture2D_QueryInterface(texture, &IID_ID3D11Resource, (void **)&res)) ||
        res != (ID3D11Resource *)texture || ID3D11Resource_Release(res) != 1) return 6;
    ID3D11ShaderResourceView *views[3], *bad;
    D3D11_SHADER_RESOURCE_VIEW_DESC srv = {.Format=desc.Format,
        .ViewDimension=D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D={1,3}};
    if (ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)texture, &srv, &bad)
         != E_INVALIDARG || bad) return 7;
    ID3D11SamplerState *samplers[3];
    for (UINT i = 0; i < 3; ++i) {
        srv.Texture2D.MipLevels = i == 2 ? UINT32_MAX : 1;
        D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
            .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
            .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER,
            .MinLOD = (float)i, .MaxLOD = (float)i};
        if (FAILED(ID3D11Device_CreateShaderResourceView(dev,(ID3D11Resource *)texture,
                                                          i ? &srv : NULL,&views[i])) ||
            FAILED(ID3D11Device_CreateSamplerState(dev,&filter,&samplers[i]))) return 8;
        D3D11_SHADER_RESOURCE_VIEW_DESC got;
        D3D11_SAMPLER_DESC sample;
        ID3D11ShaderResourceView_GetDesc(views[i], &got);
        ID3D11SamplerState_GetDesc(samplers[i], &sample);
        if (got.Texture2D.MostDetailedMip != (i != 0) || got.Texture2D.MipLevels != (i ? i : 3) ||
            sample.MinLOD != (float)i || sample.MaxLOD != (float)i) return 9;
    }
    if (ID3D11Texture2D_Release(texture) != 3) return 10;
    ID3D11ShaderResourceView_GetResource(views[1],&res);
    if (res != (ID3D11Resource *)texture) return 11;
    UINT value = 0xfeed, size = sizeof(value), got = 0;
    if (FAILED(ID3D11Resource_SetPrivateData(res,&IID_ID3D11Texture2D,size,&value)) ||
        FAILED(ID3D11Resource_GetPrivateData(res,&IID_ID3D11Texture2D,&size,&got)) || got != value)
        return 12;
    ID3D11ShaderResourceView *compressed;
    for (UINT i = 0; i < 3; ++i) levels[i] = (D3D11_SUBRESOURCE_DATA){bc[i],sizeof(bc[i]),0};
    desc.MipLevels = 0;
    desc.Format = DXGI_FORMAT_BC1_UNORM;
    ID3D11Texture2D *blocks;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, desc.Format, &flags)) ||
        !(flags & D3D11_FORMAT_SUPPORT_MIP) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, levels, &blocks)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)blocks, NULL, &compressed)))
        return 13;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, material_ps, sizeof(material_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, sizeof(layout) / sizeof(*layout),
                                              material_vs, sizeof(material_vs), &input)))
        return 14;
    ID3D11Buffer *vb, *vs_data, *ps_data;
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad),
                               .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC vs_desc = {.ByteWidth = 16,
                                 .Usage = D3D11_USAGE_IMMUTABLE,
                                 .BindFlags = D3D11_BIND_CONSTANT_BUFFER,
                                 .CPUAccessFlags = 0};
    D3D11_BUFFER_DESC ps_desc = {
        .ByteWidth = 32, .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const float one[4] = {1,1,1,1};
    D3D11_SUBRESOURCE_DATA scale = {one, 0, 0};
    D3D11_SUBRESOURCE_DATA vertex_data = {quad, 0, 0}, initial = {identity, 0, 0};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &verts, &vertex_data, &vb)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &vs_desc, &scale, &vs_data)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &ps_desc, &initial, &ps_data)))
        return 15;
    UINT stride = sizeof(quad[0]), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, 16, 16, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &vs_data);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &ps_data);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);

#ifdef BLACK_RESINFO
    ID3D11PixelShader *query;
    if (FAILED(ID3D11Device_CreatePixelShader(dev, resinfo_ps, sizeof(resinfo_ps), NULL, &query))) return 25;
    ID3D11DeviceContext_PSSetShader(ctx, query, NULL, 0);
    const uint32_t sizes[] = {4, 2, 2}, counts[] = {3, 1, 2};
    for (unsigned i = 0; i < 3; ++i) {
        for (uint32_t level = 0; level <= counts[i]; ++level) {
            const uint32_t params[8] = {level};
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, params, 0, 0);
            uint32_t length = level < counts[i] ? sizes[i] >> level : 0;
            uint32_t expected = sizes[i] << 24 | counts[i] << 16 | length * 257;
            if (!draw(ctx, target, staging, views[i], samplers[i], expected, 0))
                return 0x100 + 4 * i + level;
        }
    }
    ID3D11PixelShader_Release(query);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, identity, 0, 0);
#endif
#ifdef BLACK_SAMPLE_MODES
    ID3D11PixelShader *modes[2];
    ID3D11SamplerState *unclamped;
    D3D11_SAMPLER_DESC filter;
    ID3D11SamplerState_GetDesc(samplers[0], &filter);
    filter.MaxLOD = 2;
    if (FAILED(ID3D11Device_CreatePixelShader(dev, bias_ps, sizeof(bias_ps), NULL, &modes[0])) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, gradient_ps, sizeof(gradient_ps), NULL, &modes[1])) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &unclamped))) return 25;
    const uint32_t expected[3] = {0xff000037, 0xff00ff00, blue};
    for (unsigned mode = 0; mode < 2; ++mode) {
        ID3D11DeviceContext_PSSetShader(ctx, modes[mode], NULL, 0);
        for (unsigned i = 0; i < 3; ++i) {
            // Scaling UV by 8 gives implicit LOD 1 on the 4x4 map over 16x16 pixels.
            const float bias[8] = {(float)i - 1, 0, 0, 0, 8, 8, 0, 0};
            const float gradient[8] = {i == 2 ? 1 : .25f, 0, 0, 0, 0, i == 1 ? .5f : .25f, 0, 0};
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL,
                                                   mode ? gradient : bias, 0, 0);
            if (!draw(ctx, target, staging, views[0], unclamped, expected[i], 0))
                return 26 + mode * 3 + i;
        }
        ID3D11PixelShader_Release(modes[mode]);
    }
    ID3D11SamplerState_Release(unclamped);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, identity, 0, 0);
#endif

#define DRAW(v,s,p,b) draw(ctx,target,staging,v,samplers[s],p,b)
    if (!DRAW(views[0],0,0xff000037,0)) return 16;
    if (!DRAW(views[0],1,0xff00ff00,0)) return 17;
    if (!DRAW(views[0],2,blue,0)) return 18;
    if (!DRAW(views[1],2,0xff00ff00,0)) return 19;
    if (!DRAW(views[2],1,blue,0)) return 20;
    D3D11_BOX box = {1,0,0,2,1,1};
    const uint32_t yellow = 0xff00ffff, white = 0xffffffff;
    ID3D11DeviceContext_UpdateSubresource(ctx,res,1,&box,&yellow,4,0);
    ID3D11DeviceContext_UpdateSubresource(ctx,res,2,NULL,&white,4,0);
    if (!DRAW(views[2],0,0xff00ff00,1)) return 21;
    if (!DRAW(views[0],2,white,0) || !DRAW(views[0],0,0xff000037,0)) return 22;
    if (!DRAW(compressed,0,0xff0000ff,0) || !DRAW(compressed,1,0xff00ff00,0) ||
        !DRAW(compressed,2,blue,0)) return 23;
    ID3D11DeviceContext_UpdateSubresource(ctx,(ID3D11Resource *)blocks,1,NULL,bc[0],8,0);
    if (!DRAW(compressed,1,0xff0000ff,0)) return 24;
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11ShaderResourceView_Release(compressed);
    ID3D11Texture2D_Release(blocks);
    ID3D11Resource_Release(res);
    ID3D11Buffer_Release(vs_data);
    ID3D11Buffer_Release(ps_data);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    for (int i = 0; i < 3; ++i) {
        ID3D11ShaderResourceView_Release(views[i]);
        ID3D11SamplerState_Release(samplers[i]);
    }
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(staging);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
#ifdef BLACK_RESINFO
    return 0x52531109;
#elif defined(BLACK_SAMPLE_MODES)
    return 0x534d1106;
#else
    return 0x4d495053;
#endif
}
