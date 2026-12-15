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
    ID3D11Texture2D *target, *stage, *cube;
    ID3D11RenderTargetView *rtv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 3;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.ArraySize = 6;
    desc.MiscFlags = D3D11_RESOURCE_MISC_TEXTURECUBE;
    desc.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &cube)))
        return 4;
    ID3D11DepthStencilView *faces[6];
    D3D11_DEPTH_STENCIL_VIEW_DESC dsv = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {0, 6, 1}};
    if (ID3D11Device_CreateDepthStencilView(dev, RES(cube), &dsv, NULL) != E_INVALIDARG)
        return 5;
    for (UINT i = 0; i < 6; ++i) {
        dsv.Texture2DArray.FirstArraySlice = i;
        if (FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(cube), &dsv, &faces[i])))
            return 6;
        D3D11_DEPTH_STENCIL_VIEW_DESC actual;
        ID3D11DepthStencilView_GetDesc(faces[i], &actual);
        if (actual.Texture2DArray.FirstArraySlice != i || actual.Texture2DArray.ArraySize != 1 ||
            actual.ViewDimension != dsv.ViewDimension)
            return 7;
    }
    D3D11_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBE, .TextureCube = {0, 1}};
    ID3D11ShaderResourceView *srv;
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC compare = {.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_LESS, .MaxLOD = 16};
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(cube), &view, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &compare, &sampler)))
        return 8;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps, *xy, *zx;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, solid_ps, sizeof(solid_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, cube_shadow_xy, sizeof(cube_shadow_xy), NULL, &xy)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, cube_shadow_zx, sizeof(cube_shadow_zx), NULL, &zx)))
        return 9;
    D3D11_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, faces[0], D3D11_CLEAR_DEPTH, 0.25f, 0);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, faces[1], D3D11_CLEAR_DEPTH, 0.75f, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, faces[2]);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, faces[5]);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    vp.Width = SIDE / 2;
    for (UINT i = 0; i < 2; ++i) {
        vp.TopLeftX = i * SIDE / 2;
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
        ID3D11DeviceContext_PSSetShader(ctx, i ? zx : xy, NULL, 0);
        ID3D11DeviceContext_Draw(ctx, 3, 1);
    }
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 10;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x)
            if (row[x] != (x < SIDE / 2 ? 0xff00ff00u : 0xff0000ffu))
                return 0xee00000000000000ull | ((uint64_t)(y * SIDE + x) << 32) | row[x];
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11DeviceContext_ClearState(ctx);
    for (UINT i = 0; i < 6; ++i)
        if (ID3D11DepthStencilView_Release(faces[i]))
            return 11;
    if (ID3D11ShaderResourceView_Release(srv) || ID3D11Texture2D_Release(cube))
        return 12;
    ID3D11SamplerState_Release(sampler);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11PixelShader_Release(xy);
    ID3D11PixelShader_Release(zx);
    ID3D11Texture2D_Release(stage);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xcd111000;
}
