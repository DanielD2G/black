#define COBJMACROS
#if defined(BLACK_DEPTH_ONLY) || defined(BLACK_DEPTH_PRESENT)
#define INITGUID
#endif
#include <d3d11.h>
#include <stddef.h>
#include <stdint.h>
#include "shaders.h"

_Static_assert(offsetof(ID3D11DeviceVtbl, CreateDepthStencilView) == 10 * 8, "CreateDepthStencilView slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, ClearDepthStencilView) == 53 * 8, "ClearDepthStencilView slot");
_Static_assert(sizeof(D3D11_DEPTH_STENCIL_VIEW_DESC) == 24, "DSV descriptor ABI");

#ifdef BLACK_DEPTH_D16
#define TYPELESS DXGI_FORMAT_R16_TYPELESS
#define DEPTH DXGI_FORMAT_D16_UNORM
#define PLANE DXGI_FORMAT_R16_UNORM
#elif defined(BLACK_DEPTH_D24)
#define TYPELESS DXGI_FORMAT_R24G8_TYPELESS
#define DEPTH DXGI_FORMAT_D24_UNORM_S8_UINT
#define PLANE DXGI_FORMAT_R24_UNORM_X8_TYPELESS
#elif defined(BLACK_DEPTH_D32)
#define TYPELESS DXGI_FORMAT_R32_TYPELESS
#define DEPTH DXGI_FORMAT_D32_FLOAT
#define PLANE DXGI_FORMAT_R32_FLOAT
#else
#define TYPELESS DXGI_FORMAT_R32G8X24_TYPELESS
#define DEPTH DXGI_FORMAT_D32_FLOAT_S8X24_UINT
#define PLANE DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
#endif
#define RES(t) ((ID3D11Resource *)(t))
#define LAYER(z, r, g, b) {{-1, 1, z, 1, r, g, b, 1}, {3, 1, z, 1, r, g, b, 1}, {-1, -3, z, 1, r, g, b, 1}}
enum { RED, GREEN, BLUE, YELLOW, WHITE, CYAN, MAGENTA, BLACK, SIDE = 64 };
static const float vertices[][3][8] = {
    [RED] = LAYER(0.625f, 1, 0, 0),
    [GREEN] = LAYER(0.25f, 0, 1, 0),
    [BLUE] = LAYER(0.5f, 0, 0, 1),
    [YELLOW] = LAYER(0.5f, 1, 1, 0),
    [WHITE] = LAYER(0.875f, 1, 1, 1),
    [CYAN] = LAYER(0.5625f, 0, 1, 1),
    [MAGENTA] = LAYER(0.3125f, 1, 0, 1),
#ifdef BLACK_DEPTH_SAMPLE
    [BLACK] = {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}},
#endif
};
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
static const UINT rgba[] = {
    [GREEN] = 0xff00ff00, [BLUE] = 0xffff0000, [CYAN] = 0xffffff00,
    [WHITE] = 0xffffffff, [MAGENTA] = 0xffff00ff, [BLACK] = 0xff000000,
#ifdef BLACK_DEPTH_SAMPLE
    [8] = 0xff000060, 0xff000050, 0xff000087, 0xff000040, 0xff0000bf, 0xff0000ff,
#endif
};
static const BYTE strips[][8] = {
#ifdef BLACK_DEPTH_ONLY
    {CYAN, CYAN, CYAN, CYAN, MAGENTA, MAGENTA, MAGENTA, MAGENTA},
    {WHITE, CYAN, CYAN, WHITE, MAGENTA, MAGENTA, MAGENTA, WHITE},
    {BLUE, CYAN, CYAN, BLUE, MAGENTA, MAGENTA, BLUE, BLUE},
    {GREEN, CYAN, CYAN, GREEN, GREEN, GREEN, GREEN, GREEN},
#else
    {CYAN, BLUE, GREEN, GREEN, GREEN, GREEN, CYAN, BLACK},
    {CYAN, BLUE, MAGENTA, MAGENTA, MAGENTA, GREEN, CYAN, BLACK},
#ifdef BLACK_DEPTH_SAMPLE
    {8, 8, 9, 9, 9, 8, 8, 8},
    {10, 10, 10, 10, 10, 10, 10, 10},
    {11, 11, 11, 11, 12, 12, 12, 12},
    {13, 13, 13, 13, 13, 13, 13, 13},
#else
    {GREEN, BLUE, MAGENTA, MAGENTA, BLUE, GREEN, CYAN, BLUE},
#endif
#ifdef BLACK_STENCIL
    {CYAN, CYAN, CYAN, CYAN, CYAN, CYAN, CYAN, CYAN},
    {BLACK, CYAN, BLACK, CYAN, BLACK, CYAN, BLACK, CYAN},
    {BLACK, BLACK, CYAN, CYAN, BLACK, BLACK, CYAN, CYAN},
    {BLACK, BLACK, BLACK, BLACK, CYAN, CYAN, CYAN, CYAN},
    {CYAN, CYAN, CYAN, CYAN, CYAN, CYAN, CYAN, CYAN},
    {CYAN, CYAN, CYAN, CYAN, BLACK, BLACK, BLACK, BLACK},
#endif
#endif
};

