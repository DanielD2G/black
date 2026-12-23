#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Vertices and indices that the program writes between draws of the same batch.
enum { TILES = 64, PASSES = 6, QUADS = 40, INDICES = 700 };

typedef struct {
    float position[4], color[4];
} Vertex;

// Windows leaves this undefined; here the recorded draws keep what they read.
#ifdef BLACK_OVERWRITE
#define REPLACE D3D11_MAP_WRITE_NO_OVERWRITE
#else
#define REPLACE D3D11_MAP_WRITE_DISCARD
#endif

static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
};
static Vertex initial[QUADS * 4];
static ID3D11DeviceContext *ctx;

static UINT shade(UINT pass, UINT tile) {
    return (tile * 37 + pass * 101 + 1) & 0xffff;
}

// Clockwise from the top left corner.
static void quad(Vertex *v, UINT pass, UINT tile) {
    UINT color = shade(pass, tile);
    for (UINT i = 0; i < 4; ++i) {
        UINT right = i == 1 || i == 2;
        v[i] = (Vertex){{(tile + right) * 2.f / TILES - 1, i < 2 ? 1 : -1, 0, 1},
                        {(color & 255) / 255.f, (color >> 8) / 255.f, 0, 0}};
    }
}

static void corners(uint16_t *index, UINT vertex) {
    static const uint8_t order[] = {0, 1, 2, 2, 3, 0};
    for (UINT i = 0; i < 6; ++i)
        index[i] = (uint16_t)(vertex + order[i]);
}

static void *map(ID3D11Buffer *buffer, D3D11_MAP mode) {
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)buffer, 0, mode, 0, &map)))
        return NULL;
    return map.pData;
}

static void unmap(ID3D11Buffer *buffer) {
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)buffer, 0);
}

static int write_quad(ID3D11Buffer *vb, D3D11_MAP mode, UINT slot, UINT pass, UINT tile) {
    Vertex *v = map(vb, mode);
    if (!v)
        return 0;
    quad(v + slot * 4, pass, tile);
    unmap(vb);
    return 1;
}

static int write_indices(ID3D11Buffer *ib, D3D11_MAP mode, UINT first, UINT vertex) {
    uint16_t *index = map(ib, mode);
    if (!index)
        return 0;
    corners(index + first, vertex);
    unmap(ib);
    return 1;
}

static int draw(ID3D11Buffer *vb, ID3D11Buffer *ib, UINT pass) {
    UINT tile = 0;
    // The first map keeps what the buffer was created with.
    if (!pass) {
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
        if (!write_quad(vb, D3D11_MAP_WRITE_NO_OVERWRITE, 1, pass, 1))
            return 1;
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 4);
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 8);
        tile = 3;
    }
    // Every draw sees its own content of the same place.
    for (; tile < 12; ++tile) {
        if (!write_quad(vb, REPLACE, 0, pass, tile) ||
            !write_indices(ib, REPLACE, 0, 0))
            return 2;
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
    }
    // Appends, up to the last quad of the buffer.
    for (UINT slot = 1; slot < QUADS; ++slot, ++tile) {
        if (!write_quad(vb, D3D11_MAP_WRITE_NO_OVERWRITE, slot, pass, tile) ||
            !write_indices(ib, D3D11_MAP_WRITE_NO_OVERWRITE, slot * 6, slot * 4))
            return 3;
        ID3D11DeviceContext_DrawIndexed(ctx, 6, slot * 6, 0);
    }
    // The same index range, with other values each time; the last indices too.
    Vertex *v = map(vb, REPLACE);
    if (!v)
        return 4;
    for (UINT i = tile; i < TILES; ++i)
        quad(v + (i - tile) * 4, pass, i);
    unmap(vb);
    for (UINT slot = 0; tile < TILES; ++tile, ++slot) {
        UINT first = tile & 1 ? INDICES - 6 : 300;
        if (!write_indices(ib, REPLACE, first, slot * 4))
            return 5;
        ID3D11DeviceContext_DrawIndexed(ctx, 6, first, 0);
    }
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    D3D11_TEXTURE2D_DESC desc = {.Width = TILES,
                                 .Height = 2,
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
    if (FAILED(ID3D11Device_CreateVertexShader(dev, instance_vs, sizeof(instance_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, instance_ps, sizeof(instance_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, instance_vs, sizeof(instance_vs), &input)))
        return 4;
    static uint16_t first[INDICES];
    corners(first, 0);
    for (UINT i = 0; i < 3; ++i)
        if (i != 1)
            quad(initial + i * 4, 0, i);
    D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(initial),
                                .Usage = D3D11_USAGE_DYNAMIC,
                                .BindFlags = D3D11_BIND_VERTEX_BUFFER,
                                .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    D3D11_SUBRESOURCE_DATA data = {initial, 0, 0};
    ID3D11Buffer *vb, *ib;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &vb)))
        return 5;
    buffer.ByteWidth = sizeof(first);
    buffer.BindFlags = D3D11_BIND_INDEX_BUFFER;
    data.pSysMem = first;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &ib)))
        return 6;
    ID3D11Buffer *streams[] = {vb, vb};
    UINT strides[] = {sizeof(Vertex), sizeof(Vertex)}, offsets[] = {0, 16};
    D3D11_VIEWPORT vp = {0, 0, TILES, 2, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, streams, strides, offsets);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    for (UINT pass = 0; pass < PASSES; ++pass) {
        const float clear[] = {0, 0, 1, 0};
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, clear);
        int failure = draw(vb, ib, pass);
        if (failure)
            return 0x10000000u | pass << 8 | failure;
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE read;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &read)))
            return 7;
        for (UINT y = 0; y < 2; ++y) {
            const UINT *row = (const UINT *)((const uint8_t *)read.pData + y * read.RowPitch);
            for (UINT x = 0; x < TILES; ++x)
                if ((row[x] & 0xffffff) != shade(pass, x))
                    return 0x20000000u | pass << 16 | y << 8 | x;
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    }
    return 0xd1a11c11;
}
