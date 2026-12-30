#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
enum { LINEAR, SRGB, SENTINEL, FRESH = 4, SIDE = 64 };
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB};
static const FLOAT clear[][4] = {{1, 1, 0, 1}, {0, 1, 1, 1}, {1, 0, 1, 1}};
static const BYTE pattern[][4] = {
    {64, 128, 192, 32}, {192, 64, 128, 96}, {128, 192, 64, 160}, {32, 96, 160, 224}};
static const BYTE encoded[][4] = {
    {137, 188, 225, 32}, {225, 137, 188, 96}, {188, 225, 137, 160}, {99, 165, 208, 224}};
static const BYTE decoded[][4] = {
    {13, 55, 134, 32}, {134, 13, 55, 96}, {55, 134, 13, 160}, {4, 30, 90, 224}};
static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
static const D3D11_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};

static int texture_desc(ID3D11Texture2D *texture, DXGI_FORMAT format, UINT bind) {
    D3D11_TEXTURE2D_DESC desc;
    ID3D11Texture2D_GetDesc(texture, &desc);
    return desc.Width == SIDE && desc.Height == SIDE && desc.MipLevels == 1 && desc.ArraySize == 1 &&
           desc.Format == format && desc.SampleDesc.Count == 1 && !desc.SampleDesc.Quality &&
           desc.Usage == D3D11_USAGE_DEFAULT && desc.BindFlags == bind && !desc.CPUAccessFlags && !desc.MiscFlags;
}

static int render_view(ID3D11Device *dev, ID3D11Texture2D *texture, DXGI_FORMAT format,
                       ID3D11RenderTargetView **out) {
    D3D11_RENDER_TARGET_VIEW_DESC desc = {.Format = format, .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    if (ID3D11Device_CreateRenderTargetView(dev, RES(texture), &desc, out) != S_OK || !*out)
        return 0;
    ID3D11Resource *parent;
    D3D11_RENDER_TARGET_VIEW_DESC actual;
    ID3D11RenderTargetView_GetDesc(*out, &actual);
    ID3D11RenderTargetView_GetResource(*out, &parent);
    return parent == RES(texture) && ID3D11Resource_Release(parent) &&
           actual.Format == format && actual.ViewDimension == desc.ViewDimension && !actual.Texture2D.MipSlice;
}

#ifndef BLACK_SWAP_SRGB
static int array_view(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    D3D11_TEXTURE2D_DESC tex = {.Width = 128, .Height = 1, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R16_TYPELESS, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS};
    ID3D11Texture2D *texture = NULL;
    if (ID3D11Device_CreateTexture2D(dev, &tex, NULL, &texture) != S_OK || !texture) return 0;
    D3D11_RENDER_TARGET_VIEW_DESC desc = {.Format = DXGI_FORMAT_R16_FLOAT,
        .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {0, 0, 1}};
    ID3D11RenderTargetView *view = NULL;
    if (ID3D11Device_CreateRenderTargetView(dev, RES(texture), &desc, NULL) != S_FALSE) return 0;
    if (ID3D11Device_CreateRenderTargetView(dev, RES(texture), &desc, &view) || !view) return 0;
    D3D11_RENDER_TARGET_VIEW_DESC actual;
    ID3D11RenderTargetView_GetDesc(view, &actual);
    if (actual.Format != desc.Format || actual.ViewDimension != desc.ViewDimension ||
        actual.Texture2DArray.MipSlice || actual.Texture2DArray.FirstArraySlice ||
        actual.Texture2DArray.ArraySize != 1) return 0;
    const float rgba[4] = {0.5f, 0, 0, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, rgba);
    ID3D11RenderTargetView_Release(view);
    desc.Texture2DArray.ArraySize = 2;
    if (ID3D11Device_CreateRenderTargetView(dev, RES(texture), &desc, &view) != E_INVALIDARG || view) return 0;
    desc.Texture2DArray = (D3D11_TEX2D_ARRAY_RTV){0, 1, 1};
    if (ID3D11Device_CreateRenderTargetView(dev, RES(texture), &desc, &view) != E_INVALIDARG || view) return 0;
    D3D11_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = DXGI_FORMAT_R16_FLOAT,
        .ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {0, 0, UINT_MAX}};
    ID3D11UnorderedAccessView *storage = NULL;
    if (ID3D11Device_CreateUnorderedAccessView(dev, RES(texture), &uav, &storage) || !storage) return 0;
    D3D11_UNORDERED_ACCESS_VIEW_DESC found;
    ID3D11UnorderedAccessView_GetDesc(storage, &found);
    if (found.Format != uav.Format || found.ViewDimension != uav.ViewDimension ||
        found.Texture2DArray.FirstArraySlice || found.Texture2DArray.ArraySize != 1) return 0;
    ID3D11UnorderedAccessView_Release(storage);
    uav.Texture2DArray.ArraySize = 2;
    if (ID3D11Device_CreateUnorderedAccessView(dev, RES(texture), &uav, &storage) != E_INVALIDARG || storage) return 0;
    ID3D11Texture2D_Release(texture);
    return 1;
}

