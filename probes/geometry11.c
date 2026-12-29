#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#ifndef BLACK_GEOMETRY_BUFFERS
#define BLACK_GEOMETRY_BUFFERS 2048
#endif
enum { COUNT = BLACK_GEOMETRY_BUFFERS, HIGH = (COUNT & ~1) - 2, WIDTH = 256, HEIGHT = 16 };
_Static_assert(COUNT >= 8, "at least four pairs");

#define QUAD(r, g, b)                                                                              \
    {-1, 1, 0, 1, r, g, b, 1}, {1, 1, 0, 1, r, g, b, 1}, {1, -1, 0, 1, r, g, b, 1},               \
        {-1, -1, 0, 1, r, g, b, 1}
static const float vertices[][8][8] = {
    {QUAD(1, 0, 0), QUAD(0, 1, 0)},
    {QUAD(0, 0, 1), QUAD(1, 1, 0)},
};
// No buffer has them before the draws that change it.
static const float later[][8][8] = {
    {QUAD(1, 0, 1), QUAD(0, 1, 1)},
    {QUAD(1, 1, 1), QUAD(0, 0, 1)},
};
static const struct { unsigned set, first, end; } parts[] = {{0, 0, 8}, {0, 2, 6}, {1, 0, 4}, {1, 4, 8}};
static const uint16_t indices[][6] = {{0, 1, 2, 2, 3, 0}, {4, 5, 6, 6, 7, 4}};
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0},
};
static ID3D11Buffer *buffers[COUNT];

static int fill(ID3D11Device *dev, unsigned first, unsigned pass) {
    for (unsigned i = first; i < COUNT; ++i) {
        unsigned pair = i & ~1u;
        unsigned set = pair == HIGH || (pair == HIGH - 2 && (pass & 1));
        D3D11_BUFFER_DESC desc = {
            .ByteWidth = (i & 1) ? sizeof(indices[0]) : sizeof(vertices[0]),
            .BindFlags = (i & 1) ? D3D11_BIND_INDEX_BUFFER : D3D11_BIND_VERTEX_BUFFER,
        };
        D3D11_SUBRESOURCE_DATA data = {
            .pSysMem = (i & 1) ? (const void *)indices[set] : (const void *)vertices[set]};
        if (FAILED(ID3D11Device_CreateBuffer(dev, &desc, &data, &buffers[i])))
            return 0;
    }
    return 1;
}

static void quad(ID3D11DeviceContext *ctx, unsigned x, unsigned vb, unsigned ib, int base) {
    D3D11_VIEWPORT vp = {(float)(x * 16), 0, 16, 16, 0, 1};
    UINT stride = 32, offset = 0;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &buffers[vb], &stride, &offset);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, buffers[ib], DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, base);
}

static void tile(ID3D11DeviceContext *ctx, unsigned x, unsigned vb, unsigned ib) {
    quad(ctx, x, vb, ib, 0);
}

// Changes a part of a buffer that recorded draws read. The rest of it stays.
static void change(ID3D11DeviceContext *ctx, unsigned vb, unsigned part) {
    const float (*data)[8] = later[parts[part].set] + parts[part].first;
    D3D11_BOX box = {parts[part].first * sizeof(*data), 0, 0, parts[part].end * sizeof(*data), 1, 1};
    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)buffers[vb], 0, &box, data, 0, 0);
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *readback;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = WIDTH,
                                 .Height = HEIGHT,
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
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &readback)))
        return 3;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *layout;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vs, sizeof(vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, instance_ps, sizeof(instance_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, vs, sizeof(vs), &layout)))
        return 4;
    if (!fill(dev, 0, 0))
        return 5;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    const float clear[] = {0, 0, 0, 0};
    unsigned checked = 0;
    for (unsigned pass = 0; pass < 4; ++pass) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
        tile(ctx, 0, 0, 1);
        tile(ctx, 1, HIGH, HIGH + 1);
        tile(ctx, 2, HIGH, 1);
        tile(ctx, 3, 0, HIGH + 1);
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)buffers[HIGH + 1], 0, NULL,
                                             indices[0], 0, 0);
        tile(ctx, 4, HIGH, HIGH + 1);
        ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)buffers[HIGH], 0, NULL,
                                             vertices[0], 0, 0);
        tile(ctx, 5, HIGH, HIGH + 1);
        tile(ctx, 6, HIGH - 2, HIGH - 1);
        tile(ctx, 7, 0, 1);
        for (unsigned i = 0; i < 4; ++i) {
            change(ctx, HIGH, i);
            quad(ctx, 8 + 2 * i, HIGH, 1, 0);
            quad(ctx, 9 + 2 * i, HIGH, 1, 4);
        }
        for (unsigned i = COUNT / 4; i < COUNT; ++i)
            ID3D11Buffer_Release(buffers[i]);
        if (pass < 3 && !fill(dev, COUNT / 4, pass + 1))
            return 6;
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)readback, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)readback, 0, D3D11_MAP_READ, 0, &map)))
            return 7;
        const uint32_t red = 0xff0000ff, blue = 0xffff0000, green = 0xff00ff00, yellow = 0xff00ffff;
        const uint32_t purple = red | blue, cyan = blue | green, white = purple | green;
        const uint32_t expected[] = {red, yellow, blue, green, blue, red, pass & 1 ? yellow : red, red,
                                     purple, cyan, purple, cyan, white, cyan, white, blue};
        for (unsigned y = 0; y < HEIGHT; ++y) {
            const uint32_t *row = (const uint32_t *)((const uint8_t *)map.pData + y * map.RowPitch);
            for (unsigned x = 0; x < WIDTH; ++x) {
                if (row[x] != expected[x / 16])
                    return 0x80000000u | (pass << 16) | (y << 8) | x;
                ++checked;
            }
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)readback, 0);
    }
    ID3D11Buffer *empty = NULL;
    UINT zero = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &empty, &zero, &zero);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, NULL, DXGI_FORMAT_UNKNOWN, 0);
    for (unsigned i = 0; i < COUNT / 4; ++i)
        ID3D11Buffer_Release(buffers[i]);
    ID3D11InputLayout_Release(layout);
    ID3D11VertexShader_Release(vertex);
    ID3D11PixelShader_Release(pixel);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11Texture2D_Release(readback);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return checked;
}
