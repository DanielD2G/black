// Draws lines, strips and depth without a pixel shader, and what D3D11 defines as doing nothing.
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define SIDE 64
#define RED 0xff0000ffu
#define GREEN 0xff00ff00u
#define DARK 0xff000000u
#define PX(x) ((x) / 32.0f - 1)
#define PY(y) (1 - (y) / 32.0f)
#define AT(x, y, z) {PX(x), PY(y), z, 1, 0, 0, 0, 0}

static const float vertices[][8] = {
    // Two horizontal lines, then an L that a strip joins.
    AT(4.5f, 4.5f, 0), AT(28.5f, 4.5f, 0), AT(36.5f, 8.5f, 0), AT(60.5f, 8.5f, 0),
    AT(4.5f, 12.5f, 0), AT(20.5f, 12.5f, 0), AT(20.5f, 28.5f, 0),
    // Two quads of a triangle strip.
    AT(32, 16, 0), AT(40, 16, 0), AT(32, 24, 0), AT(40, 24, 0),
    AT(48, 16, 0), AT(56, 16, 0), AT(48, 24, 0), AT(56, 24, 0),
    // The left and right halves of the bottom, near and farther away.
    AT(0, 32, .25f), AT(32, 32, .25f), AT(0, 64, .25f), AT(32, 64, .25f),
    AT(0, 32, .5f), AT(64, 32, .5f), AT(0, 64, .5f), AT(64, 64, .5f),
};
// Both formats restart a strip at their largest value; only the wide one can name vertex 0xffff.
static const uint16_t shorts[] = {4, 5, 6, 0xffff, 0, 1, 7, 8, 9, 10, 0xffff, 11, 12, 13, 14};
static const uint32_t ints[] = {7, 8, 9, 10, 0xffffffff, 11, 12, 13, 14};
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};

static ID3D11Buffer *buffer(ID3D11Device *dev, UINT flags, UINT size, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .Usage = D3D11_USAGE_IMMUTABLE, .BindFlags = flags};
    D3D11_SUBRESOURCE_DATA initial = {data, 0, 0};
    ID3D11Buffer *out;
    return FAILED(ID3D11Device_CreateBuffer(dev, &desc, &initial, &out)) ? NULL : out;
}

static uint32_t expected(UINT x, UINT y) {
    if (y >= 32)
        return x < 32 ? DARK : GREEN;
    if (y >= 16 && y < 24 && x >= 32 && ((x - 32) & 15) < 8)
        return RED;
    return (y == 4 && x >= 5 && x < 28) || (y == 8 && x >= 37 && x < 60)
                   || (y == 12 && x >= 5 && x < 20) || (x == 20 && y >= 13 && y < 28)
               ? RED
               : DARK;
}