static int shader_view(ID3D11Device *dev, ID3D11Texture2D *texture, DXGI_FORMAT format,
                       ID3D11ShaderResourceView **out) {
    D3D11_SHADER_RESOURCE_VIEW_DESC desc = {.Format = format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D,
                                           .Texture2D = {0, 1}};
    if (ID3D11Device_CreateShaderResourceView(dev, RES(texture), &desc, out) != S_OK || !*out)
        return 0;
    ID3D11Resource *parent;
    D3D11_SHADER_RESOURCE_VIEW_DESC actual;
    ID3D11ShaderResourceView_GetDesc(*out, &actual);
    ID3D11ShaderResourceView_GetResource(*out, &parent);
    return parent == RES(texture) && ID3D11Resource_Release(parent) &&
           actual.Format == format && actual.ViewDimension == desc.ViewDimension &&
           !actual.Texture2D.MostDetailedMip && actual.Texture2D.MipLevels == 1;
}
#endif

static void draw(ID3D11DeviceContext *ctx, ID3D11ShaderResourceView *source, UINT left, UINT width) {
    D3D11_VIEWPORT viewport = {left, 0, width, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &source);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    ID3D11ShaderResourceView *none = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
}

static uint64_t verify(ID3D11DeviceContext *ctx, ID3D11Texture2D *stage, ID3D11Texture2D *texture,
                       UINT side, UINT decode, UINT tag) {
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(texture));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)) ||
        !map.pData || map.RowPitch < SIDE * 4)
        return 0x100 + tag;
    int fresh = side & FRESH;
    side &= ~FRESH;
    const BYTE (*colors)[4] = side == decode ? pattern : (decode ? decoded : encoded);
    uint64_t error = 0;
    for (UINT y = 0; y < SIDE && !error; ++y) {
        const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
        for (UINT x = 0; x < SIDE && !error; ++x) {
            UINT idx = 2 * (y / 32) + ((x / 16) & 1);
            for (UINT c = 0; c < 4; ++c) {
                int painted = x / 32 == side;
                int want = painted ? colors[idx][c] : (!fresh && clear[side][c] ? 255 : 0);
                int got = row[4 * x + c];
                int tolerance = painted && c < 3 ? (int)(side + decode) : 0;
                if (got < want - tolerance || got > want + tolerance) {
                    error = (0xeeull << 56) | ((uint64_t)tag << 48) | ((uint64_t)y << 40) |
                            ((uint64_t)x << 32) | (c << 16) | (want << 8) | got;
                    break;
                }
            }
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *primary, *stage, *source;
    ID3D11RenderTargetView *main_view;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
#ifdef BLACK_SWAP_SRGB
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = desc.Format},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&primary)))
        return 2;
    if (!render_view(dev, primary, formats[SRGB], &main_view))
        return 3;
#else
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &primary)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(primary), NULL, &main_view)))
        return 2;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &main_view, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, main_view, clear[SENTINEL]);

    if (!array_view(dev, ctx)) return 91;
    ID3D11Texture2D *attachment;
    ID3D11RenderTargetView *rtv[2];
    ID3D11ShaderResourceView *srv[2];
    D3D11_TEXTURE2D_DESC typeless = desc;
    typeless.Format = DXGI_FORMAT_R8G8B8A8_TYPELESS;
    typeless.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
    if (ID3D11Device_CreateTexture2D(dev, &typeless, NULL, &attachment) != S_OK || !attachment)
        return 4;
    if (primary == attachment || !texture_desc(attachment, typeless.Format, typeless.BindFlags))
        return 5;
    for (UINT i = 0; i < 2; ++i) {
        if (!render_view(dev, attachment, formats[i], &rtv[i]) || rtv[i] == main_view)
            return 6 + 2 * i;
        if (!shader_view(dev, attachment, formats[i], &srv[i]))
            return 7 + 2 * i;
    }
    if (rtv[0] == rtv[1] || srv[0] == srv[1] || !texture_desc(attachment, typeless.Format, typeless.BindFlags))
        return 10;
