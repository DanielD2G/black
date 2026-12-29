#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include <stddef.h>
#include "shaders.h"
#ifdef BLACK_GATHER
#define material_ps gather_ps
#endif
#ifdef BLACK_VARYING
#define material_vs varying_vs
#define material_ps varying_ps
#endif
#ifdef BLACK_CUBE_SHADER
#define material_ps cube_ps
static const uint32_t faces[6] = {
    0xff1f325b, 0xffed1604, 0xff020fa0, 0xff12541b, 0xffff6400, 0xff33aacc};
static const float directions[6][8] = {
    {1, 0, 0}, {-1, 0, 0}, {0, 1, 0}, {0, -1, 0}, {0, 0, 1}, {0, 0, -1}};
enum { PASSES = 6 };
#elif defined(BLACK_DERIVATIVE)
#define material_ps derivative_ps
enum { PASSES = 1 };
#elif defined(BLACK_FACE)
#define material_ps front_face_ps
enum { PASSES = 2 };
#elif defined(BLACK_SEARCH)
#define material_ps search_ps
enum { PASSES = 1 };
#elif defined(BLACK_EDGE_WALK)
#define material_ps edge_walk_ps
enum { PASSES = 3 };
static const float steps[PASSES][8] = {{0.0625f, 0.0625f}, {1.f/2048, 1.f/2048}, {0}};
#elif defined(BLACK_FETCH_VIEWS)
#define material_ps fetch_views_ps
enum { PASSES = 5 };
#elif defined(BLACK_FETCH)
#define material_ps fetch_ps
enum { PASSES = 1 };
#else
enum { PASSES = 3 };
#endif

#define SLOT(type, function, slot)                                                                     \
    _Static_assert(offsetof(type##Vtbl, function) == (slot) * 8, #function)
SLOT(ID3D11Device, CreateShaderResourceView, 7);
SLOT(ID3D11Device, CreateSamplerState, 23);
SLOT(ID3D11DeviceContext, VSSetConstantBuffers, 7);
SLOT(ID3D11DeviceContext, PSSetShaderResources, 8);
SLOT(ID3D11DeviceContext, PSSetSamplers, 10);
SLOT(ID3D11DeviceContext, PSSetConstantBuffers, 16);
SLOT(ID3D11DeviceContext, VSSetShaderResources, 25);
SLOT(ID3D11DeviceContext, VSSetSamplers, 26);
SLOT(ID3D11DeviceContext, UpdateSubresource, 48);

static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0},   {1, -1, 0, 1, 1, 1},
#ifdef BLACK_FACE
    {1, -1, 0, 1, 1, 1}, {-1, 1, 0, 1, 0, 0}, {-1, -1, 0, 1, 0, 1},
#else
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0},
#endif
};
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
};
static const float identity[8] = {0, 0, 0, 0, 1, 1, 1, 1};
static const float tint[8] = {0.125f, 0.25f, 0, 0, 0.5f, 0.25f, 0.75f, 1};
static const uint32_t gradient[4] = {0xff400000, 0xff400080, 0xff408000, 0xff408080};
static uint32_t pixels[8][11];
static uint32_t patch[3][6];

static inline int ramp(int p) {
    int q = p * 4 - 62;
    return q < 0 ? 0 : q > 128 ? 128 : q;
}
static inline int close_channel(int actual, int expected) {
    return actual >= expected - 1 && actual <= expected + 1;
}
static int scale(ID3D11DeviceContext *ctx, ID3D11Buffer *vs_data, float factor) {
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)vs_data, 0, D3D11_MAP_WRITE_DISCARD, 0,
                                       &map)))
        return 0;
    float *v = map.pData;
    v[0] = factor;
    v[1] = factor;
    v[2] = 1;
    v[3] = 1;
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)vs_data, 0);
    return 1;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging, *images[2];
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = 64,
                                 .Height = 64,
                                 .MipLevels = 1,
                                 .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                 .SampleDesc = {1, 0},
                                 .Usage = D3D11_USAGE_DEFAULT,
                                 .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 3;
    for (int y = 0; y < 8; ++y)
        for (int x = 0; x < 8; ++x)
            pixels[y][x] = 0xff000000u | (x * 24) | (y * 28 << 8) | ((x + 2 * y) * 8 << 16);