static void draw(ID3D11DeviceContext *ctx, UINT layer, UINT left, UINT width) {
    D3D11_VIEWPORT viewport = {left, 0, width, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_Draw(ctx, 3, 3 * layer);
}

static uint64_t verify(ID3D11DeviceContext *ctx, ID3D11Texture2D *stage, ID3D11Texture2D *color, UINT pass) {
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(color));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)) ||
        !map.pData || map.RowPitch < SIDE * 4)
        return 20 + pass;
    uint64_t error = 0;
    for (UINT y = 0; y < SIDE && !error; ++y) {
        const UINT *row = (const UINT *)((BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x) {
            if (row[x] != rgba[strips[pass][x / 8]]) {
                error = (0xeeull << 56) | ((uint64_t)pass << 48) | ((uint64_t)y << 40) |
                        ((uint64_t)x << 32) | row[x];
                break;
            }
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

#ifdef BLACK_STENCIL
static int stencil(ID3D11Device *dev, ID3D11DeviceContext *ctx, D3D11_DEPTH_STENCIL_DESC *desc, UINT ref) {
    ID3D11DepthStencilState *state, *current;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, desc, &state))) return 0;
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, state, ref);
    UINT actual;
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, &current, &actual);
    if (current != state || actual != ref) return 0;
    D3D11_DEPTH_STENCIL_DESC d;
    ID3D11DepthStencilState_GetDesc(current, &d);
    ID3D11DepthStencilState_Release(current);
    ID3D11DepthStencilState_Release(state);
    return d.StencilEnable && d.StencilReadMask == desc->StencilReadMask &&
        d.StencilWriteMask == desc->StencilWriteMask && d.FrontFace.StencilPassOp == desc->FrontFace.StencilPassOp &&
        d.BackFace.StencilFunc == desc->BackFace.StencilFunc;
}

static int verify_stencil(ID3D11Device *dev, ID3D11DeviceContext *ctx, const BYTE values[8]) {
    const D3D11_DEPTH_STENCILOP_DESC eq = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
                                          D3D11_STENCIL_OP_KEEP, D3D11_COMPARISON_EQUAL};
    D3D11_DEPTH_STENCIL_DESC desc = {.StencilEnable = TRUE, .StencilReadMask = 255,
        .FrontFace = eq, .BackFace = eq};
    ID3D11DepthStencilState *state;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &desc, &state))) return 0;
    for (UINT i = 0; i < 8; ++i) {
        ID3D11DeviceContext_OMSetDepthStencilState(ctx, state, values[i]);
        draw(ctx, CYAN, 8*i, 8);
        ID3D11DeviceContext_OMSetDepthStencilState(ctx, state, values[i] ^ 255);
        draw(ctx, RED, 8*i, 8);
    }
    ID3D11DepthStencilState_Release(state);
    return 1;
}
#endif

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    ID3D11Texture2D *color, *depth, *stage;
    ID3D11RenderTargetView *rtv;
    ID3D11DepthStencilView *dsv;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
