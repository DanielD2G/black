#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include <string.h>
#include "shaders.h"

// The CPU rewrites the same resources each frame while the GPU may still be
// drawing the previous one. Every frame must keep what it recorded.
#define RES(p) ((ID3D11Resource *)(p))
enum { SIDE = 16, FRAMES = 24, STRIDE = 24, VERTICES = 6 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;

static UINT paint(UINT frame) {
    return 0xff000000u | (frame * 9 + 20) | (255 - frame * 7) << 8 | (frame & 3) * 80 << 16;
}

static void quad(float out[VERTICES][6], UINT frame, float depth) {
    static const float corner[VERTICES][2] = {{0, 1}, {1, 1}, {1, 0}, {1, 0}, {0, 0}, {0, 1}};
    for (UINT i = 0; i < VERTICES; ++i) {
        float x = corner[i][0] + (frame & 1 ? 0 : -1);
        const float v[6] = {x, corner[i][1] * 2 - 1, depth, 1, corner[i][0], 1 - corner[i][1]};
        for (UINT j = 0; j < 6; ++j)
            out[i][j] = v[j];
    }
}

static HRESULT query(D3D11_QUERY kind, ID3D11Query **out) {
    D3D11_QUERY_DESC desc = {kind, 0};
    return ID3D11Device_CreateQuery(dev, &desc, out);
}

static HRESULT ready(ID3D11Query *q, void *data, UINT size) {
    ULONGLONG start = GetTickCount64();
    HRESULT hr;
    while ((hr = ID3D11DeviceContext_GetData(ctx, (ID3D11Asynchronous *)q, data, size, 0)) == S_FALSE &&
           GetTickCount64() - start < 2000)
        Sleep(1);
    return hr;
}
#define END(q) ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)(q))

uint64_t entry(void) {
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    ID3D11Texture2D *back, *target, *depth, *image, *history, *stage;
    ID3D11RenderTargetView *screen, *rtv;
    ID3D11DepthStencilView *dsv;
    ID3D11ShaderResourceView *srv;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &screen)))
        return 1;
    D3D11_TEXTURE2D_DESC color = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    D3D11_TEXTURE2D_DESC z = color, texel = color, wide = color, read;
    z.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
    z.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    texel.Width = texel.Height = 1;
    texel.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    wide.Width = SIDE * FRAMES;
    read = wide;
    read.BindFlags = 0;
    read.Usage = D3D11_USAGE_STAGING;
    read.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &color, NULL, &target)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &texel, NULL, &image)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &wide, NULL, &history)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &read, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(image), NULL, &srv)))
        return 2;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    D3D11_BUFFER_DESC moving = {.ByteWidth = VERTICES * STRIDE, .Usage = D3D11_USAGE_DYNAMIC,
        .BindFlags = D3D11_BIND_VERTEX_BUFFER, .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    D3D11_BUFFER_DESC updated = {.ByteWidth = VERTICES * STRIDE, .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    ID3D11SamplerState *sampler;
    ID3D11Buffer *near_quad, *far_quad;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &moving, NULL, &near_quad)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &updated, NULL, &far_quad)))
        return 3;
    // Queries appear after the first frames, so a frame without any precedes one that has them.
    ID3D11Query *event[FRAMES], *start[FRAMES], *stop[FRAMES];
    for (UINT i = 0; i < FRAMES; ++i)
        if (FAILED(query(D3D11_QUERY_EVENT, &event[i])) || FAILED(query(D3D11_QUERY_TIMESTAMP, &start[i])) ||
            FAILED(query(D3D11_QUERY_TIMESTAMP, &stop[i])))
            return 4;
    UINT stride = STRIDE, offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        int timed = frame % 8 > 2;
        if (timed)
            END(start[frame]);
        // The clear color would show if the far quad covered it, or if depth kept the last frame.
        const FLOAT zero[4] = {0}, white[4] = {1, 1, 1, 1};
        UINT pixel = paint(frame);
        float vertices[VERTICES][6];
        D3D11_MAPPED_SUBRESOURCE map;
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
        if (frame & 2) {
            ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, .5f, 0);
        } else {
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, .5f, 0);
            ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, white);
#ifdef CLEAR_BURST
            if (frame >= 2)
#endif
                ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        }
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(image), 0, NULL, &pixel, 4, 0);
        quad(vertices, frame + 1, .75f);
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(far_quad), 0, NULL, vertices, 0, 0);
        ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &far_quad, &stride, &offset);
        ID3D11DeviceContext_Draw(ctx, VERTICES, 0);
#ifdef CLEAR_BURST
        // Exceed the command ring without another draw, first in a short
        // pass and then with the recorder running. The far quad fails depth.
        if (frame < 2) {
            if (frame)
                for (UINT i = 1; i < 128; ++i)
                    ID3D11DeviceContext_Draw(ctx, VERTICES, 0);
            // Only the last clear restores the expected background.
            for (UINT i = 0; i < 75999; ++i)
                ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, white);
            ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        }
#endif
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(near_quad), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
            return 5;
        quad(vertices, frame, .25f);
        memcpy(map.pData, vertices, sizeof(vertices));
        ID3D11DeviceContext_Unmap(ctx, RES(near_quad), 0);
        ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &near_quad, &stride, &offset);
        ID3D11DeviceContext_Draw(ctx, VERTICES, 0);
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(history), 0, frame * SIDE, 0, 0, RES(target), 0, NULL);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &screen, NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, screen, white);
        if (timed)
            END(stop[frame]);
        END(event[frame]);
        // A poll can submit the frame before Present does.
        BOOL done;
        if (frame % 3 && FAILED(ID3D11DeviceContext_GetData(ctx, (ID3D11Asynchronous *)event[frame], &done, 4, 0)))
            return 6;
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 7;
        if (frame > 3 && ready(event[frame - 2], &done, 4) != S_OK)
            return 8;
    }
    UINT64 last = 0;
    for (UINT i = 0; i < FRAMES; ++i) {
        UINT64 a, b;
        if (i % 8 <= 2)
            continue;
        if (ready(start[i], &a, 8) != S_OK || ready(stop[i], &b, 8) != S_OK)
            return 9;
        if (!b || b < a || a < last)
            return 0x900 + i;
        last = b;
    }
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(history));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 10;
    for (UINT frame = 0; frame < FRAMES; ++frame)
        for (UINT y = 0; y < SIDE; ++y)
            for (UINT x = 0; x < SIDE; ++x) {
                UINT got = *(const UINT *)((const BYTE *)map.pData + y * map.RowPitch + (frame * SIDE + x) * 4);
                UINT want = (x >= SIDE / 2) == (frame & 1) ? paint(frame) : 0;
                if (got != want)
                    return 0x8000000000000000ull | (uint64_t)frame << 48 | (uint64_t)y << 40 | (uint64_t)x << 32 | got;
            }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return 0x1f111f11;
}
