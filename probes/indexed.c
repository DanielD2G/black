#define COBJMACROS
#include <d3d11.h>
#include <stddef.h>
#include <stdint.h>
#include "shaders.h"

_Static_assert(offsetof(ID3D11DeviceContextVtbl, DrawIndexed) == 12 * 8, "DrawIndexed ABI");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, IASetIndexBuffer) == 19 * 8, "IASetIndexBuffer ABI");

static const float positions[][4] = {{0, 0, 0, 0},  {-1, 1, 0, 1},  {1, 1, 0, 1},
                                     {1, -1, 0, 1}, {-1, -1, 0, 1}, {-1, 1, 0, 1},
                                     {1, 1, 0, 1},  {1, -1, 0, 1},  {-1, -1, 0, 1}};
static const float padded[][5] = {{0, 0, 0, 0, 0},   {-1, 1, 0, 1, 99},  {1, 1, 0, 1, 99},
                                  {1, -1, 0, 1, 99}, {-1, -1, 0, 1, 99}, {-1, 1, 0, 1, 99},
                                  {1, 1, 0, 1, 99},  {1, -1, 0, 1, 99},  {-1, -1, 0, 1, 99}};
static const uint16_t small[] = {65535, 65535, 1, 2, 3, 3, 4, 1};
static const uint32_t large[] = {UINT32_MAX, UINT32_MAX, 0, 1, 2, 2, 3, 0};
#ifdef BLACK_INVALID_INDEX
static const uint32_t patch[] = {4, 5, 6, 6, 8, 4};
#else
static const uint32_t patch[] = {4, 5, 6, 6, 7, 4};
#endif
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 1, 0, D3D11_INPUT_PER_VERTEX_DATA, 0}};
static const uint32_t colors[] = {0xff0412e0, 0xff17b340, 0xffdd8122, 0xff9355fd};
static const float factors[] = {1, 1, 1, 1};
static const float identity[] = {0, 0, 0, 0, 1, 1, 1, 1};

static ID3D11Buffer *buffer(ID3D11Device *dev, UINT usage, UINT flags, UINT size, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size,
                              .Usage = usage,
                              .BindFlags = flags,
                              .CPUAccessFlags =
                                  usage == D3D11_USAGE_DYNAMIC ? D3D11_CPU_ACCESS_WRITE : 0};
    D3D11_SUBRESOURCE_DATA initial = {data, 0, 0};
    ID3D11Buffer *out;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &desc, data ? &initial : NULL, &out)))
        return NULL;
    return out;
}