#if defined(BLACK_DEPTH_ONLY) || defined(BLACK_DEPTH_PRESENT)
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = desc.Format},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&color)))
        return 2;
#else
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &color)))
        return 2;
#endif
    if (FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(color), NULL, &rtv)))
        return 2;
    desc.Format = TYPELESS;
    desc.BindFlags = D3D11_BIND_DEPTH_STENCIL;
#ifdef BLACK_DEPTH_SAMPLE
    desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
#endif
    if (ID3D11Device_CreateTexture2D(dev, &desc, NULL, &depth) != S_OK || !depth || depth == color)
        return 3;
    D3D11_DEPTH_STENCIL_VIEW_DESC view = {
        .Format = DEPTH, .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    if (ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &dsv) != S_OK || !dsv)
        return 4;
    D3D11_TEXTURE2D_DESC actual;
    D3D11_DEPTH_STENCIL_VIEW_DESC observed;
    ID3D11Texture2D_GetDesc(depth, &actual);
    ID3D11DepthStencilView_GetDesc(dsv, &observed);
    if (actual.Width != SIDE || actual.Height != SIDE || actual.MipLevels != 1 || actual.ArraySize != 1 ||
        actual.Format != desc.Format || actual.SampleDesc.Count != 1 || actual.SampleDesc.Quality ||
        actual.Usage != D3D11_USAGE_DEFAULT || actual.BindFlags != desc.BindFlags ||
        actual.CPUAccessFlags || actual.MiscFlags)
        return 5;
    if (observed.Format != view.Format || observed.ViewDimension != view.ViewDimension ||
        observed.Flags || observed.Texture2D.MipSlice)
        return 6;
    ID3D11Resource *parent;
    ID3D11DepthStencilView_GetResource(dsv, &parent);
    if (parent != RES(depth) || !ID3D11Resource_Release(parent))
        return 7;
    UINT support;
    UINT required = D3D11_FORMAT_SUPPORT_TEXTURE2D | D3D11_FORMAT_SUPPORT_DEPTH_STENCIL;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, desc.Format, &support)) ||
        !(support & D3D11_FORMAT_SUPPORT_TEXTURE2D) ||
        FAILED(ID3D11Device_CheckFormatSupport(dev, view.Format, &support)) || (support & required) != required)
        return 8;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 9;

    ID3D11InputLayout *layout;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11Buffer *vb;
    D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(vertices), .Usage = D3D11_USAGE_IMMUTABLE,
                                .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = vertices};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vs12, sizeof(vs12), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, linear12, sizeof(linear12), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, vs12, sizeof(vs12), &layout)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &vb)))
        return 10;
    UINT stride = sizeof(vertices[0][0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
    static const FLOAT black[] = {0, 0, 0, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
#ifdef BLACK_DEPTH_ONLY
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 0);
    draw(ctx, CYAN, 0, SIDE/2);
    draw(ctx, MAGENTA, SIDE/2, SIDE/2);

    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, dsv);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
    draw(ctx, YELLOW, 32, 16);
#ifdef BLACK_SV_DEPTH
    ID3D11PixelShader *depth_pixel;
    if (FAILED(ID3D11Device_CreatePixelShader(dev, depth_color11, sizeof(depth_color11), NULL, &depth_pixel)))
        return 12;
    ID3D11DeviceContext_PSSetShader(ctx, depth_pixel, NULL, 0);
    // Both use vertex Z=0.5 but write SV_Depth=0.25 and 0.75 respectively.
    draw(ctx, BLUE, 8, 16);
    draw(ctx, YELLOW, 48, 8);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11PixelShader_Release(depth_pixel);
#else
    draw(ctx, GREEN, 8, 16);
    draw(ctx, RED, 48, 8);
#endif
    uint64_t error = verify(ctx, stage, color, 0);
    if (error) return error;

    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
    draw(ctx, WHITE, 0, SIDE);
    if ((error = verify(ctx, stage, color, 1))) return error;
    draw(ctx, BLUE, 0, SIDE);
    if ((error = verify(ctx, stage, color, 2))) return error;
    draw(ctx, GREEN, 0, SIDE);
    if ((error = verify(ctx, stage, color, 3))) return error;
    if (FAILED(IDXGISwapChain_Present(chain, 0, 0))) return 13;
#else
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 0.75f, 0xa5);
    draw(ctx, RED, 0, 56);
    draw(ctx, GREEN, 16, 32);
    draw(ctx, BLUE, 8, 24);
    draw(ctx, YELLOW, 8, 24); // Equal Z must fail the default LESS test.
    draw(ctx, WHITE, 0, SIDE);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_STENCIL, 1, 0x3c);
    draw(ctx, CYAN, 0, 56);
    uint64_t error = verify(ctx, stage, color, 0);
    if (error)
        return error;

    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 0.375f, 0);
    draw(ctx, RED, 0, SIDE);
    draw(ctx, MAGENTA, 16, 24);
    error = verify(ctx, stage, color, 1);
    if (error)
        return error;
