#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include <stddef.h>
#include "shaders.h"

static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0},   {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0},
};
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
};

enum { TILES = 16, PASSES = 72 };

static UINT color(UINT n) {
    return 0xff000000u | ((n & 255) << 8) | (((n >> 8) + 1) << 16) | (n & 1 ? 255 : 0);
}

static int draw_tile(ID3D11Device *dev, ID3D11DeviceContext *ctx, UINT n) {
    const UINT base[4] = {0xff0000ff,0xff0000ff,0xff0000ff,0xff0000ff};
    UINT leaf = color(n) | 255;
    D3D11_TEXTURE2D_DESC desc = {.Width = 2, .Height = 2, .MipLevels = 2, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    D3D11_SUBRESOURCE_DATA levels[] = {{base,8,0}, {&leaf,4,0}};
    D3D11_SHADER_RESOURCE_VIEW_DESC srv = {.Format = desc.Format,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {1,1}};
    UINT subrange = (n ^ (n >> 4)) & 1;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER,
        .MinLOD = subrange ? 0 : 1, .MaxLOD = subrange ? 0 : 1};
    float factors[] = {0,0,0,0, n & 1 ? 1 : 0,1,1,1};
    D3D11_BUFFER_DESC constants = {.ByteWidth = sizeof(factors),
        .Usage = D3D11_USAGE_IMMUTABLE, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {factors,0,0};
    ID3D11Texture2D *texture;
    ID3D11ShaderResourceView *view;
    ID3D11SamplerState *sampler;
    ID3D11Buffer *buffer;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, levels, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)texture,
                                                      subrange ? &srv : NULL, &view)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &constants, &data, &buffer)))
        return 1;
    if (ID3D11Texture2D_Release(texture) != 1) return 2;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &view);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &view);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &buffer);
    if (ID3D11ShaderResourceView_Release(view) != 1 || ID3D11SamplerState_Release(sampler) != 1 ||
        ID3D11Buffer_Release(buffer) != 1) return 3;
    D3D11_VIEWPORT viewport = {(float)(2 * (n % TILES)), 0, 2, 2, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    return 0;
}

static void unbind(ID3D11DeviceContext *ctx) {
    ID3D11ShaderResourceView *view = NULL;
    ID3D11SamplerState *sampler = NULL;
    ID3D11Buffer *buffer = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &view);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &buffer);
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 2*TILES,
                                 .Height = 2,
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

    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, material_ps, sizeof(material_ps), NULL, &ps)) ||
        FAILED(
            ID3D11Device_CreateInputLayout(dev, layout, 2, material_vs, sizeof(material_vs), &input)))
        return 14;
    ID3D11Buffer *vb, *vs_data;
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad),
                               .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC vs_desc = {.ByteWidth = 16,
                                 .Usage = D3D11_USAGE_IMMUTABLE,
                                 .BindFlags = D3D11_BIND_CONSTANT_BUFFER,
                                 .CPUAccessFlags = 0};
    const float one[4] = {1,1,1,1};
    D3D11_SUBRESOURCE_DATA scale = {one, 0, 0};
    D3D11_SUBRESOURCE_DATA vertex_data = {quad, 0, 0};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &verts, &vertex_data, &vb)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &vs_desc, &scale, &vs_data)))
        return 15;
    UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &vs_data);

    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    for (UINT pass = 0; pass < PASSES; ++pass) {
        for (UINT i = 0; i < TILES; ++i) {
            int failure = draw_tile(dev, ctx, pass * TILES + i);
            if (failure) return 0x10000000u | (pass << 16) | (i << 8) | failure;
            if (i + 1 < TILES && !(pass & 1)) unbind(ctx);
        }
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        ID3D11DeviceContext_Flush(ctx);
        unbind(ctx);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
            return 16;
        for (UINT y = 0; y < 2; ++y) {
            const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
            for (UINT x = 0; x < 2 * TILES; ++x)
                if (row[x] != color(pass * TILES + x / 2))
                    return 0x20000000u | (pass << 16) | (y << 8) | x;
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    }
    ID3D11DeviceContext_ClearState(ctx);
    if (ID3D11Buffer_Release(vs_data)) return 17;
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(staging);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x52454359;
}
