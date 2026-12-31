#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define COUNT(a) (sizeof(a) / sizeof(*(a)))
enum { SIDE = 16 };

// Every color format that has both a render target and a sampled view.
// D3D11 requires the first group. The rest depend on the adapter.
static const struct {
    DXGI_FORMAT base, view;
    BYTE channels, required, alpha;
} formats[] = {
    {FMT(R8G8B8A8_UNORM), FMT(R8G8B8A8_UNORM), 4, 1, 204},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_UNORM_SRGB), 4, 1, 204},
    {FMT(B8G8R8A8_TYPELESS), FMT(B8G8R8A8_UNORM), 4, 1, 204},
    {FMT(B8G8R8A8_TYPELESS), FMT(B8G8R8A8_UNORM_SRGB), 4, 1, 204},
    {FMT(B8G8R8A8_UNORM), FMT(B8G8R8A8_UNORM), 4, 1, 204},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_FLOAT), 4, 1, 204},
    {FMT(R11G11B10_FLOAT), FMT(R11G11B10_FLOAT), 3, 1, 255},
    {FMT(R10G10B10A2_TYPELESS), FMT(R10G10B10A2_UNORM), 4, 1, 170},
    {FMT(R10G10B10A2_UNORM), FMT(R10G10B10A2_UNORM), 4, 1, 170},
    {FMT(R8_TYPELESS), FMT(R8_UNORM), 1, 1, 255},
    {FMT(R8_UNORM), FMT(R8_UNORM), 1, 1, 255},
    {FMT(R8G8_TYPELESS), FMT(R8G8_UNORM), 2, 1, 255},
    {FMT(R8G8_UNORM), FMT(R8G8_UNORM), 2, 1, 255},
    {FMT(R16_TYPELESS), FMT(R16_FLOAT), 1, 1, 255},
    {FMT(R16_FLOAT), FMT(R16_FLOAT), 1, 1, 255},
    {FMT(R16G16_TYPELESS), FMT(R16G16_FLOAT), 2, 1, 255},
    {FMT(R16G16_FLOAT), FMT(R16G16_FLOAT), 2, 1, 255},
    {FMT(R16_TYPELESS), FMT(R16_UNORM), 1, 0, 255},
    {FMT(R16G16_TYPELESS), FMT(R16G16_UNORM), 2, 0, 255},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_UNORM), 4, 0, 204},
    {FMT(R32_TYPELESS), FMT(R32_FLOAT), 1, 0, 255},
    {FMT(R32_FLOAT), FMT(R32_FLOAT), 1, 0, 255},
    {FMT(R32G32_TYPELESS), FMT(R32G32_FLOAT), 2, 0, 255},
    {FMT(R32G32B32A32_TYPELESS), FMT(R32G32B32A32_FLOAT), 4, 0, 204},
    {FMT(R8_SNORM), FMT(R8_SNORM), 1, 0, 255},
    {FMT(R8G8_SNORM), FMT(R8G8_SNORM), 2, 0, 255},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_SNORM), 4, 0, 204},
    {FMT(R8G8B8A8_SNORM), FMT(R8G8B8A8_SNORM), 4, 0, 204},
    {FMT(R16_SNORM), FMT(R16_SNORM), 1, 0, 255},
    {FMT(R16G16_SNORM), FMT(R16G16_SNORM), 2, 0, 255},
    {FMT(R16G16B16A16_SNORM), FMT(R16G16B16A16_SNORM), 4, 0, 204},
};

typedef struct {
    ID3D11Texture2D *texture;
    ID3D11RenderTargetView *rtv;
    ID3D11ShaderResourceView *srv;
    UINT index;
} Target;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *stage;
static Target main_target;
static ID3D11VertexShader *blit, *triangle;
static ID3D11PixelShader *sample, *many, *eight, *shadow;
static ID3D11BlendState *add;

static int create(Target *t, DXGI_FORMAT base, DXGI_FORMAT view) {
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = base, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    D3D11_RENDER_TARGET_VIEW_DESC rt = {.Format = view, .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = view, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D,
                                         .Texture2D = {0, 1}};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t->texture)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(t->texture), &rt, &t->rtv)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(t->texture), &sr, &t->srv)))
        return 0;
    ID3D11RenderTargetView_GetDesc(t->rtv, &rt);
    ID3D11ShaderResourceView_GetDesc(t->srv, &sr);
    return rt.Format == view && sr.Format == view;
}

