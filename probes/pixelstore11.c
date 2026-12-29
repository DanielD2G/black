#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"
#define RES(t) ((ID3D11Resource *)(t))

enum { SIDE = 64 };
uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *target, *stage;
    ID3D11RenderTargetView *rtv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 2;
    ID3D11Texture2D *storage;
    ID3D11UnorderedAccessView *view;
    desc.BindFlags = D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &storage)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(storage), NULL, &view)))
        return 3;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, pixelstore_ps, sizeof(pixelstore_ps), NULL, &ps)))
        return 4;
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_OMSetRenderTargetsAndUnorderedAccessViews(ctx, 1, &rtv, NULL, 1, 1, &view, NULL);
    const FLOAT clear[4] = {1, 0, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
    for (UINT pass = 0; pass < 2; ++pass) {
        D3D11_VIEWPORT vp = {0, pass * (SIDE / 2), SIDE, SIDE / 2, 0, 1};
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
        ID3D11DeviceContext_Draw(ctx, 3, 0);
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    if (ID3D11UnorderedAccessView_Release(view))
        return 5;
    for (UINT uav = 0; uav < 2; ++uav) {
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(uav ? storage : target));
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 6;
        for (UINT y = 0; y < SIDE; ++y) {
            const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
            for (UINT x = 0; x < SIDE; ++x) {
                UINT color = y < SIDE / 2 ? 0xff0000ff : 0xff00ff00;
                UINT expected = uav ? (x & 1 ? 0 : color) : 0xffff0000;
                if (row[x] != expected)
                    return 0xee00000000000000ull | ((uint64_t)((uav * SIDE + y) * SIDE + x) << 32) | row[x];
            }
        }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    }
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(storage);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return SIDE * SIDE;
}
