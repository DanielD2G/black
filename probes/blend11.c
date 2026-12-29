#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stddef.h>
#include <stdint.h>
#include "shaders.h"

_Static_assert(sizeof(D3D11_BLEND_DESC) == 264, "blend descriptor ABI");
_Static_assert(offsetof(ID3D11DeviceVtbl, CreateBlendState) == 20 * 8, "CreateBlendState slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, OMSetBlendState) == 35 * 8, "OMSetBlendState slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, OMGetBlendState) == 91 * 8, "OMGetBlendState slot");

enum { ALPHA_BLEND, FACTOR_BLEND, ADD_BLEND, REVERSE_BLEND, MASK_BLEND, DEFAULT_BLEND };
static const D3D11_BLEND_DESC desc[] = {
    [ALPHA_BLEND] = {.RenderTarget[0] = {
        TRUE, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}},
    [FACTOR_BLEND] = {.RenderTarget[0] = {
        TRUE, D3D11_BLEND_BLEND_FACTOR, D3D11_BLEND_INV_BLEND_FACTOR, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_BLEND_FACTOR, D3D11_BLEND_INV_BLEND_FACTOR, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}},
    [ADD_BLEND] = {.RenderTarget[0] = {
        TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}},
    [REVERSE_BLEND] = {.RenderTarget[0] = {
        TRUE, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_REV_SUBTRACT,
        D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL}},
    [MASK_BLEND] = {.RenderTarget[0] = {
        FALSE, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_BLEND_OP_ADD,
        D3D11_COLOR_WRITE_ENABLE_RED | D3D11_COLOR_WRITE_ENABLE_BLUE}},
};

static const FLOAT src[4] = {64 / 255.f, 128 / 255.f, 96 / 255.f, 128 / 255.f};
static const FLOAT dst[4] = {192 / 255.f, 48 / 255.f, 224 / 255.f, 64 / 255.f};
static const FLOAT factors[][4] = {{0, 1, 0.25f, 0.75f}, {1, 0, 0.75f, 0.25f}};
static const struct {
    UINT state;
    const FLOAT *factor;
    UINT mask;
    BYTE rgba[4];
} strips[] = {
    {ALPHA_BLEND,   NULL,       ~0u, {128, 88, 160, 160}},
    {FACTOR_BLEND,  factors[0], ~0u, {192, 128, 192, 112}},
    {FACTOR_BLEND,  factors[1], ~0u, {64, 48, 128, 80}},
    {ADD_BLEND,     NULL,       ~0u, {255, 176, 255, 128}},
    {REVERSE_BLEND, NULL,       ~0u, {128, 0, 128, 192}},
    {MASK_BLEND,    NULL,       ~0u, {64, 48, 96, 64}},
    {ALPHA_BLEND,   NULL,         0, {192, 48, 224, 64}},
    {DEFAULT_BLEND, NULL,       ~0u, {64, 128, 96, 128}},
};

static int describe(ID3D11BlendState *state, const D3D11_RENDER_TARGET_BLEND_DESC *want) {
    D3D11_BLEND_DESC got;
    ID3D11BlendState_GetDesc(state, &got);
    const D3D11_RENDER_TARGET_BLEND_DESC *rt = &got.RenderTarget[0];
    return !got.AlphaToCoverageEnable && !got.IndependentBlendEnable && rt->BlendEnable == want->BlendEnable &&
           rt->SrcBlend == want->SrcBlend && rt->DestBlend == want->DestBlend && rt->BlendOp == want->BlendOp &&
           rt->SrcBlendAlpha == want->SrcBlendAlpha && rt->DestBlendAlpha == want->DestBlendAlpha &&
           rt->BlendOpAlpha == want->BlendOpAlpha && rt->RenderTargetWriteMask == want->RenderTargetWriteMask;
}

static int identity(ID3D11Device *dev, ID3D11BlendState *state) {
    ID3D11Device *parent;
    ID3D11BlendState *again;
    ID3D11DeviceChild *child;
    IUnknown *unknown;
    ID3D11BlendState_GetDevice(state, &parent);
    if (parent != dev || ID3D11Device_Release(parent) != 1)
        return 0;
    return ID3D11Device_CreateBlendState(dev, &desc[ALPHA_BLEND], &again) == S_OK &&
           again == state && ID3D11BlendState_Release(again) == 1 &&
           ID3D11BlendState_AddRef(state) == 2 && ID3D11BlendState_Release(state) == 1 &&
           SUCCEEDED(ID3D11BlendState_QueryInterface(state, &IID_IUnknown, (void **)&unknown)) &&
           unknown == (IUnknown *)state && IUnknown_Release(unknown) == 1 &&
           SUCCEEDED(ID3D11BlendState_QueryInterface(state, &IID_ID3D11BlendState, (void **)&again)) &&
           again == state && ID3D11BlendState_Release(again) == 1 &&
           SUCCEEDED(ID3D11BlendState_QueryInterface(state, &IID_ID3D11DeviceChild, (void **)&child)) &&
           child == (ID3D11DeviceChild *)state && ID3D11DeviceChild_Release(child) == 1 &&
           ID3D11BlendState_QueryInterface(state, &IID_ID3D11Device, (void **)&again) == E_NOINTERFACE && !again;
}