static int release(Target t) {
    return !ID3D11ShaderResourceView_Release(t.srv) && !ID3D11RenderTargetView_Release(t.rtv) &&
           !ID3D11Texture2D_Release(t.texture);
}

static void draw(const Target *dst, const Target *src) {
    ID3D11DeviceContext_VSSetShader(ctx, blit, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, sample, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &dst->rtv, NULL);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &src->srv);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
    ID3D11ShaderResourceView *none = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
}

static UINT verify(const Target *t, const BYTE want[4]) {
    draw(&main_target, t);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(main_target.texture));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 1;
    UINT error = 0;
    for (UINT y = 0; y < SIDE && !error; ++y) {
        const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
        for (UINT x = 0; x < SIDE * 4 && !error; ++x) {
            int delta = row[x] - want[x % 4];
            if (delta < -3 || delta > 3)
                error = 0x80000000 | x % 4 << 24 | (UINT)want[x % 4] << 8 | row[x];
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

static UINT supported(UINT i) {
    UINT flags, typeless;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, formats[i].view, &flags)) ||
        FAILED(ID3D11Device_CheckFormatSupport(dev, formats[i].base, &typeless)) ||
        !(typeless & D3D11_FORMAT_SUPPORT_TEXTURE2D))
        return 0;
    const UINT required = D3D11_FORMAT_SUPPORT_TEXTURE2D | D3D11_FORMAT_SUPPORT_SHADER_SAMPLE |
                          D3D11_FORMAT_SUPPORT_RENDER_TARGET;
    return (flags & required) == required ? flags : 0;
}

static uint64_t test(UINT i) {
    UINT flags = supported(i);
    if (!flags)
        return formats[i].required ? 0x100 + i : 0;
    Target t = {0};
    if (!create(&t, formats[i].base, formats[i].view))
        return 0x200 + i;
    static const FLOAT first[] = {0.2f, 0, 0.6f, 0.4f}, second[] = {0, 0.4f, 0, 0.4f};
    static const FLOAT whole[] = {0.2f, 0.4f, 0.6f, 0.8f};
    if (flags & D3D11_FORMAT_SUPPORT_BLENDABLE) {
        // One full-screen pass adds the second color to the cleared first one.
        Target source = {0};
        if (!create(&source, FMT(R16G16B16A16_FLOAT), FMT(R16G16B16A16_FLOAT)))
            return 0x300 + i;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, source.rtv, second);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, t.rtv, first);
        ID3D11DeviceContext_OMSetBlendState(ctx, add, NULL, UINT32_MAX);
        draw(&t, &source);
        ID3D11DeviceContext_OMSetBlendState(ctx, NULL, NULL, UINT32_MAX);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
        if (!release(source))
            return 0x400 + i;
    } else {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, t.rtv, whole);
    }
    const BYTE want[4] = {51, formats[i].channels > 1 ? 102 : 0, formats[i].channels > 2 ? 153 : 0,
                          formats[i].alpha};
    uint64_t error = verify(&t, want);
    if (error)
        return 0xc000000000000000ull | (uint64_t)i << 32 | error;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    return release(t) ? 0 : 0x500 + i;
}