#ifdef BLACK_DEPTH_SAMPLE
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = PLANE,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, UINT32_MAX}};
    ID3D11ShaderResourceView *srv;
    required = D3D11_FORMAT_SUPPORT_TEXTURE2D | D3D11_FORMAT_SUPPORT_SHADER_SAMPLE;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, sr.Format, &support)) ||
        (support & required) != required ||
        (PLANE != DXGI_FORMAT_R32_FLOAT && PLANE != DXGI_FORMAT_R16_UNORM &&
         (support & D3D11_FORMAT_SUPPORT_RENDER_TARGET)) ||
        ID3D11Device_CreateShaderResourceView(dev, RES(depth), NULL, NULL) != E_INVALIDARG ||
        ID3D11Device_CreateShaderResourceView(dev, RES(depth), &sr, NULL) != S_FALSE ||
        ID3D11Device_CreateShaderResourceView(dev, RES(depth), &sr, &srv) != S_OK)
        return 50;
    ID3D11ShaderResourceView_GetDesc(srv, &sr);
    if (sr.Format != PLANE || sr.Texture2D.MipLevels != 1 ||
        sr.Texture2D.MostDetailedMip || sr.ViewDimension != D3D11_SRV_DIMENSION_TEXTURE2D)
        return 51;
    D3D11_SHADER_RESOURCE_VIEW_DESC bad = sr;
    bad.Format = DEPTH;
    if (ID3D11Device_CreateShaderResourceView(dev, RES(depth), &bad, NULL) != E_INVALIDARG)
        return 52;
    static const D3D11_INPUT_ELEMENT_DESC uv[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    D3D11_SAMPLER_DESC point = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    ID3D11SamplerState *sampler;
    ID3D11InputLayout *blit;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, uv, 2, blit_vs, sizeof(blit_vs), &blit)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &point, &sampler)))
        return 53;
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    for (UINT pass = 2; pass <= 5; ++pass) {
        if (pass == 3) {
            // Clear between reads without replacing the descriptor.
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 0.53125f, 0);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_STENCIL, 0, 0xb7);
        } else if (pass == 4) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
            ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
            if (ID3D11ShaderResourceView_Release(srv) ||
                FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(depth), &sr, &srv)))
                return 54;
            ID3D11DeviceContext_IASetInputLayout(ctx, layout);
            ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
            ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 0.75f, 0);
            draw(ctx, GREEN, 0, SIDE / 2);
        } else if (pass == 5) {
            ID3D11ShaderResourceView *none = NULL;
            ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
            if (ID3D11ShaderResourceView_Release(srv) || ID3D11DepthStencilView_Release(dsv) ||
                ID3D11Texture2D_Release(depth) ||
                FAILED(ID3D11Device_CreateTexture2D(dev, &actual, NULL, &depth)) ||
                FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &dsv)) ||
                FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(depth), &sr, &srv)))
                return 55;
        }
        if (pass != 3) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
            // First use the same color target without sampling depth.
            // Exercise both a short pass and one already being recorded
            // on the worker when the depth dependency becomes known.
            if (pass == 2 || pass == 4)
                for (UINT i = 0; i < (pass == 2 ? 1u : 160u); ++i)
                    draw(ctx, GREEN, 0, SIDE);
            ID3D11DeviceContext_IASetInputLayout(ctx, blit);
            ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
            ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
            ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
        }
        draw(ctx, BLACK, 0, SIDE);
        if ((error = verify(ctx, stage, color, pass)))
            return error;
    }
    ID3D11ShaderResourceView_Release(srv);
    ID3D11SamplerState_Release(sampler);
    ID3D11InputLayout_Release(blit);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