// The end pixels of a line depend on the rasterizer.
static int line_end(UINT x, UINT y) {
    return (y == 4 && (x == 4 || x == 28)) || (y == 8 && (x == 36 || x == 60))
           || (y == 12 && (x == 4 || x == 20)) || (y == 28 && x == 20);
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {SIDE, SIDE, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0},
                                 D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, 0, 0};
    ID3D11Texture2D *target, *readback, *depth;
    ID3D11RenderTargetView *view;
    ID3D11DepthStencilView *dsv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &readback)))
        return 3;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.Format = DXGI_FORMAT_D32_FLOAT;
    D3D11_DEPTH_STENCIL_DESC less = {.DepthEnable = TRUE,
                                     .DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ALL,
                                     .DepthFunc = D3D11_COMPARISON_LESS};
    D3D11_RASTERIZER_DESC open = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE,
                                  .DepthClipEnable = TRUE};
    ID3D11DepthStencilState *state;
    ID3D11RasterizerState *raster;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *layout;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, (ID3D11Resource *)depth, NULL, &dsv)) ||
        FAILED(ID3D11Device_CreateDepthStencilState(dev, &less, &state)) ||
        FAILED(ID3D11Device_CreateRasterizerState(dev, &open, &raster)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vs, sizeof(vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, uniform_ps, sizeof(uniform_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, vs, sizeof(vs), &layout)))
        return 4;
    static const float red[] = {1, 0, 0, 1}, green[] = {0, 1, 0, 1}, dark[] = {0, 0, 0, 1};
    ID3D11Buffer *points = buffer(dev, D3D11_BIND_VERTEX_BUFFER, sizeof(vertices), vertices);
    ID3D11Buffer *small = buffer(dev, D3D11_BIND_INDEX_BUFFER, sizeof(shorts), shorts);
    ID3D11Buffer *large = buffer(dev, D3D11_BIND_INDEX_BUFFER, sizeof(ints), ints);
    ID3D11Buffer *reds = buffer(dev, D3D11_BIND_CONSTANT_BUFFER, sizeof(red), red);
    ID3D11Buffer *greens = buffer(dev, D3D11_BIND_CONSTANT_BUFFER, sizeof(green), green);
    if (!points || !small || !large || !reds || !greens)
        return 5;
    ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
    UINT stride = 32, zero = 0;
    D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_RSSetState(ctx, raster);
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &points, &stride, &zero);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &reds);
    for (int pass = 0; pass < 3; ++pass) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, dark);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
        ID3D11DeviceContext_OMSetDepthStencilState(ctx, NULL, 0);
        ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &reds);
        // Neither of these has anything to draw.
        ID3D11DeviceContext_VSSetShader(ctx, NULL, NULL, 0);
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        ID3D11DeviceContext_Draw(ctx, 4, 19);
        ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_UNDEFINED);
        ID3D11DeviceContext_Draw(ctx, 4, 19);
#ifdef BLACK_POINTS
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_POINTLIST);
        ID3D11DeviceContext_Draw(ctx, 4, 19);
#endif

        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_LINELIST);
        D3D11_PRIMITIVE_TOPOLOGY bound;
        ID3D11DeviceContext_IAGetPrimitiveTopology(ctx, &bound);
        if (bound != D3D11_PRIMITIVE_TOPOLOGY_LINELIST)
            return 6;
        ID3D11DeviceContext_Draw(ctx, 4, 0);
        ID3D11DeviceContext_IASetIndexBuffer(ctx, small, DXGI_FORMAT_R16_UINT, 0);
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_LINESTRIP);
        if (pass == 1)
            ID3D11DeviceContext_Draw(ctx, 3, 4);
        else
            ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
        ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        if (pass == 0) {
            ID3D11DeviceContext_DrawIndexed(ctx, 9, 6, 0);
        } else if (pass == 1) {
            ID3D11DeviceContext_IASetIndexBuffer(ctx, large, DXGI_FORMAT_R32_UINT, 0);
            ID3D11DeviceContext_DrawIndexed(ctx, 9, 0, 0);
        } else {
            ID3D11DeviceContext_Draw(ctx, 4, 7);
            ID3D11DeviceContext_Draw(ctx, 4, 11);
        }

        // Only depth, then a farther quad that must show just where nothing was written.
        ID3D11DeviceContext_OMSetDepthStencilState(ctx, state, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, pass == 2, &view, dsv);
        ID3D11DeviceContext_PSSetShader(ctx, NULL, NULL, 0);
        ID3D11DeviceContext_Draw(ctx, 4, 15);
        ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
        ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &greens);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, dsv);
        ID3D11DeviceContext_Draw(ctx, 4, 19);

        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)readback, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)readback, 0, D3D11_MAP_READ, 0, &map)))
            return 7;
        for (UINT y = 0; y < SIDE; ++y) {
            const uint32_t *row = (const uint32_t *)((const BYTE *)map.pData + y * map.RowPitch);
            for (UINT x = 0; x < SIDE; ++x)
                if (!line_end(x, y) && row[x] != expected(x, y))
                    return 0x80000000u | (pass << 16) | (y << 8) | x;
        }
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)readback, 0);
    }
    return 0x70901000;
}
