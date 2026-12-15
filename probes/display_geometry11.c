#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <dxgi1_3.h>
#include <stdint.h>
#include "shaders.h"

enum { SIDE = 64, VIEW = 2 * SIDE, CELLS = SIDE * SIDE, FRAMES = 8 };
typedef struct { float x, y, r, g; } Cell;
static Cell initial[CELLS + 2];
_Static_assert(sizeof(initial) > 65536, "the instance stream must cross a packet boundary");

static const float quad[][4] = {
    {0}, {0, 0, 0, 1}, {1.f / 32, 0, 0, 1}, {1.f / 32, -1.f / 32, 0, 1},
    {1.f / 32, -1.f / 32, 0, 1}, {0, -1.f / 32, 0, 1}, {0, 0, 0, 1},
};
static const uint16_t small[16] = {65535, 65535, 2, 3, 4, 5, 6, 7};
static const uint32_t large[] = {UINT32_MAX, UINT32_MAX, 2, 3, 4, 5, 6, 7};
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, D3D11_INPUT_PER_INSTANCE_DATA, 1},
};
static const UINT strides[] = {sizeof(quad[0]), sizeof(Cell)}, offsets[] = {0, sizeof(Cell)};
static const FLOAT clear[] = {0, 0, 1, 1};

static HRESULT buffer(ID3D11Device *dev, ID3D11Buffer **out, UINT bind, D3D11_USAGE usage,
                      UINT bytes, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = bytes, .Usage = usage, .BindFlags = bind,
                             .CPUAccessFlags = usage == D3D11_USAGE_DYNAMIC ? D3D11_CPU_ACCESS_WRITE : 0};
    D3D11_SUBRESOURCE_DATA source = {.pSysMem = data};
    return ID3D11Device_CreateBuffer(dev, &desc, data ? &source : NULL, out);
}

static void pattern(Cell *cells, UINT frame, UINT right, UINT first, UINT end) {
    // Stream offset skips the first element. StartInstanceLocation skips the second.
    if (first == 0) cells[0] = cells[1] = (Cell){0};
    for (UINT y = first; y < end; ++y) {
        for (UINT x = 0; x < SIDE; ++x) {
            Cell *cell = &cells[2 + y * SIDE + x];
            cell->r = (x ^ y ^ frame ^ right) & 1;
            if ((frame & 1) && right) continue;
            cell->x = x / 32.f - 1;
            cell->y = 1 - y / 32.f;
            cell->g = ((x >> (1 + (frame >> 2))) ^ y ^ (frame >> 1)) & 1;
        }
    }
}

#ifdef BLACK_READBACK
static UINT verify(ID3D11DeviceContext *ctx, ID3D11Texture2D *target, ID3D11Texture2D *staging, UINT frame) {
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 8;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < 2 * VIEW; ++x) {
            UINT cell = x / 2;
            UINT patch = !(frame & 1) && y == SIDE - 1 && cell % SIDE == SIDE - 1;
            UINT red = (cell ^ y ^ frame ^ (x / VIEW) ^ patch) & 1;
            UINT green = ((cell >> (1 + (frame >> 2))) ^ y ^ (frame >> 1) ^ patch) & 1;
            if (row[x] != (0xff000000 | red * 255 | green * 0xff00))
                return 0xee000000 | (frame << 16) | (y << 8) | x;
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    return 0;
}
#endif

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    ID3D11Texture2D *target;
    ID3D11RenderTargetView *rtv;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = VIEW * 2, .Height = SIDE, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv)))
        return 1;