#endif
    if (!texture_desc(primary, desc.Format, desc.BindFlags))
        return 11;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 12;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA vertices = {.pSysMem = quad};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &verts, &vertices, &vb)))
        return 13;
    ID3D11ShaderResourceView *pattern_view;
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER,
        .MaxAnisotropy = 1, .MaxLOD = 16};
    D3D11_SUBRESOURCE_DATA texels = {.pSysMem = pattern, .SysMemPitch = 8};
    desc.Width = desc.Height = 2;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &texels, &source)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(source), NULL, &pattern_view)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)))
        return 14;
    UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    uint64_t error;
#ifdef BLACK_SWAP_SRGB
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &main_view, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, main_view, clear[SRGB]);
    draw(ctx, pattern_view, 32, 32);
    if ((error = verify(ctx, stage, primary, SRGB, LINEAR, 1)))
        return error;
    if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
        return 15;
#else
    for (UINT i = 0; i < 2; ++i) {
        UINT tag = 1 + i * 4;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, main_view, clear[SENTINEL]);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv[i], NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv[i], clear[i]);
        draw(ctx, pattern_view, i * 32, 32);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &main_view, NULL);
        if ((error = verify(ctx, stage, attachment, i, LINEAR, tag)) ||
            (error = verify(ctx, stage, primary, SENTINEL, LINEAR, tag + 1)))
            return error;
        for (UINT j = 0; j < 2; ++j) {
            ID3D11DeviceContext_ClearRenderTargetView(ctx, main_view, clear[SENTINEL]);
            draw(ctx, srv[j], 0, SIDE);
            if ((error = verify(ctx, stage, primary, i, j, tag + 2 + j)))
                return error;
        }
    }
    for (UINT i = 0; i < 2; ++i)
        if (ID3D11RenderTargetView_Release(rtv[i]) || ID3D11ShaderResourceView_Release(srv[i]))
            return 16;
    if (ID3D11Texture2D_Release(attachment))
        return 17;
#ifdef BLACK_COLOR_REUSE
    for (UINT pass = 0; pass < 4; ++pass) {
        UINT i = pass & 1;
        typeless.Format = formats[i];
        if (ID3D11Device_CreateTexture2D(dev, &typeless, NULL, &attachment) != S_OK ||
            !render_view(dev, attachment, formats[i], &rtv[i]) ||
            !shader_view(dev, attachment, formats[i], &srv[i]))
            return 18;
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv[i], NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, main_view, clear[SENTINEL]);
        if (ID3D11Texture2D_Release(attachment) == 0 || ID3D11RenderTargetView_Release(rtv[i]) == 0)
            return 19;
        draw(ctx, pattern_view, i * 32, 32);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &main_view, NULL);
        if ((error = verify(ctx, stage, primary, SENTINEL, LINEAR, 9 + 2 * pass)))
            return error;
        draw(ctx, srv[i], 0, SIDE);
        if ((error = verify(ctx, stage, primary, i | FRESH, i, 10 + 2 * pass)))
            return error;
        if (ID3D11ShaderResourceView_Release(srv[i]))
            return 20;
    }
#endif
#endif
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11SamplerState_Release(sampler);
    ID3D11ShaderResourceView_Release(pattern_view);
    ID3D11Texture2D_Release(source);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11PixelShader_Release(pixel);
    ID3D11VertexShader_Release(vertex);
    ID3D11Texture2D_Release(stage);
    ID3D11RenderTargetView_Release(main_view);
    ID3D11Texture2D_Release(primary);
#ifdef BLACK_SWAP_SRGB
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
    const UINT checks = 1;
#elif defined(BLACK_COLOR_REUSE)
    const UINT checks = 16;
#else
    const UINT checks = 8;
#endif
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xa1100000 | (checks * SIDE * SIDE);
}
