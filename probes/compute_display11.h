#pragma once
#include "shaders.h"

enum { TILE_W = 32, TILE_H = 16 };

static struct {
    IDXGISwapChain *chain;
    ID3D11RenderTargetView *rtv;
    ID3D11ShaderResourceView *mips[4];
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    ID3D11SamplerState *point;
} display;

static int open_display(ID3D11Device *dev, ID3D11DeviceContext *ctx, ID3D11Resource *targets[4]) {
    IDXGIFactory1 *factory;
    ID3D11Texture2D *back;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 2 * TILE_W, .Height = 2 * TILE_H, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &display.chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(display.chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)back, NULL, &display.rtv)))
        return 0;
    ID3D11Texture2D_Release(back);
    IDXGIFactory1_Release(factory);

    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &display.vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &display.pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &display.input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &verts, &data, &display.vb)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &display.point)))
        return 0;
    for (UINT i = 0; i < 4; ++i)
        if (FAILED(ID3D11Device_CreateShaderResourceView(dev, targets[i], NULL, &display.mips[i])))
            return 0;

    UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, display.input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &display.vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, display.vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, display.pixel, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &display.point);
    return 1;
}

static int present_mips(ID3D11DeviceContext *ctx) {
    const FLOAT clear[] = {1, 0, 1, 1};
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &display.rtv, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, display.rtv, clear);
    for (UINT i = 0; i < 4; ++i) {
        D3D11_VIEWPORT view = {(i & 1) * TILE_W, (i >> 1) * TILE_H, TILE_W, TILE_H, 0, 1};
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &view);
        ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &display.mips[i]);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    ID3D11ShaderResourceView *none = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
    return SUCCEEDED(IDXGISwapChain_Present(display.chain, 0, 0));
}

static int close_display(ID3D11DeviceContext *ctx) {
    UINT frames;
    int ok = SUCCEEDED(IDXGISwapChain_GetLastPresentCount(display.chain, &frames)) && frames == 4;
    ID3D11DeviceContext_ClearState(ctx);
    for (UINT i = 0; i < 4; ++i)
        ID3D11ShaderResourceView_Release(display.mips[i]);
    ID3D11SamplerState_Release(display.point);
    ID3D11Buffer_Release(display.vb);
    ID3D11InputLayout_Release(display.input);
    ID3D11PixelShader_Release(display.pixel);
    ID3D11VertexShader_Release(display.vertex);
    ID3D11RenderTargetView_Release(display.rtv);
    IDXGISwapChain_Release(display.chain);
    return ok;
}
