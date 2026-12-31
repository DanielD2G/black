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
    ID3D11Texture2D *primary, *textures[4], *stage, *depth;
    ID3D11RenderTargetView *views[4];
    ID3D11DepthStencilView *dsv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &primary)))
        return 2;
    desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
    for (UINT i = 0; i < 4; ++i)
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &textures[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(textures[i]), NULL, &views[i])))
            return 3;
    D3D11_TEXTURE2D_DESC z = desc;
    z.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    z.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)))
        return 4;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps, *red;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, mrt11_ps, sizeof(mrt11_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, red11_ps, sizeof(red11_ps), NULL, &red)))
        return 5;
    D3D11_VIEWPORT vp = {0, 0, SIDE / 2, SIDE, 0, 1};
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 4, views, dsv);
    ID3D11RenderTargetView *returned[5] = {0, 0, 0, 0, views[0]};
    ID3D11DepthStencilView *bound = NULL;
    ID3D11DeviceContext_OMGetRenderTargets(ctx, 5, returned, &bound);
    if (bound != dsv || returned[4]) return 21;
    for (UINT i = 0; i < 4; ++i)
        if (returned[i] != views[i] || ID3D11RenderTargetView_Release(returned[i]) != 2) return 22;
    if (ID3D11DepthStencilView_Release(bound) != 2) return 23;
    const float cyan[] = {0, 1, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[0], cyan);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11RenderTargetView *pair[] = {views[2], views[3]};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 2, pair, NULL);
    ID3D11DeviceContext_OMGetRenderTargets(ctx, 0, NULL, &bound);
    if (bound) return 24;
    vp.TopLeftX = SIDE / 2;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, pair, NULL);
    ID3D11DeviceContext_PSSetShader(ctx, red, NULL, 0);
    vp.TopLeftX = 0;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    static const UINT expected[][2] = {{0xff0000ff, 0xffffff00}, {0xff00ff00, 0},
                                       {0xffff00ff, 0xff0000ff}, {0xff00ffff, 0xff00ff00}};
    for (UINT i = 0; i < 4; ++i) {
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(textures[i]));
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 6;
        for (UINT y = 0; y < SIDE; ++y) {
            const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
            for (UINT x = 0; x < SIDE; ++x)
                if (row[x] != expected[i][x >= SIDE / 2])
                    return 0xee00000000000000ull | ((uint64_t)(i * SIDE * SIDE + y * SIDE + x) << 32) | row[x];
        }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
        if (ID3D11RenderTargetView_Release(views[i]) || ID3D11Texture2D_Release(textures[i]))
            return 7;
    }
    ID3D11DepthStencilView_Release(dsv);
    ID3D11Texture2D_Release(depth);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11PixelShader_Release(red);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(primary);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd1144000;
}