static int current(ID3D11DeviceContext *ctx, ID3D11BlendState *state, const FLOAT *factor, UINT mask) {
    ID3D11BlendState *got;
    FLOAT values[4];
    UINT samples;
    ID3D11DeviceContext_OMGetBlendState(ctx, &got, values, &samples);
    if (got != state || samples != mask || (got && ID3D11BlendState_Release(got) != 2))
        return 0;
    for (UINT i = 0; i < 4; ++i)
        if (values[i] != (factor ? factor[i] : 1.f))
            return 0;
    return 1;
}

static uint64_t verify(const D3D11_MAPPED_SUBRESOURCE *map) {
    if (!map->pData || map->RowPitch < 64 * 4)
        return 13;
    for (UINT y = 0; y < 64; ++y) {
        const BYTE *row = (const BYTE *)map->pData + y * map->RowPitch;
        for (UINT x = 0; x < 64; ++x) {
            UINT strip = x / 8;
            int tolerance = strip < 3;
            for (UINT c = 0; c < 4; ++c) {
                UINT expected = strips[strip].rgba[c], actual = row[x * 4 + c];
                int delta = (int)actual - (int)expected;
                if (delta < -tolerance || delta > tolerance)
                    return (0xeeull << 56) | ((uint64_t)x << 40) | ((uint64_t)y << 32) |
                           (c << 16) | (expected << 8) | actual;
            }
        }
    }
    return 0x424c4431;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    if (ID3D11Device_CreateBlendState(dev, &desc[ALPHA_BLEND], NULL) != S_FALSE)
        return 2;
    ID3D11BlendState *states[DEFAULT_BLEND + 1] = {0};
    for (UINT i = 0; i < DEFAULT_BLEND; ++i) {
        if (ID3D11Device_CreateBlendState(dev, &desc[i], &states[i]) != S_OK || !states[i])
            return 3;
        if (!describe(states[i], &desc[i].RenderTarget[0]))
            return 4;
    }
    if (!identity(dev, states[ALPHA_BLEND]))
        return 5;
    if (!current(ctx, NULL, NULL, ~0u))
        return 6;

    ID3D11Texture2D *target, *stage;
    ID3D11RenderTargetView *rtv;
    D3D11_TEXTURE2D_DESC image = {.Width = 64, .Height = 64, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &image, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv)))
        return 7;
    image.BindFlags = 0;
    image.Usage = D3D11_USAGE_STAGING;
    image.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &image, NULL, &stage)))
        return 8;

    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *input;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, uniform_ps, sizeof(uniform_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)))
        return 9;
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    ID3D11Buffer *vb, *cb;
    D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &vb)))
        return 10;
    buffer.ByteWidth = sizeof(src);
    buffer.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    data.pSysMem = src;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &cb)))
        return 10;
    UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &cb);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, dst);
    for (UINT i = 0; i < 8; ++i) {
        D3D11_VIEWPORT vp = {i * 8, 0, 8, 64, 0, 1};
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
        ID3D11BlendState *state = states[strips[i].state];
        ID3D11DeviceContext_OMSetBlendState(ctx, state, strips[i].factor, strips[i].mask);
        if (!current(ctx, state, strips[i].factor, strips[i].mask))
            return 0x100 + i;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    ID3D11DeviceContext_OMSetBlendState(ctx, states[FACTOR_BLEND], factors[0], 0x12345678);
    if (!current(ctx, states[FACTOR_BLEND], factors[0], 0x12345678))
        return 11;
    ID3D11DeviceContext_ClearState(ctx);
    if (!current(ctx, NULL, NULL, ~0u))
        return 12;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)stage, (ID3D11Resource *)target);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ, 0, &map)))
        return 13;
    uint64_t result = verify(&map);
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, 0);
    for (UINT i = 0; i < DEFAULT_BLEND; ++i)
        if (ID3D11BlendState_Release(states[i]) != 0)
            return 14;
    ID3D11Buffer_Release(cb);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11PixelShader_Release(pixel);
    ID3D11VertexShader_Release(vertex);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return result;
}