#ifdef BLACK_EDGE_WALK
    for (int y = 0; y < 8; ++y)
        for (int x = 0; x < 8; ++x)
            pixels[y][x] = y == 1 || y == 6 ? 0xff : x == 2 || x == 5 ? 0 : 0xff00;
#endif
    for (int y = 0; y < 3; ++y)
        for (int x = 0; x < 4; ++x)
            patch[y][x] = 0xff602080u + (x * 4) + (y * 12 << 8);
    ID3D11ShaderResourceView *views[2];
    ID3D11SamplerState *samplers[2];
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.CPUAccessFlags = 0;
    for (int i = 0; i < 2; ++i) {
#ifdef BLACK_CUBE_SHADER
        desc.Width = desc.Height = 1;
        desc.ArraySize = 6;
        desc.MiscFlags = D3D11_RESOURCE_MISC_TEXTURECUBE;
        desc.Usage = D3D11_USAGE_IMMUTABLE;
        D3D11_SUBRESOURCE_DATA source[6];
        for (int face = 0; face < 6; ++face)
            source[face] = (D3D11_SUBRESOURCE_DATA){&faces[face], 4, 0};
        D3D11_SHADER_RESOURCE_VIEW_DESC srv = {
            .Format = desc.Format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBE, .TextureCube = {0, 1}};
#else
#ifdef BLACK_FETCH_VIEWS
        static const float rgba[] = {0.125f, 0.25f, 0.f, 0.25f};
        desc.Width = desc.Height = 1;
        desc.Format = i ? DXGI_FORMAT_R32_FLOAT : DXGI_FORMAT_R32G32B32A32_FLOAT;
        desc.Usage = D3D11_USAGE_IMMUTABLE;
        D3D11_SUBRESOURCE_DATA source[] = {{rgba, i ? 4 : 16, 0}};
#else
        desc.Width = desc.Height = i ? 2 : 8;
        desc.Usage = i ? D3D11_USAGE_IMMUTABLE : D3D11_USAGE_DEFAULT;
        D3D11_SUBRESOURCE_DATA source[] = {{i ? (const void *)gradient : (const void *)pixels,
                                       i ? 8 : sizeof(pixels[0]), 0}};
#endif
        D3D11_SHADER_RESOURCE_VIEW_DESC srv = {
            .Format = desc.Format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
#endif
        D3D11_SAMPLER_DESC filter = {.Filter = i ? D3D11_FILTER_MIN_MAG_MIP_LINEAR
                                                 : D3D11_FILTER_MIN_MAG_MIP_POINT,
                                     .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP,
                                     .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
                                     .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP,
                                     .ComparisonFunc = D3D11_COMPARISON_NEVER,
                                     .MaxLOD = D3D11_FLOAT32_MAX};
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, source, &images[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)images[i],
                                                         i ? &srv : NULL, &views[i])) ||
            FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &samplers[i])))
            return 4;
    }
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, material_ps, sizeof(material_ps), NULL, &ps)) ||
        FAILED(
            ID3D11Device_CreateInputLayout(dev, layout, 2, material_vs, sizeof(material_vs), &input)))
        return 5;
    ID3D11Buffer *vb, *vs_data, *ps_data;
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad),
                               .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_BUFFER_DESC vs_desc = {.ByteWidth = 16,
                                 .Usage = D3D11_USAGE_DYNAMIC,
                                 .BindFlags = D3D11_BIND_CONSTANT_BUFFER,
                                 .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    D3D11_BUFFER_DESC ps_desc = {
        .ByteWidth = 32, .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    D3D11_SUBRESOURCE_DATA vertex_data = {quad, 0, 0}, initial = {identity, 0, 0};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &verts, &vertex_data, &vb)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &vs_desc, NULL, &vs_data)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &ps_desc, &initial, &ps_data)))
        return 6;
    UINT stride = sizeof(quad[0]), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &vs_data);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &ps_data);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    const FLOAT clear[4] = {1, 0, 1, 1};
    unsigned verified = 0;
    for (int pass = 0; pass < PASSES; ++pass) {
#ifdef BLACK_FACE
        D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID,
                                        .CullMode = D3D11_CULL_NONE,
                                        .FrontCounterClockwise = pass,
                                        .DepthClipEnable = TRUE};
        ID3D11RasterizerState *state;
        if (FAILED(ID3D11Device_CreateRasterizerState(dev, &raster, &state)))
            return 10;
        ID3D11DeviceContext_RSSetState(ctx, state);
        ID3D11RasterizerState_Release(state);