// Four targets with unrelated formats share one pass. The shader writes red,
// green, blue and yellow.
static uint64_t together(UINT first) {
    static const BYTE colors[][4] = {{255, 0, 0, 255}, {0, 255, 0, 255}, {0, 0, 255, 255}, {255, 255, 0, 255}};
    Target t[4] = {{0}};
    ID3D11RenderTargetView *views[4];
    UINT count = 0;
    for (UINT i = first; count < 4; i = (i + 1) % COUNT(formats)) {
        if (!supported(i))
            continue;
        t[count].index = i;
        if (!create(&t[count], formats[i].base, formats[i].view))
            return 0x600 + i;
        views[count] = t[count].rtv;
        ++count;
    }
    ID3D11DeviceContext_VSSetShader(ctx, triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, many, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 4, views, NULL);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    for (UINT j = 0; j < 4; ++j) {
        UINT i = t[j].index, n = formats[i].channels;
        const BYTE want[4] = {colors[j][0], n > 1 ? colors[j][1] : 0, n > 2 ? colors[j][2] : 0, 255};
        uint64_t error = verify(&t[j], want);
        if (error)
            return 0xd000000000000000ull | (uint64_t)(first << 8 | i) << 32 | error;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    for (UINT j = 0; j < 4; ++j)
        if (!release(t[j]))
            return 0x700 + first;
    return 0;
}

// Slots 0 and 2 stay empty. Slot 1 blends, slot 3 writes red only, and the
// pending color and depth clears must reach their own attachments.
static uint64_t sparse(void) {
    static const D3D11_BLEND_DESC desc = {.IndependentBlendEnable = TRUE, .RenderTarget = {
        [1] = {TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_ONE,
               D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL},
        [3] = {.RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_RED}}};
    static const FLOAT clear[] = {0.2f, 0, 0.6f, 0.4f};
    static const BYTE want[][4] = {{51, 255, 153, 255}, {255, 0, 153, 102}};
    D3D11_TEXTURE2D_DESC z = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(D32_FLOAT_S8X24_UINT), .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_DEPTH_STENCIL};
    Target t[2] = {{0}};
    ID3D11Texture2D *depth;
    ID3D11DepthStencilView *dsv;
    ID3D11BlendState *state;
    if (!create(&t[0], FMT(R8G8B8A8_UNORM), FMT(R8G8B8A8_UNORM)) ||
        !create(&t[1], FMT(R16G16B16A16_FLOAT), FMT(R16G16B16A16_FLOAT)) ||
        FAILED(ID3D11Device_CreateBlendState(dev, &desc, &state)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)))
        return 0x800;
    ID3D11RenderTargetView *views[8] = {NULL, t[0].rtv, NULL, t[1].rtv};
    ID3D11DeviceContext_VSSetShader(ctx, triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, many, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 8, views, dsv);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1, 0);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, t[0].rtv, clear);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, t[1].rtv, clear);
    ID3D11DeviceContext_OMSetBlendState(ctx, state, NULL, UINT32_MAX);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetBlendState(ctx, NULL, NULL, UINT32_MAX);
    for (UINT i = 0; i < 2; ++i) {
        uint64_t error = verify(&t[i], want[i]);
        if (error)
            return 0xe000000000000000ull | (uint64_t)i << 32 | error;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    if (ID3D11DepthStencilView_Release(dsv) || ID3D11Texture2D_Release(depth) ||
        ID3D11BlendState_Release(state) || !release(t[0]) || !release(t[1]))
        return 0x801;
    return 0;
}

// All eight slots. The last one has its own blend state.
static uint64_t full(void) {
    static D3D11_BLEND_DESC desc = {.IndependentBlendEnable = TRUE};
    for (UINT i = 0; i < 8; ++i)
        desc.RenderTarget[i].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL;
    desc.RenderTarget[7].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_GREEN;
    static const FLOAT clear[] = {0.2f, 0, 0.6f, 0.4f};
    static Target t[8];
    ID3D11RenderTargetView *views[8];
    ID3D11BlendState *state;
    if (FAILED(ID3D11Device_CreateBlendState(dev, &desc, &state)))
        return 0xc00;
    for (UINT i = 0; i < 8; ++i) {
        DXGI_FORMAT format = i % 2 ? FMT(R16G16B16A16_FLOAT) : FMT(R8G8B8A8_UNORM);
        if (!create(&t[i], format, format))
            return 0xc01 + i;
        views[i] = t[i].rtv;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, t[i].rtv, clear);
    }
    ID3D11DeviceContext_VSSetShader(ctx, triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, eight, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 8, views, NULL);
    ID3D11DeviceContext_OMSetBlendState(ctx, state, NULL, UINT32_MAX);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11DeviceContext_OMSetBlendState(ctx, NULL, NULL, UINT32_MAX);
    for (UINT i = 0; i < 8; ++i) {
        BYTE want[4] = {(BYTE)(i * 255 / 8), (BYTE)((8 - i) * 255 / 8), 255, 255};
        if (i == 7)
            want[0] = 51, want[2] = 153, want[3] = 102;
        uint64_t error = verify(&t[i], want);
        if (error)
            return 0x9000000000000000ull | (uint64_t)i << 32 | error;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    for (UINT i = 0; i < 8; ++i)
        if (!release(t[i]))
            return 0xc10 + i;
    return ID3D11BlendState_Release(state) ? 0xc20 : 0;
}

