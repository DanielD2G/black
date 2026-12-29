#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
#ifndef SAMPLES
#define SAMPLES 4
#endif
#if SAMPLES == 2
#define DEPTH_PS depth2x_ps
#elif SAMPLES == 4
#define DEPTH_PS depth4x_ps
#elif SAMPLES == 8
#define DEPTH_PS depth8x_ps
#else
#error Unsupported sample count
#endif
enum { SIDE = 64 };

// Passes that alternate between two sample counts of one format change nothing else.
static void draw_depth(ID3D11DeviceContext *ctx, ID3D11DepthStencilView *dsv, FLOAT left) {
    D3D11_VIEWPORT vp = {left, 0, SIDE - left, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, dsv);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    UINT quality;
    if (FAILED(ID3D11Device_CheckMultisampleQualityLevels(dev, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, SAMPLES, &quality)) ||
        quality != 1)
        return 2;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *target, *stage, *depth;
    ID3D11RenderTargetView *rtv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 3;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 4;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    desc.SampleDesc.Count = 3;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth) != E_INVALIDARG)
        return 5;
    desc.SampleDesc.Count = SAMPLES;
    desc.SampleDesc.Quality = 1;
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth) != E_INVALIDARG)
        return 17;
    desc.SampleDesc.Quality = 0;
    UINT support;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, &support)) ||
        !(support & D3D11_FORMAT_SUPPORT_MULTISAMPLE_LOAD))
        return 18;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth)))
        return 6;
    D3D11_TEXTURE2D_DESC actual;
    ID3D11Texture2D_GetDesc(depth, &actual);
    if (actual.SampleDesc.Count != SAMPLES || actual.SampleDesc.Quality)
        return 7;
    ID3D11DepthStencilView *dsv;
    D3D11_DEPTH_STENCIL_VIEW_DESC z = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    if (ID3D11Device_CreateDepthStencilView(dev, RES(depth), &z, &dsv) != E_INVALIDARG)
        return 8;
    z.ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2DMS;
    if (FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &z, &dsv)))
        return 9;
    ID3D11DepthStencilView_GetDesc(dsv, &z);
    if (z.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2DMS)
        return 10;
    ID3D11ShaderResourceView *srv;
    D3D11_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
    if (ID3D11Device_CreateShaderResourceView(dev, RES(depth), &view, &srv) != E_INVALIDARG)
        return 11;
    view.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DMS;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(depth), &view, &srv)))
        return 12;
    ID3D11ShaderResourceView_GetDesc(srv, &view);
    if (view.ViewDimension != D3D11_SRV_DIMENSION_TEXTURE2DMS)
        return 13;
    ID3D11Texture2D *single;
    ID3D11DepthStencilView *single_dsv;
    desc.SampleDesc.Count = 1;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &single)))
        return 19;
    z.ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D;
    if (FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(single), &z, &single_dsv)))
        return 20;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps, *sample;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, solid_ps, sizeof(solid_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, DEPTH_PS, sizeof(DEPTH_PS), NULL, &sample)))
        return 14;
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 0.75f, 0);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, single_dsv, D3D11_CLEAR_DEPTH, 0.75f, 0);
    draw_depth(ctx, dsv, SIDE * 3 / 4);
    draw_depth(ctx, single_dsv, SIDE * 3 / 4);
    draw_depth(ctx, dsv, SIDE / 2 + 0.5f);
    draw_depth(ctx, single_dsv, SIDE / 4);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    D3D11_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_PSSetShader(ctx, sample, NULL, 0);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 15;
    // At x = 0.5 the first and last standard Vulkan samples are both covered at 8x.
    const UINT edge = SAMPLES == 2 ? 0xffbf6000u : SAMPLES == 4 ? 0xff0060bfu : 0xff006000u;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x) {
            UINT expected = x < SIDE / 2 ? 0xffbfbfbfu : x == SIDE / 2 ? edge : 0xff000000u;
            if (row[x] != expected)
                return 0xee00000000000000ull | ((uint64_t)(y * SIDE + x) << 32) | row[x];
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    // The same triangle again only passes where the plain depth still has its clear.
    const FLOAT blue[4] = {0, 0, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, blue);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, single_dsv);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 21;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x)
            if ((row[x] == 0xffff0000u) != (x >= SIDE / 4))
                return 0xef00000000000000ull | ((uint64_t)(y * SIDE + x) << 32) | row[x];
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11DepthStencilView_Release(single_dsv);
    if (ID3D11Texture2D_Release(single))
        return 22;
    ID3D11DepthStencilView_Release(dsv);
    ID3D11ShaderResourceView_Release(srv);
    if (ID3D11Texture2D_Release(depth))
        return 16;
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11PixelShader_Release(sample);
    ID3D11Texture2D_Release(stage);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return SIDE * SIDE;
}