#endif
        if (!scale(ctx, vs_data, 1))
            return 7;
#ifdef BLACK_FETCH_VIEWS
        // Replace one view at a time. Recreate it after unbinding to allow ID reuse.
        int single = pass == 1 || pass == 3;
        ID3D11ShaderResourceView *slots[2] = {NULL, NULL};
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 2, slots);
        ID3D11ShaderResourceView_Release(views[1]);
        if (FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)images[single],
                                                         NULL, &views[1])))
            return 11;
        slots[0] = views[pass < 3];
        slots[1] = views[pass >= 3];
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 2, slots);
#else
        int linear = pass == 1;
#ifdef BLACK_EDGE_WALK
        linear = 0;
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL,
                                              steps[pass], 0, 0);
#elif defined(BLACK_CUBE_SHADER)
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL,
                                              directions[pass], 0, 0);
#else
        if (linear)
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, identity, 0,
                                                  0);
        if (pass == 2)
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)images[0], 0, NULL, pixels,
                                                  sizeof(pixels[0]), 0);
#endif
        ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &views[linear]);
        ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &samplers[linear]);
#endif
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
#if !defined(BLACK_CUBE_SHADER) && !defined(BLACK_EDGE_WALK) && !defined(BLACK_FETCH_VIEWS)
        if (!pass) {
            D3D11_BOX box = {2, 1, 0, 6, 4, 1};
            if (!scale(ctx, vs_data, 0.5f))
                return 8;
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)images[0], 0, &box, patch,
                                                  sizeof(patch[0]), 0);
            ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)ps_data, 0, NULL, tint, 0, 0);
            ID3D11DeviceContext_Draw(ctx, 6, 0);
        }