// The GPU fills the levels of a color texture, first from texels of the CPU and
// then from what a pass left in level zero.
static uint64_t levels(DXGI_FORMAT base) {
    static const FLOAT clear[] = {0.2f, 0.4f, 0.6f, 0.8f};
    static const BYTE want[][4] = {{100, 100, 100, 100}, {51, 102, 153, 204}};
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .ArraySize = 1, .Format = base,
        .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
        .MiscFlags = D3D11_RESOURCE_MISC_GENERATE_MIPS};
    D3D11_RENDER_TARGET_VIEW_DESC rt = {.Format = FMT(R8G8B8A8_UNORM),
                                        .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = FMT(R8G8B8A8_UNORM),
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, UINT32_MAX}};
    Target t = {0};
    ID3D11ShaderResourceView *all, *bad;
    UINT flags, stripes[SIDE * SIDE];
    for (UINT i = 0; i < COUNT(stripes); ++i)
        stripes[i] = i % 2 ? 0 : 0xc8c8c8c8;
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, rt.Format, &flags)) ||
        !(flags & D3D11_FORMAT_SUPPORT_MIP_AUTOGEN) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t.texture)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(t.texture), &rt, &t.rtv)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(t.texture), &sr, &all)))
        return 0xd00;
    ID3D11Texture2D_GetDesc(t.texture, &desc);
    ID3D11ShaderResourceView_GetDesc(all, &sr);
    if (desc.MipLevels != 5 || desc.MiscFlags != D3D11_RESOURCE_MISC_GENERATE_MIPS || sr.Texture2D.MipLevels != 5)
        return 0xd01;
    sr.Texture2D.MostDetailedMip = 5;
    if (ID3D11Device_CreateShaderResourceView(dev, RES(t.texture), &sr, &bad) != E_INVALIDARG)
        return 0xd02;
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(t.texture), 0, NULL, stripes, SIDE * 4, 0);
    for (UINT i = 0; i < 2; ++i) {
        if (i)
            ID3D11DeviceContext_ClearRenderTargetView(ctx, t.rtv, clear);
        ID3D11DeviceContext_GenerateMips(ctx, all);
        for (UINT level = 1; level < 5; ++level) {
            sr.Texture2D = (D3D11_TEX2D_SRV){level, 1};
            if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(t.texture), &sr, &t.srv)))
                return 0xd10 + level;
            uint64_t error = verify(&t, want[i]);
            if (error)
                return 0x8000000000000000ull | (uint64_t)(i << 8 | level) << 32 | error;
            ID3D11ShaderResourceView_Release(t.srv);
        }
    }
    // Clear different levels without sampling between them. Draw to level
    // one from level zero, then check that siblings kept their own pixels.
    Target mip[5] = {0};
    static const FLOAT red[] = {1, 0, 0, 1}, green[] = {0, 1, 0, 1};
    static const BYTE r[] = {255, 0, 0, 255}, g[] = {0, 255, 0, 255};
    rt.Texture2D.MipSlice = desc.MipLevels;
    ID3D11RenderTargetView *invalid = t.rtv;
    if (ID3D11Device_CreateRenderTargetView(dev, RES(t.texture), &rt, &invalid) != E_INVALIDARG || invalid)
        return 0xd21;
    for (UINT i = 0; i < 5; ++i) {
        rt.Texture2D.MipSlice = i;
        sr.Texture2D = (D3D11_TEX2D_SRV){i, 1};
        if (ID3D11Device_CreateRenderTargetView(dev, RES(t.texture), &rt, &mip[i].rtv) ||
            ID3D11Device_CreateShaderResourceView(dev, RES(t.texture), &sr, &mip[i].srv))
            return 0xd30 + i;
        D3D11_RENDER_TARGET_VIEW_DESC actual;
        ID3D11RenderTargetView_GetDesc(mip[i].rtv, &actual);
        if (actual.Texture2D.MipSlice != i || actual.Format != rt.Format)
            return 0xd40 + i;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, mip[i].rtv, i == 0 ? red : green);
    }
    D3D11_VIEWPORT vp = {0, 0, SIDE / 2, SIDE / 2, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    draw(&mip[1], &mip[0]);
    vp.Width = vp.Height = SIDE;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    for (UINT i = 0; i < 5; ++i) {
        uint64_t error = verify(&mip[i], i < 2 ? r : g);
        if (error)
            return 0x9000000000000000ull | (uint64_t)i << 32 | error;
        ID3D11ShaderResourceView_Release(mip[i].srv);
        ID3D11RenderTargetView_Release(mip[i].rtv);
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    t.srv = all;
    return release(t) ? 0 : 0xd20;
}

// Match two distinct sized images by their selected mips. Read the results
// through typed SRVs and ensure clearing a sibling keeps the MRT binding.
static uint64_t mip_pair(void) {
    Target t[2] = {{0}};
    ID3D11RenderTargetView *views[2], *sibling;
    const DXGI_FORMAT base[] = {FMT(R10G10B10A2_TYPELESS), FMT(R16G16_TYPELESS)};
    const DXGI_FORMAT view[] = {FMT(R10G10B10A2_UNORM), FMT(R16G16_FLOAT)};
    const BYTE want[][4] = {{255, 0, 0, 255}, {0, 255, 0, 255}};
    const FLOAT zero[4] = {0};
    for (UINT i = 0; i < 2; ++i) {
        UINT level = i + 1;
        D3D11_TEXTURE2D_DESC desc = {.Width = (SIDE << level) + 1, .Height = SIDE << level,
            .MipLevels = 4, .ArraySize = 1, .Format = base[i], .SampleDesc = {1, 0},
            .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE |
                         (i ? D3D11_BIND_UNORDERED_ACCESS : 0),
            .MiscFlags = D3D11_RESOURCE_MISC_GENERATE_MIPS};
        D3D11_RENDER_TARGET_VIEW_DESC rt = {.Format = view[i], .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D,
                                            .Texture2D = {level}};
        D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = view[i], .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D,
                                              .Texture2D = {level, 1}};
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t[i].texture)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(t[i].texture), &rt, &t[i].rtv)) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(t[i].texture), &sr, &t[i].srv)))
            return 0xd50 + i;
        views[i] = t[i].rtv;
        if (!i) {
            rt.Texture2D.MipSlice = 2;
            if (FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(t[i].texture), &rt, &sibling)))
                return 0xd52;
        }
    }
    ID3D11DeviceContext_VSSetShader(ctx, triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, many, NULL, 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 2, views, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, views[0], zero);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, sibling, zero);
    ID3D11DeviceContext_Draw(ctx, 3, 1);
    ID3D11RenderTargetView_Release(sibling);
    for (UINT i = 0; i < 2; ++i) {
        uint64_t error = verify(&t[i], want[i]);
        if (error || !release(t[i]))
            return 0xd60 + i + (error << 16);
    }
    return 0;
}

