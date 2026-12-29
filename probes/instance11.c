#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

static const uint16_t indices[] = {65535, 2, 3, 4, 5, 6, 7};
#ifdef BLACK_GRID
#define VERTEX grid_vs
static const float quad[][4] = {
    {0}, {0, 0, 0, 1}, {1.f / 32, 0, 0, 1}, {1.f / 32, -1.f / 32, 0, 1},
    {1.f / 32, -1.f / 32, 0, 1}, {0, -1.f / 32, 0, 1}, {0, 0, 0, 1},
};
static float instances[4097][4];
#else
#define VERTEX instance_vs
static const float quad[][4] = {
    {0}, {-1, 1, 0, 1}, {0, 1, 0, 1},  {0, -1, 0, 1},
    {0, -1, 0, 1}, {-1, -1, 0, 1}, {-1, 1, 0, 1},
};
// Red, green, horizontal translation and alpha. The vertex shader supplies blue from SV_InstanceID.
static const float instances[][4] = {
    {0}, {0}, {1, 0, 0, 1}, {0, 1, 1, 1}, {0, 1, 0, 1}, {1, 0, 1, 1},
};
#endif
#ifndef BLACK_STEP
#define BLACK_STEP 1
#endif
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, D3D11_INPUT_PER_INSTANCE_DATA, BLACK_STEP},
};

static HRESULT buffer(ID3D11Device *dev, ID3D11Buffer **out, UINT bind, const void *bytes, UINT size) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .Usage = D3D11_USAGE_IMMUTABLE, .BindFlags = bind};
    D3D11_SUBRESOURCE_DATA data = {bytes, 0, 0};
    return ID3D11Device_CreateBuffer(dev, &desc, &data, out);
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 64,
                                 .Height = 64,
                                 .MipLevels = 1,
                                 .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                 .SampleDesc = {1, 0},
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
    if (FAILED(ID3D11Device_CreateVertexShader(dev, VERTEX, sizeof(VERTEX), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, instance_ps, sizeof(instance_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, VERTEX, sizeof(VERTEX), &input)))
        return 4;
#ifdef BLACK_GRID
    for (unsigned i = 0; i < 4096; ++i) {
        unsigned x = i % 64, y = i / 64;
        instances[i + 1][0] = x / 32.f - 1;
        instances[i + 1][1] = 1 - y / 32.f;
        instances[i + 1][2] = (x ^ y) & 1;
        instances[i + 1][3] = (x >> 1 ^ y) & 1;
    }
#endif
    ID3D11Buffer *streams[2], *ib;
    if (FAILED(buffer(dev, &streams[0], D3D11_BIND_VERTEX_BUFFER, quad, sizeof(quad))) ||
        FAILED(buffer(dev, &streams[1], D3D11_BIND_VERTEX_BUFFER, instances, sizeof(instances))) ||
        FAILED(buffer(dev, &ib, D3D11_BIND_INDEX_BUFFER, indices, sizeof(indices))))
        return 5;
    UINT strides[] = {16, 16}, offsets[] = {0, 16};
    D3D11_VIEWPORT vp = {0, 0, 64, 32, 0, 1};
    const float clear[] = {0, 0, 0, 0};
    ID3D11DeviceContext_DrawInstanced(ctx, 3, 0, 0, UINT32_MAX);
    ID3D11DeviceContext_DrawIndexedInstanced(ctx, 0, 7, 0, -1, UINT32_MAX);
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, streams, strides, offsets);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
    D3D11_MAPPED_SUBRESOURCE map;
#ifdef BLACK_GRID
    vp.Height = 64;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_DrawInstanced(ctx, 6, 1, 1, 0);
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 7;
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
    LARGE_INTEGER start, stop;
    QueryPerformanceCounter(&start);
    for (unsigned first = 0; first < 4096; first += BLACK_GRID)
        ID3D11DeviceContext_DrawInstanced(ctx, 6, BLACK_GRID, 1, first);
#else
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_DrawInstanced(ctx, 6, 2 * BLACK_STEP, 1, 1);
    vp.TopLeftY = 32;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
#if defined(BLACK_OOB)
    ID3D11DeviceContext_DrawIndexedInstanced(ctx, 6, 2, 1, -1, 4);
#elif defined(BLACK_OVERFLOW)
    ID3D11DeviceContext_DrawInstanced(ctx, 6, 2, 1, UINT32_MAX);
#else
    ID3D11DeviceContext_DrawIndexedInstanced(ctx, 6, 2 * BLACK_STEP, 1, -1, 3);
#endif
#endif
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 6;
#ifdef BLACK_GRID
    QueryPerformanceCounter(&stop);
#else
    static const uint32_t expected[] = {BLACK_STEP == 1 ? 0xff0000ff : 0xffff00ff, 0xffffff00,
                                        BLACK_STEP == 1 ? 0xff00ff00 : 0xffffff00, 0xffff00ff};
#endif
    unsigned verified = 0;
    for (unsigned y = 0; y < 64; ++y) {
        const uint32_t *row = (const uint32_t *)((const uint8_t *)map.pData + y * map.RowPitch);
        for (unsigned x = 0; x < 64; ++x) {
#ifdef BLACK_GRID
            uint32_t color = 0xff000000 | (((x ^ y) & 1) * 255) | (((x >> 1 ^ y) & 1) * 0xff00);
#else
            uint32_t color = expected[2 * (y / 32) + x / 32];
#endif
            if (row[x] != color)
                return 0xe0000000u | verified;
            ++verified;
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
#ifdef BLACK_GRID
    return (0xd11aull << 48) | (stop.QuadPart - start.QuadPart);
#else
    return verified;
#endif
}