#endif
#ifdef BLACK_DEPTH_STATE
    ID3D11DepthStencilState *greater, *off;
    D3D11_DEPTH_STENCIL_DESC z = {.DepthEnable = TRUE, .DepthFunc = D3D11_COMPARISON_GREATER,
                                  .DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ZERO};
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &z, &greater))) return 30;
    z.DepthEnable = FALSE;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &z, &off))) return 31;
    ID3D11RasterizerState *front, *reverse;
    D3D11_RASTERIZER_DESC r = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_FRONT,
                               .DepthClipEnable = TRUE};
    if (FAILED(ID3D11Device_CreateRasterizerState(dev, &r, &front))) return 32;
    r.FrontCounterClockwise = TRUE;
    if (FAILED(ID3D11Device_CreateRasterizerState(dev, &r, &reverse))) return 33;

    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
    draw(ctx, GREEN, 0, SIDE);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, greater, 0);
    draw(ctx, BLUE, 8, 32);
    draw(ctx, MAGENTA, 16, 16); // The blue strip must not have written its depth.
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, off, 0);
    ID3D11DeviceContext_RSSetState(ctx, front);
    draw(ctx, RED, 0, SIDE);
    ID3D11DeviceContext_RSSetState(ctx, reverse);
    draw(ctx, CYAN, 48, 8);
    ID3D11DeviceContext_RSSetState(ctx, front);
    draw(ctx, RED, 48, 8);
    ID3D11DeviceContext_RSSetState(ctx, NULL);
    draw(ctx, BLUE, 56, 8);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, NULL, 0);
    draw(ctx, RED, 0, SIDE);
    error = verify(ctx, stage, color, 2);
    if (error) return error;
    ID3D11RasterizerState_Release(front);
    ID3D11RasterizerState_Release(reverse);
    ID3D11DepthStencilState_Release(greater);
    ID3D11DepthStencilState_Release(off);
