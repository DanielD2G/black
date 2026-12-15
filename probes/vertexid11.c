#define COBJMACROS
#ifdef BLACK_REMOTE_BLIT
#define INITGUID
#include <dxgi1_3.h>
#endif
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

enum { SIDE = 64 };

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
                                 .BindFlags = D3D11_BIND_RENDER_TARGET};
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = desc.Format},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)))
        return 2;
#else
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)))
        return 2;
#endif
    ID3D11RenderTargetView *rtv;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, instance_ps, sizeof(instance_ps), NULL, &pixel)))
        return 3;
    D3D11_VIEWPORT vp = {0, 0, SIDE / 2, SIDE, 0, 1};
    const float blue[] = {0, 0, 1, 1};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, blue);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_Draw(ctx, 3, 1);

    // StartIndexLocation skips the first index. BaseVertexLocation must not alter SV_VertexID.
    const uint16_t indices[] = {7, 4, 5, 6};
    const D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(indices), .Usage = D3D11_USAGE_IMMUTABLE,
                                      .BindFlags = D3D11_BIND_INDEX_BUFFER};
    const D3D11_SUBRESOURCE_DATA data = {.pSysMem = indices};
    ID3D11Buffer *ib;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &ib)))
        return 4;
    vp.TopLeftX = SIDE / 2;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_DrawIndexed(ctx, 3, 1, 1);

    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 5;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x)
            if (row[x] != (x < SIDE / 2 ? 0xff0000ffu : 0xff00ff00u))
                return 0xee000000u | (y * SIDE + x);
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
        return 6;
#endif
    ID3D11Buffer_Release(ib);
    ID3D11VertexShader_Release(vertex);
    ID3D11PixelShader_Release(pixel);
    ID3D11Texture2D_Release(staging);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
#ifdef BLACK_REMOTE_BLIT
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
#endif
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd1110000u | (SIDE * SIDE);
}
