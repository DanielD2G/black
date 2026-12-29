#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#ifndef BLACK_EXTENT_CASE
#define BLACK_EXTENT_CASE 7
#endif
enum { SIDE = 64, MAX_BYTES = 65536 };
enum { MAPPED, INITIAL, UPDATED, FRESH, NEVER_MAPPED, UNBOUND };

static float values[MAX_BYTES / 4] = {1, 0, 0, 1, 0, 1, 0, 0};
static const struct { UINT size, how; } draws[] = {
    {32, MAPPED}, {48, INITIAL}, {256, UPDATED}, {65536, MAPPED},
    {4096, MAPPED}, {64, INITIAL}, {32, MAPPED},
#if BLACK_EXTENT_CASE == 6 || BLACK_EXTENT_CASE == 7
    {16, UPDATED},
#endif
#if BLACK_EXTENT_CASE == 1 || BLACK_EXTENT_CASE == 7
    {16, MAPPED},
#endif
#if BLACK_EXTENT_CASE == 2 || BLACK_EXTENT_CASE == 7
    {32, FRESH},
#endif
#if BLACK_EXTENT_CASE == 3 || BLACK_EXTENT_CASE == 7
    {32, NEVER_MAPPED},
#endif
#if BLACK_EXTENT_CASE == 4 || BLACK_EXTENT_CASE == 7
    {16, INITIAL},
#endif
#if BLACK_EXTENT_CASE == 5 || BLACK_EXTENT_CASE == 7
    {32, UNBOUND},
#endif
};

#define REQUIRE(cond) do { if (!(cond)) return __LINE__; } while (0)
#define OK(hr) REQUIRE(SUCCEEDED(hr))

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    OK(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
        D3D11_SDK_VERSION, &dev, NULL, &ctx));
    ID3D11Texture2D *target, *staging;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    OK(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target));
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    OK(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging));
    ID3D11RenderTargetView *rtv;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps[3];
    OK(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv));
    OK(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs));
    OK(ID3D11Device_CreatePixelShader(dev, extent11_1_ps, sizeof(extent11_1_ps), NULL, &ps[0]));
    OK(ID3D11Device_CreatePixelShader(dev, extent11_0_ps, sizeof(extent11_0_ps), NULL, &ps[1]));
    OK(ID3D11Device_CreatePixelShader(dev, uniform_ps, sizeof(uniform_ps), NULL, &ps[2]));
    D3D11_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    const float clear[] = {1, 0, 1, 1};
    UINT reads = 0;
    for (UINT i = 0; i < sizeof(draws)/sizeof(draws[0]); ++i) {
        UINT size = draws[i].size, how = draws[i].how;
        int dynamic = how == MAPPED || how == NEVER_MAPPED;
        D3D11_BUFFER_DESC bd = {.ByteWidth = size, .BindFlags = D3D11_BIND_CONSTANT_BUFFER,
            .Usage = dynamic ? D3D11_USAGE_DYNAMIC : D3D11_USAGE_DEFAULT,
            .CPUAccessFlags = dynamic ? D3D11_CPU_ACCESS_WRITE : 0};
        ID3D11Buffer *buffer = NULL;
        D3D11_MAPPED_SUBRESOURCE map;
        values[0] = 1;
        values[2] = 0;
        D3D11_SUBRESOURCE_DATA init = {.pSysMem = values};
        if (how != UNBOUND)
            OK(ID3D11Device_CreateBuffer(dev, &bd, how == INITIAL ? &init : NULL, &buffer));
        ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &buffer);
        if (size == 16 && how == UPDATED) {
            // No readback between draws. The second shader grows the same in-flight buffer.
            D3D11_VIEWPORT part = {0, 0, SIDE / 2, SIDE, 0, 1};
            ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
            for (UINT n = 0; n < 3; ++n) {
                if (n < 2) {
                    values[0] = n ? 0 : 1;
                    values[2] = n ? 1 : 0;
                    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)buffer, 0, NULL, values, 0, 0);
                }
                ID3D11DeviceContext_RSSetViewports(ctx, 1, &part);
                ID3D11DeviceContext_PSSetShader(ctx, ps[2 - n], NULL, 0);
                ID3D11DeviceContext_Draw(ctx, 3, 0);
                part.TopLeftX += part.Width;
                part.Width = SIDE / 4;
            }
            ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
            ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
            OK(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map));
            for (UINT y = 0; y < SIDE; ++y) {
                const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
                for (UINT x = 0; x < SIDE; ++x)
                    if (row[x] != (x < SIDE / 2 ? 0xff0000ffu : x < SIDE * 3 / 4 ? 0xffff0000u : 0))
                        return 0xed000000u | (y * SIDE + x);
            }
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
            ++reads;
        }
        int fresh = how == FRESH || how == NEVER_MAPPED;
        UINT passes = fresh || size == 16 ? 2 : 1;
        for (UINT pass = 0; pass < passes; ++pass) {
            values[0] = pass ? 0 : 1;
            values[2] = pass ? 1 : 0;
            if (dynamic && (!fresh || pass)) {
                OK(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, &map));
                volatile float *p = map.pData;
                for (UINT n = 0; n < size / 4; ++n)
                    p[n] = values[n];
                ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)buffer, 0);
            } else if (how == UPDATED || pass) {
                ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)buffer, 0, NULL, values, 0, 0);
            }
            // Fresh contents use Black's deterministic initialization policy.
            int empty = (fresh && !pass) || how == UNBOUND;
            UINT head = empty ? 0 : pass ? 0xffff0000u : 0xff0000ffu;
            UINT tail = empty || size == 16 ? 0 : 0x0000ff00u;
            for (UINT shader = 0; shader < 3; ++shader) {
                ID3D11DeviceContext_PSSetShader(ctx, ps[shader], NULL, 0);
                ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
                ID3D11DeviceContext_Draw(ctx, 3, 0);
                ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
                OK(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map));
                for (UINT y = 0; y < SIDE; ++y) {
                    const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
                    for (UINT x = 0; x < SIDE; ++x)
                        if (row[x] != (shader ? head : tail))
                            return 0xee000000u | (reads << 16) | (y * SIDE + x);
                }
                ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
                ++reads;
            }
        }
        ID3D11Buffer *none = NULL;
        ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &none);
        if (buffer)
            ID3D11Buffer_Release(buffer);
    }
    for (UINT i = 0; i < 3; ++i)
        ID3D11PixelShader_Release(ps[i]);
    ID3D11VertexShader_Release(vs);
    ID3D11Texture2D_Release(staging);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd3110000u | reads;
}
