#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(p) ((ID3D11Resource *)(p))

// Draw the upper left half of a square, then shrink it about the center.
// An inverted viewport or shared b0 across HS/DS changes the sampled pixels.
uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *stage;
    ID3D11RenderTargetView *rtv;
    D3D11_TEXTURE2D_DESC desc = {.Width = 16, .Height = 16, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11VertexShader *vs;
    ID3D11HullShader *hs;
    ID3D11DomainShader *ds;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *layout;
    static const D3D11_INPUT_ELEMENT_DESC input =
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, &input, 1, patch_vs, sizeof(patch_vs), &layout)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, patch_vs, sizeof(patch_vs), NULL, &vs)))
        return 3;
    if (FAILED(ID3D11Device_CreateHullShader(dev, patch_hs, sizeof(patch_hs), NULL, &hs)))
        return 4;
    if (FAILED(ID3D11Device_CreateDomainShader(dev, patch_ds, sizeof(patch_ds), NULL, &ds)))
        return 5;
    if (FAILED(ID3D11Device_CreatePixelShader(dev, solid_ps, sizeof(solid_ps), NULL, &ps)))
        return 6;
    static const float points[][4] = {{-1, 1, 0, 1}, {1, 1, 0, 1}, {-1, -1, 0, 1}};
    static const float values[][4] = {{3, 3, 3, 3}, {1, 1, 1, 1}, {.5f, .5f, 1, 1}};
    D3D11_BUFFER_DESC buf = {.ByteWidth = sizeof(points), .Usage = D3D11_USAGE_IMMUTABLE,
                             .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = points};
    ID3D11Buffer *vb, *cb[3];
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &vb)))
        return 7;
    buf.ByteWidth = 16;
    buf.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    for (UINT i = 0; i < 3; ++i) {
        data.pSysMem = values[i];
        if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, cb + i)))
            return 8;
    }
    UINT stride = 16, offset = 0;
    D3D11_VIEWPORT view = {0, 0, 16, 16, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &view);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_HSSetShader(ctx, hs, NULL, 0);
    ID3D11DeviceContext_DSSetShader(ctx, ds, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_HSSetConstantBuffers(ctx, 0, 1, cb);
    ID3D11HullShader_Release(hs);
    ID3D11DomainShader_Release(ds);
    for (UINT i = 0; i < 2; ++i) {
        static const float clear[4] = {0};
        ID3D11DeviceContext_DSSetConstantBuffers(ctx, 0, 1, cb + i + 1);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
        ID3D11DeviceContext_Draw(ctx, 3, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 9;
        for (UINT y = 0; y < 16; ++y) {
            const UINT *row = (const UINT *)((BYTE *)map.pData + map.RowPitch * y);
            for (UINT x = 0; x < 16; ++x) {
                if (x + y == 15)
                    continue;
                int inside = x + y < 15 && x >= 4 * i && y >= 4 * i;
                if (row[x] != (inside ? 0xff00ffffu : 0))
                    return 0x10000 | i << 12 | y << 4 | x;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    }
    ID3D11DeviceContext_ClearState(ctx);
    return 0x5110ca11;
}