#endif
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
            return 9;
        for (int y = 0; y < 64; ++y) {
            const uint8_t *line = (const uint8_t *)map.pData + y * map.RowPitch;
            for (int x = 0; x < 64; ++x) {
                const uint8_t *p = line + 4 * x;
#ifdef BLACK_FETCH_VIEWS
                // Both reads are outside in three quadrants. The missing alpha
                // of R32F must be zero there, and one inside the texture.
                int inside = x < 32 && y < 32;
                if (inside ? !close_channel(p[0], 64) || !close_channel(p[1], single ? 64 : 128) ||
                                 p[2] || !close_channel(p[3], single ? 255 : 128)
                           : *(const uint32_t *)p != 0)
                    return 0x86000000u | (pass << 16) | (y << 8) | x;
#elif defined(BLACK_CUBE_SHADER)
                if (*(const uint32_t *)p != faces[pass])
                    return 0x90000000u | (pass << 16) | (y << 8) | x;
#elif defined(BLACK_FACE)
                int front = (x >= y) ^ pass;
                int center = !pass && x >= 16 && x < 48 && y >= 16 && y < 48;
                int u = center ? (2 * x - 31) * 255 / 64 : (2 * x + 1) * 255 / 128;
                if (p[0] != front * 255 || p[1] != !front * 255 || !close_channel(p[2], u) ||
                    p[3] != 255)
                    return 0x84000000u | (pass << 16) | (y << 8) | x;
#elif defined(BLACK_EDGE_WALK)
                for (int ch = 0; ch < 4; ++ch) {
                    int vertical = ch >= 2, forward = ch & 1;
                    int pos = (vertical ? y : x) * 16 + 8;
                    int end = (vertical ? x : y) * 16 + 8;
                    int delta = pass == 0 ? 128 : pass == 1 ? 1 : 0;
                    while (delta && (forward ? pos < end : pos > end)) {
                        unsigned a = pos / 128;
                        unsigned color = vertical ? pixels[a][x / 8] : pixels[y / 8][a];
                        pos += forward ? delta : -delta;
                        if (color != (vertical ? 0xffu : 0xff00u))
                            break;
                    }
                    int expected = pos < 0 ? 0 : pos >= 1024 ? 255 : (pos * 255 + 512) / 1024;
                    if (!close_channel(p[ch], expected))
                        return 0x85000000u | (pass << 20) | (ch << 16) | (y << 8) | x;
                }
#elif defined(BLACK_SEARCH)
                int center = x >= 16 && x < 48 && y >= 16 && y < 48;
                int u = center ? (x - 16) / 4 : x / 8;
                int v = center ? (y - 16) / 4 : y / 8;
                int r = 0, g = 0, count = 0;
                if (y >= (center ? 24 : 16)) {
                    do {
                        if (u > 0)
                            --u;
                        uint32_t t = center && u >= 2 && u < 6 && v >= 1 && v < 4
                                         ? patch[v - 1][u - 2]
                                         : pixels[v][u];
                        r = t & 255;
                        g = (t >> 8) & 255;
                        ++count;
                    } while (count < 8 && r + g >= 128);
                }
                if (p[0] != r || p[1] != g || !close_channel(p[2], (255 * count + 4) / 8) ||
                    p[3] != 255)
                    return 0x83000000u | (y << 8) | x;
#elif defined(BLACK_GATHER)
                // Gather blue at the center, with the texture swizzle reversing the four taps.
                int center = !pass && x >= 16 && x < 48 && y >= 16 && y < 48;
                uint32_t expected = linear ? 0x40404040u : center ? 0x58606060u : 0x58605048u;
                if (*(const uint32_t *)p != expected)
                    return 0x8200000000000000ull | *(const uint32_t *)p;
#elif defined(BLACK_DERIVATIVE)
                int center = x >= 16 && x < 48 && y >= 16 && y < 48;
                if (!close_channel(p[0], center ? 128 : 64) || !close_channel(p[1], center ? 64 : 32) ||
                    p[2] != 0 || p[3] != 255)
                    return 0x81000000u | (y << 8) | x;
#else
                int r, g, b;
                if (linear) {
                    r = ramp(x);
                    g = ramp(y);
                    b = 64;
                } else {
                    int center = !pass && x >= 16 && x < 48 && y >= 16 && y < 48;
                    int u = center ? (x - 16) / 4 : x / 8;
                    int v = center ? (y - 16) / 4 : y / 8;
                    uint32_t texel = center && u >= 2 && u < 6 && v >= 1 && v < 4 ? patch[v - 1][u - 2]
                                                                                  : pixels[v][u];
                    r = texel & 255;
                    g = (texel >> 8) & 255;
                    b = (texel >> 16) & 255;
                    if (center) {
                        r = r / 2 + 32;
                        g = g / 4 + 64;
                        b = b * 3 / 4;
                    }
                }
                if (!close_channel(p[0], r) || !close_channel(p[1], g) || !close_channel(p[2], b) ||
                    p[3] != 255)
                    return 0x80000000u | (pass << 16) | (y << 8) | x;
#endif
                ++verified;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    }
    ID3D11Buffer_Release(vs_data);
    ID3D11Buffer_Release(ps_data);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    for (int i = 0; i < 2; ++i) {
        ID3D11ShaderResourceView_Release(views[i]);
        ID3D11SamplerState_Release(samplers[i]);
        ID3D11Texture2D_Release(images[i]);
    }
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(staging);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return verified;
}