#ifdef BLACK_READBACK
    ID3D11Texture2D *staging;
    D3D11_TEXTURE2D_DESC desc = {.Width = VIEW * 2, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
                                 .Usage = D3D11_USAGE_STAGING, .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 2;
#endif
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *input;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, grid_vs, sizeof(grid_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, instance_ps, sizeof(instance_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, grid_vs, sizeof(grid_vs), &input)))
        return 3;
    ID3D11Buffer *positions, *instances[2], *indices;
    pattern(initial, 0, 0, 0, SIDE);
    if (FAILED(buffer(dev, &positions, D3D11_BIND_VERTEX_BUFFER, D3D11_USAGE_IMMUTABLE, sizeof(quad), quad)) ||
        FAILED(buffer(dev, &instances[0], D3D11_BIND_VERTEX_BUFFER, D3D11_USAGE_DEFAULT, sizeof(initial), initial)) ||
        FAILED(buffer(dev, &instances[1], D3D11_BIND_VERTEX_BUFFER, D3D11_USAGE_DYNAMIC, sizeof(initial), NULL)))
        return 4;

    for (UINT frame = 0; frame < FRAMES; ++frame) {
        D3D11_USAGE usage = frame & 1 ? D3D11_USAGE_DYNAMIC : D3D11_USAGE_DEFAULT;
        if (FAILED(buffer(dev, &indices, D3D11_BIND_INDEX_BUFFER, usage, sizeof(small), small)))
            return 5;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
        ID3D11Buffer *streams[] = {positions, instances[frame & 1]};
        for (UINT right = 0; right < 2; ++right) {
            if (frame & 1) {
                D3D11_MAPPED_SUBRESOURCE map;
                ID3D11Resource *ib = (ID3D11Resource *)indices;
                if (FAILED(ID3D11DeviceContext_Map(ctx, ib, 0, D3D11_MAP_WRITE_NO_OVERWRITE, 0, &map))
                    || !map.pData || map.RowPitch < sizeof(small) || map.DepthPitch < sizeof(small)) return 6;
                if (!right && frame == 1) {
                    D3D11_MAPPED_SUBRESOURCE bad;
                    if (ID3D11DeviceContext_Map(ctx, ib, 0, D3D11_MAP_WRITE, 0, &bad) != E_INVALIDARG ||
                        ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)positions, 0,
                            D3D11_MAP_WRITE_NO_OVERWRITE, 0, &bad) != E_INVALIDARG) return 11;
                }
                uint16_t *dst = map.pData;
                if (right) {
                    for (UINT i = 0; i < 6; ++i) dst[10+i] = small[2+i];
                } else {
                    dst[8] = dst[9] = 65535;
                }
                ID3D11DeviceContext_Unmap(ctx, ib, 0);
                if (!right && frame == 1 &&
                    (ID3D11DeviceContext_Map(ctx, ib, 1, D3D11_MAP_WRITE, 0, &map) != E_INVALIDARG ||
                     ID3D11DeviceContext_Map(ctx, ib, 0, D3D11_MAP_READ, 0, &map) != E_INVALIDARG ||
                     ID3D11DeviceContext_Map(ctx, ib, 0, D3D11_MAP_WRITE_NO_OVERWRITE,
                         D3D11_MAP_FLAG_DO_NOT_WAIT, &map) != E_INVALIDARG)) return 12;
                ID3D11Resource *vb = (ID3D11Resource *)streams[1];
                UINT rows = right ? SIDE : SIDE/2;
                for (UINT first = 0; first < SIDE; first += rows) {
                    D3D11_MAP mode = right ? D3D11_MAP_WRITE :
                        first ? D3D11_MAP_WRITE_NO_OVERWRITE : D3D11_MAP_WRITE_DISCARD;
                    if (FAILED(ID3D11DeviceContext_Map(ctx, vb, 0, mode, 0, &map))) return 10;
                    pattern(map.pData, frame, right, first, first+rows);
                    ID3D11DeviceContext_Unmap(ctx, vb, 0);
                }
            } else {
                if (frame || right) {
                    pattern(initial, frame, right, 0, SIDE);
                    ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)streams[1], 0, NULL,
                                                         initial, 0, 0);
                }
                const D3D11_BOX tail = {sizeof(initial) - 8, 0, 0, sizeof(initial), 1, 1};
                const float patch[] = {1 - initial[CELLS + 1].r, 1 - initial[CELLS + 1].g};
                ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)streams[1], 0, &tail, patch, 0, 0);
            }
            if (right && !(frame & 1))
                ID3D11DeviceContext_UpdateSubresource(ctx, (ID3D11Resource *)indices, 0, NULL, large, 0, 0);
            if (!right || (frame & 4)) {
                ID3D11DeviceContext_IASetInputLayout(ctx, input);
                ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, streams, strides, offsets);
                ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
                ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
                ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
            }
            UINT wide = right && !(frame & 1);
            ID3D11DeviceContext_IASetIndexBuffer(ctx, indices, wide ? DXGI_FORMAT_R32_UINT : DXGI_FORMAT_R16_UINT,
                                                wide ? 4 : right ? 18 : 2);
            D3D11_VIEWPORT vp = {right * VIEW, 0, VIEW, SIDE, 0, 1};
            ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
            ID3D11DeviceContext_DrawIndexedInstanced(ctx, 6, CELLS, 1, -1, 1);
            if (!right && (frame & 2))
                ID3D11DeviceContext_Flush(ctx);
            if (!right && (frame & 4))
                ID3D11DeviceContext_ClearState(ctx);
        }
        ID3D11Buffer_Release(indices);
        ID3D11DeviceContext_ClearState(ctx);
#ifdef BLACK_READBACK
        UINT error = verify(ctx, target, staging, frame);
        if (error)
            return error;
#endif
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 7;
    }
    UINT count;
    if (FAILED(IDXGISwapChain_GetLastPresentCount(chain, &count)) || count != FRAMES)
        return 9;
    ID3D11Buffer_Release(positions);
    ID3D11Buffer_Release(instances[0]);
    ID3D11Buffer_Release(instances[1]);
    ID3D11InputLayout_Release(input);
    ID3D11VertexShader_Release(vertex);
    ID3D11PixelShader_Release(pixel);
#ifdef BLACK_READBACK
    ID3D11Texture2D_Release(staging);
#endif
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xd1100000 | count;
}