static int coordinates(ID3D11DeviceContext *ctx, ID3D11Buffer *uv, int flip) {
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)uv, 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
        return 0;
    float *dst = map.pData;
    dst[0] = dst[1] = 0;
    for (unsigned i = 0; i < 8; ++i) {
        int right = (i & 3) == 1 || (i & 3) == 2;
        int bottom = ((i & 2) != 0) ^ (i >= 4);
        dst[2 + i * 2] = right ^ flip ? 1 : 0;
        dst[3 + i * 2] = bottom ? 1 : 0;
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)uv, 0);
    return 1;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *readback, *texture;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 96,
                                 .Height = 64,
                                 .MipLevels = 1,
                                 .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                 .SampleDesc = {1, 0},
                                 .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    desc.Usage = D3D11_USAGE_STAGING;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &readback)))
        return 3;
    desc.Width = desc.Height = 2;
    desc.Usage = D3D11_USAGE_IMMUTABLE;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.CPUAccessFlags = 0;
    D3D11_SUBRESOURCE_DATA pixels = {colors, 8, 0};
    ID3D11ShaderResourceView *srv;
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC point = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
                                .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .ComparisonFunc = D3D11_COMPARISON_NEVER,
                                .MaxLOD = D3D11_FLOAT32_MAX};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &pixels, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)texture, NULL, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &point, &sampler)))
        return 4;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *layout;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, material_ps, sizeof(material_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, material_vs, sizeof(material_vs),
                                              &layout)))
        return 5;
    ID3D11Buffer *pos =
        buffer(dev, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, sizeof(positions), positions);
    ID3D11Buffer *pad =
        buffer(dev, D3D11_USAGE_IMMUTABLE, D3D11_BIND_VERTEX_BUFFER, sizeof(padded), padded);
    ID3D11Buffer *uv =
        buffer(dev, D3D11_USAGE_DYNAMIC, D3D11_BIND_VERTEX_BUFFER, 9 * 2 * sizeof(float), NULL);
    ID3D11Buffer *shorts =
        buffer(dev, D3D11_USAGE_IMMUTABLE, D3D11_BIND_INDEX_BUFFER, sizeof(small), small);
    ID3D11Buffer *ints =
        buffer(dev, D3D11_USAGE_DEFAULT, D3D11_BIND_INDEX_BUFFER, sizeof(large), large);
    ID3D11Buffer *vert =
        buffer(dev, D3D11_USAGE_IMMUTABLE, D3D11_BIND_CONSTANT_BUFFER, sizeof(factors), factors);
    ID3D11Buffer *frag =
        buffer(dev, D3D11_USAGE_IMMUTABLE, D3D11_BIND_CONSTANT_BUFFER, sizeof(identity), identity);
    if (!pos || !pad || !uv || !shorts || !ints || !vert || !frag)
        return 6;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &vert);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &frag);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    unsigned checked = 0;
    for (int pass = 0; pass < 3; ++pass) {
        if (pass)
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ints, 0, NULL, large, 0, 0);
        const float dark[] = {0, 0, 0, 1};
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, dark);
        for (int tile = 0; tile < 6; ++tile) {
            int wide = tile == 2 || tile == 3;
            ID3D11Buffer *streams[] = {wide ? pad : pos, uv};
            UINT strides[] = {wide ? 20 : 16, 8}, offsets[] = {wide ? 0 : 16, wide ? 0 : 8};
            if (!coordinates(ctx, uv, (pass + tile) & 1))
                return 7;
            ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, streams, strides, offsets);
            if (tile == 3) {
                D3D11_BOX box = {8, 0, 0, 32, 1, 1};
                ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ints, 0, &box, patch, 0,
                                                      0);
            }
            ID3D11DeviceContext_IASetIndexBuffer(ctx, wide ? ints : shorts,
                                                 wide ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT,
                                                 wide ? 4 : 2);
            D3D11_VIEWPORT viewport = {
                (float)((tile % 3) * 32), (float)((tile / 3) * 32), 32, 32, 0, 1};
            ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
            if (tile < 2) {
                ID3D11DeviceContext_DrawIndexed(ctx, 3, 1, -1);
                ID3D11DeviceContext_DrawIndexed(ctx, 3, 4, -1);
            } else {
                ID3D11DeviceContext_DrawIndexed(ctx, 6, 1, wide ? 1 : tile == 5 ? 3 : -1);
            }
        }
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)readback, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(
                ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)readback, 0, D3D11_MAP_READ, 0, &map)))
            return 8;
        for (int y = 0; y < 64; ++y) {
            const uint32_t *line = (const uint32_t *)((const uint8_t *)map.pData + y * map.RowPitch);
            for (int x = 0; x < 96; ++x) {
                int tile = (y >> 5) * 3 + (x >> 5);
                int right = ((x >> 4) & 1) ^ ((pass + tile) & 1);
                int bottom = ((y >> 4) & 1) ^ (tile == 3 || tile == 5);
                if (line[x] != colors[bottom * 2 + right])
                    return 0x80000000u | (pass << 16) | (y << 8) | x;
                ++checked;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)readback, 0);
    }
    ID3D11Buffer_Release(pos);
    ID3D11Buffer_Release(pad);
    ID3D11Buffer_Release(uv);
    ID3D11Buffer_Release(shorts);
    ID3D11Buffer_Release(ints);
    ID3D11Buffer *empty[2] = {NULL, NULL};
    UINT zeros[2] = {0, 0};
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, empty, zeros, zeros);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, NULL, DXGI_FORMAT_UNKNOWN, 0);
    ID3D11Buffer_Release(vert);
    ID3D11Buffer_Release(frag);
    ID3D11ShaderResourceView_Release(srv);
    ID3D11SamplerState_Release(sampler);
    ID3D11InputLayout_Release(layout);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(texture);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(readback);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return checked;
}
