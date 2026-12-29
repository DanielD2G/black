#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include <string.h>
#include "shaders.h"
#include "frame_timer.h"
#include "sprite_grid.h"

static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
static const FLOAT clear[] = {0, 0, 0, 1};

uint64_t entry(void) {
    FrameTimer timer = {0};
    begin_probe(&timer);
    prepare();
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    ID3D11Texture2D *target;
    ID3D11RenderTargetView *rtv;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv)))
        return 1;

    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(poses[0]), .Usage = D3D11_USAGE_DYNAMIC,
        .BindFlags = D3D11_BIND_VERTEX_BUFFER, .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &buffer, NULL, &vb)))
        return 2;

#ifdef GPU_ALPHA
    enum { COUNT = TEXTURES };
#else
    enum { COUNT = 4 };
#endif
    ID3D11ShaderResourceView *views[COUNT];
    D3D11_TEXTURE2D_DESC texture = {.Width = 2, .Height = 2, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    for (UINT i = 0; i < COUNT; ++i) {
        ID3D11Texture2D *tex;
#ifdef GPU_ALPHA
        UINT pixels[] = {sprite_texel(i, 0, 0), sprite_texel(i, 1, 0),
                         sprite_texel(i, 0, 1), sprite_texel(i, 1, 1)};
#else
        UINT red = 48 * (i + 1);
        UINT pixels[] = {0xff000000 | red, 0xff00ff00 | red, 0xffff0000 | red, 0xffffff00 | red};
#endif
        D3D11_SUBRESOURCE_DATA data = {.pSysMem = pixels, .SysMemPitch = 8};
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &texture, &data, &tex)) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)tex, NULL, &views[i])))
            return 3;
        ID3D11Texture2D_Release(tex);
    }
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER,
        .MaxAnisotropy = 1, .MaxLOD = 16};
    ID3D11BlendState *mask;
    D3D11_BLEND_DESC blend = {.RenderTarget[0] = {
#ifdef GPU_ALPHA
        TRUE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}};
#else
        FALSE, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_OP_ADD,
        D3D11_COLOR_WRITE_ENABLE_RED | D3D11_COLOR_WRITE_ENABLE_GREEN}};
#endif
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)) ||
        FAILED(ID3D11Device_CreateBlendState(dev, &blend, &mask)))
        return 4;

    UINT stride = sizeof(Vertex), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
#ifdef GPU_ALPHA
    ID3D11DeviceContext_OMSetBlendState(ctx, mask, NULL, ~0u);
#endif
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)vb, 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
            return 5;
        memcpy(map.pData, poses[frame & 1], sizeof(poses[0]));
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)vb, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
        for (UINT row = 0; row < ROWS; ++row) {
#ifndef GPU_ALPHA
            ID3D11DeviceContext_OMSetBlendState(ctx, (row + frame) & 1 ? mask : NULL, NULL, ~0u);
#endif
            for (UINT col = 0; col < COLS; ++col) {
                ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &views[(row * COLS + col + frame) % COUNT]);
                ID3D11DeviceContext_Draw(ctx, VERTS, (row * COLS + col) * VERTS);
            }
        }
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 6;
        if (!frame)
            first_present(&timer);
    }
    return finish_probe(&timer, chain);
}