#ifdef BLACK_STENCIL
    const D3D11_DEPTH_STENCILOP_DESC replace = {D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_KEEP,
                                               D3D11_STENCIL_OP_REPLACE, D3D11_COMPARISON_ALWAYS};
    D3D11_DEPTH_STENCIL_DESC s = {.StencilEnable = TRUE, .StencilReadMask = 255,
        .StencilWriteMask = 255, .FrontFace = replace, .BackFace = replace};
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_STENCIL, 0, 0x42);
    // Seed the saturating and wrapping operations at both byte boundaries.
    for (UINT i = 3; i <= 7; ++i) {
        if (i == 5) continue;
        if (!stencil(dev, ctx, &s, i == 3 || i == 6 ? 255 : 0)) return 40;
        draw(ctx, GREEN, i*8, 8);
    }
    for (UINT i = 0; i < 8; ++i) {
        s.FrontFace.StencilPassOp = D3D11_STENCIL_OP_KEEP + i;
        if (!stencil(dev, ctx, &s, 0x34)) return 41;
        draw(ctx, GREEN, i*8, 8);
    }
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
    static const BYTE ops[8] = {0x42, 0, 0x34, 255, 0, 0xbd, 0, 255};
    if (!verify_stencil(dev, ctx, ops)) return 42;
    if ((error = verify(ctx, stage, color, 3))) return error;

    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_STENCIL, 0, 100);
    s.StencilWriteMask = 0;
    for (UINT j = 0; j < 3; ++j) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
        for (UINT i = 0; i < 8; ++i) {
            s.FrontFace.StencilFunc = D3D11_COMPARISON_NEVER + i;
            if (!stencil(dev, ctx, &s, 99+j)) return 43;
            draw(ctx, CYAN, i*8, 8);
        }
        if ((error = verify(ctx, stage, color, 4+j))) return error;
    }

    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, .5f, 0xa5);
    s.DepthEnable = TRUE;
    s.DepthFunc = D3D11_COMPARISON_LESS;
    s.StencilReadMask = 0x0f;
    s.StencilWriteMask = 0xf0;
    s.FrontFace = (D3D11_DEPTH_STENCILOP_DESC){D3D11_STENCIL_OP_ZERO, D3D11_STENCIL_OP_INVERT,
        D3D11_STENCIL_OP_REPLACE, D3D11_COMPARISON_EQUAL};
    s.BackFace = (D3D11_DEPTH_STENCILOP_DESC){D3D11_STENCIL_OP_REPLACE, D3D11_STENCIL_OP_INVERT,
        D3D11_STENCIL_OP_ZERO, D3D11_COMPARISON_NOT_EQUAL};
    r.CullMode = D3D11_CULL_NONE;
    if (FAILED(ID3D11Device_CreateRasterizerState(dev, &r, &reverse))) return 44;
    static const BYTE refs[8] = {0x44, 0x45, 0x35, 0x65, 0x15, 0x34, 0x34, 0xa4};
    for (UINT i = 0; i < 8; ++i) {
        if (i == 4) ID3D11DeviceContext_RSSetState(ctx, reverse);
        if (i == 7) {
            s.StencilReadMask = 0xf0;
            s.StencilWriteMask = 0x0f;
        }
        if (!stencil(dev, ctx, &s, refs[i])) return 45;
        draw(ctx, i == 1 || i == 5 ? RED : GREEN, i*8, 8);
    }
    ID3D11DeviceContext_RSSetState(ctx, NULL);
    ID3D11RasterizerState_Release(reverse);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
    static const BYTE faces[8] = {0x05, 0x55, 0x35, 0x65, 0x15, 0x55, 0x05, 0xa4};
    if (!verify_stencil(dev, ctx, faces)) return 46;
    if ((error = verify(ctx, stage, color, 7))) return error;

    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, black);
    s.FrontFace.StencilFunc = D3D11_COMPARISON_NEVER;
    if (!stencil(dev, ctx, &s, 0)) return 47;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    draw(ctx, CYAN, 0, SIDE/2);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
    draw(ctx, CYAN, SIDE/2, SIDE/2);
    if ((error = verify(ctx, stage, color, 8))) return error;
#endif
#endif
#endif
#ifdef BLACK_DEPTH_PRESENT
    if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
        return 57;
#endif
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(pixel);
    ID3D11VertexShader_Release(vertex);
    if (ID3D11DepthStencilView_Release(dsv) || ID3D11Texture2D_Release(depth))
        return 11;
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(color);
#if defined(BLACK_DEPTH_ONLY) || defined(BLACK_DEPTH_PRESENT)
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
#endif
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
#ifdef BLACK_DEPTH_ONLY
    return 0xd1120000 | (4 * SIDE * SIDE);
#elif defined(BLACK_STENCIL)
    return 0xd1100000 | (9 * SIDE * SIDE);
#elif defined(BLACK_DEPTH_SAMPLE)
    return 0xd1100000 | (6 * SIDE * SIDE);
#elif defined(BLACK_DEPTH_STATE)
    return 0xd1100000 | (3 * SIDE * SIDE);
#else
    return 0xd1100000 | (2 * SIDE * SIDE);
#endif
}