// Texels that nobody wrote read as zero: a target, a chain with one written
// level, and compressed blocks, whose zero bytes decode to opaque black.
static uint64_t unwritten(void) {
    static const BYTE want[][4] = {{0}, {0}, {0, 0, 0, 255}};
    static const UINT pixels[16] = {[0 ... 15] = UINT32_MAX};
    Target t[3] = {{0}};
    if (!create(&t[0], FMT(R8G8B8A8_UNORM), FMT(R8G8B8A8_UNORM)))
        return 0x900;
    for (UINT i = 1; i < 3; ++i) {
        D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 5, .ArraySize = 1,
            .Format = i == 1 ? FMT(R8G8B8A8_UNORM) : FMT(BC1_UNORM), .SampleDesc = {1, 0},
            .BindFlags = D3D11_BIND_SHADER_RESOURCE};
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &t[i].texture)) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(t[i].texture), NULL, &t[i].srv)))
            return 0x900 + i;
    }
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(t[1].texture), 2, NULL, pixels, 16, 0);
    for (UINT i = 0; i < 6; ++i) {
        uint64_t error = verify(&t[i % 3], want[i % 3]);
        if (error)
            return 0xa000000000000000ull | (uint64_t)i << 32 | error;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    if (!release(t[0]))
        return 0x903;
    for (UINT i = 1; i < 3; ++i)
        if (ID3D11ShaderResourceView_Release(t[i].srv) || ID3D11Texture2D_Release(t[i].texture))
            return 0x903 + i;
    return 0;
}

// A comparison with an empty slot fails for every function and sampler,
// including no sampler and one that does not compare.
static uint64_t unlit(ID3D11SamplerState *linear) {
    static const D3D11_COMPARISON_FUNC functions[] = {D3D11_COMPARISON_LESS, D3D11_COMPARISON_GREATER_EQUAL};
    static const FLOAT white[] = {1, 1, 1, 1};
    static const BYTE zero[4] = {0};
    ID3D11SamplerState *states[4] = {linear};
    for (UINT i = 0; i < 2; ++i) {
        D3D11_SAMPLER_DESC desc = {.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
            .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
            .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = functions[i], .MaxLOD = 16};
        if (FAILED(ID3D11Device_CreateSamplerState(dev, &desc, &states[i + 1])))
            return 0xa00 + i;
    }
    ID3D11PixelShader *copy = sample;
    Target empty = {0};
    uint64_t error = 0;
    sample = shadow;
    for (UINT i = 0; i < COUNT(states) && !error; ++i) {
        ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &states[i]);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, main_target.rtv, white);
        error = verify(&empty, zero);
        if (error)
            error |= 0xb000000000000000ull | (uint64_t)i << 32;
    }
    sample = copy;
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);
    for (UINT i = 1; i < 3; ++i)
        ID3D11SamplerState_Release(states[i]);
    return error;
}

uint64_t entry(void) {
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    // The first color texture without a shader view becomes the display target.
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &main_target.texture)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(main_target.texture), NULL, &main_target.rtv)))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, FMT(R32G32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    static const D3D11_BLEND_DESC blend = {.RenderTarget = {{TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE,
        D3D11_BLEND_OP_ADD, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
        D3D11_COLOR_WRITE_ENABLE_ALL}}};
    ID3D11InputLayout *input;
    ID3D11Buffer *vb;
    ID3D11SamplerState *linear;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &blit)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &triangle)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &sample)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, mrt11_ps, sizeof(mrt11_ps), NULL, &many)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, eight11_ps, sizeof(eight11_ps), NULL, &eight)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, shadow_ps, sizeof(shadow_ps), NULL, &shadow)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &verts, &data, &vb)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)) ||
        FAILED(ID3D11Device_CreateBlendState(dev, &blend, &add)))
        return 3;
    UINT stride = sizeof(quad[0]), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    for (UINT i = 0; i < COUNT(formats); ++i) {
        uint64_t error = test(i);
        if (error)
            return error;
    }
    for (UINT i = 0; i < COUNT(formats); ++i) {
        uint64_t error = together(i);
        if (error)
            return error;
    }
    // Twice, so the second pass starts from cached passes and framebuffers.
    for (UINT i = 0; i < 2; ++i) {
        uint64_t error = sparse();
        if (error)
            return error;
    }
    uint64_t error = full();
    if (!error)
        error = levels(FMT(R8G8B8A8_UNORM));
    if (!error)
        error = levels(FMT(R8G8B8A8_TYPELESS));
    if (!error)
        error = mip_pair();
    if (!error)
        error = unwritten();
    if (!error)
        error = unlit(linear);
    if (error)
        return error;
    // An empty texture slot reads as zero, whatever sampler is there.
    ID3D11SamplerState *none = NULL;
    static const FLOAT white[] = {1, 1, 1, 1};
    static const BYTE zero[4] = {0};
    Target empty = {0};
    for (UINT i = 0; i < 2; ++i) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, main_target.rtv, white);
        uint64_t error = verify(&empty, zero);
        if (error)
            return 0xf000000000000000ull | (uint64_t)i << 32 | error;
        ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &none);
    }
    return 0xc0105110;
}
