#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Clears that another one or a new texture replaces.
//   1. A pass clears its depth, draws without it, clears it to another value and
//      draws a scene. A second pass draws the same scene from the first value.
//      It may start from the depth of the first pass, but only for equal clears.
//   2. A cleared texture is released before anybody draws on it. A new one must
//      not show that color.
// Green is right. Otherwise it returns the frame and the pixel.

#define RES(p) ((ID3D11Resource *)(p))
#define FMT(x) DXGI_FORMAT_##x
#define TRY(call) do { if (FAILED(call)) return 0xbad0000 + __LINE__; } while (0)
// Enough draws for a pass to be worth a seed, and frames for it to be noticed.
enum { SIDE = 64, DRAWS = 80, FRAMES = 30, TEXTURES = 4 };
enum { GREEN = 0xff00ff00 };

typedef struct {
    ID3D11Texture2D *texture;
    ID3D11RenderTargetView *target;
    ID3D11ShaderResourceView *view;
} Color;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *stage;
static ID3D11VertexShader *blit, *place, *triangle;
static ID3D11PixelShader *sample, *costly, *flat, *many;
static ID3D11DepthStencilState *without, *less;
static ID3D11Buffer *near_place, *far_place;

static uint32_t create_color(Color *c, UINT bind) {
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET | bind};
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &c->texture));
    TRY(ID3D11Device_CreateRenderTargetView(dev, RES(c->texture), NULL, &c->target));
    if (bind)
        TRY(ID3D11Device_CreateShaderResourceView(dev, RES(c->texture), NULL, &c->view));
    return 0;
}

static uint32_t create_depth(DXGI_FORMAT format, ID3D11DepthStencilView **view) {
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = format, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_DEPTH_STENCIL};
    ID3D11Texture2D *texture;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &texture));
    TRY(ID3D11Device_CreateDepthStencilView(dev, RES(texture), NULL, view));
    return 0;
}

static uint32_t pixel(const Color *c, UINT x) {
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(c->texture));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 0xdead;
    const uint32_t value = ((const uint32_t *)map.pData)[x];
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return value;
}

static void aim(ID3D11RenderTargetView *color, ID3D11DepthStencilView *depth) {
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &color, depth);
}

static void cut(LONG right) {
    const D3D11_RECT rect = {0, 0, right, SIDE};
    ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &rect);
}

// A strip that does not use the depth.
static void draw_strip(void) {
    ID3D11DeviceContext_VSSetShader(ctx, blit, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, sample, NULL, 0);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, without, 0);
    cut(8);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
}

// The left half, near, by a shader that is worth a depth of its own.
static void draw_scene(void) {
    ID3D11DeviceContext_VSSetShader(ctx, place, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, costly, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &near_place);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, less, 0);
    for (UINT i = 0; i < DRAWS; ++i) {
        cut(SIDE / 2 - (LONG)i % 8);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
}

// All of it, behind the second value of the first pass and before the one of the second pass.
static void draw_back(void) {
    ID3D11DeviceContext_PSSetShader(ctx, flat, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &far_place);
    cut(SIDE);
    ID3D11DeviceContext_Draw(ctx, 6, 0);
}

static uint64_t check_depths(const Color *c, DXGI_FORMAT format, UINT flags) {
    static const FLOAT black[4];
    ID3D11DepthStencilView *first, *second;
    uint32_t line = create_depth(format, &first);
    if (line || (line = create_depth(format, &second)))
        return line;
    for (UINT i = 0; i < FRAMES; ++i) {
        aim(c->target, first);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, first, flags, 1, 0);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, c->target, black);
        draw_strip();
        if (flags & D3D11_CLEAR_STENCIL)
            ID3D11DeviceContext_ClearDepthStencilView(ctx, first, D3D11_CLEAR_STENCIL, 1, 1);
        // Half of the frames repeat the value, and then the seed is right.
        ID3D11DeviceContext_ClearDepthStencilView(ctx, first, D3D11_CLEAR_DEPTH, i % 16 < 8 ? .5f : 1, 0);
        draw_scene();
        aim(c->target, second);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, second, flags, 1, 0);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, c->target, black);
        draw_scene();
        draw_back();
        const uint32_t value = pixel(c, SIDE * 3 / 4);
        if (value != GREEN)
            return (uint64_t)(i + 1) << 32 | value;
    }
    return 0;
}

static uint64_t check_textures(const Color *c) {
    static const FLOAT red[4] = {1, 0, 0, 1};
    ID3D11ShaderResourceView *none = NULL;
    Color textures[TEXTURES] = {0};
    uint32_t line;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
    aim(c->target, NULL);
    for (UINT i = 0; i < TEXTURES; ++i) {
        if ((line = create_color(&textures[i], D3D11_BIND_SHADER_RESOURCE)))
            return line;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, textures[i].target, red);
    }
    for (UINT i = 0; i < TEXTURES; ++i) {
        ID3D11ShaderResourceView_Release(textures[i].view);
        ID3D11RenderTargetView_Release(textures[i].target);
        ID3D11Texture2D_Release(textures[i].texture);
    }
    for (UINT i = 0; i < TEXTURES; ++i)
        if ((line = create_color(&textures[i], D3D11_BIND_SHADER_RESOURCE)))
            return line;
    ID3D11DeviceContext_VSSetShader(ctx, triangle, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, many, NULL, 0);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, without, 0);
    cut(SIDE / 2);
    for (UINT i = 0; i < TEXTURES; ++i) {
        ID3D11RenderTargetView *targets[] = {c->target, textures[i].target};
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 2, targets, NULL);
        ID3D11DeviceContext_Draw(ctx, 3, 1);
    }
    // Black gives the half that no draw covers as zero.
    for (UINT i = 0; i < TEXTURES; ++i) {
        const uint32_t drawn = pixel(&textures[i], 8), rest = pixel(&textures[i], SIDE * 3 / 4);
        if (drawn != GREEN || rest)
            return (uint64_t)(0x100 + i) << 32 | (rest ? rest : drawn);
    }
    return 0;
}

uint64_t entry(void) {
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx));
    const D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = FMT(R8G8B8A8_UNORM), .SampleDesc = {1, 0}, .Usage = D3D11_USAGE_STAGING,
        .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, FMT(R32G32B32A32_FLOAT), 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, FMT(R32G32_FLOAT), 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    // Scale, and offset with the depth in its third component.
    static const float places[2][8] = {{1, 1, 1, 1, 0, 0, .25f, 0}, {1, 1, 1, 1, 0, 0, .75f, 0}};
    static const float look[12] = {0, 1, 0, 1, 1, .5f, .25f, .5f, .1f, .1f, .1f, .1f};
    D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                                .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    const D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER};
    const D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE,
                                          .DepthClipEnable = TRUE, .ScissorEnable = TRUE};
    D3D11_DEPTH_STENCIL_DESC state = {.DepthFunc = D3D11_COMPARISON_LESS_EQUAL};
    const D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const UINT stride = sizeof(quad[0]), offset = 0;
    ID3D11InputLayout *input;
    ID3D11Buffer *vertices, *looks;
    ID3D11SamplerState *point;
    ID3D11RasterizerState *scissored;
    TRY(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage));
    TRY(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &blit));
    TRY(ID3D11Device_CreateVertexShader(dev, prime_vs, sizeof(prime_vs), NULL, &place));
    TRY(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &triangle));
    TRY(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &sample));
    TRY(ID3D11Device_CreatePixelShader(dev, prime_long_ps, sizeof(prime_long_ps), NULL, &costly));
    TRY(ID3D11Device_CreatePixelShader(dev, prime_flat_ps, sizeof(prime_flat_ps), NULL, &flat));
    TRY(ID3D11Device_CreatePixelShader(dev, mrt11_ps, sizeof(mrt11_ps), NULL, &many));
    TRY(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input));
    TRY(ID3D11Device_CreateBuffer(dev, &buffer, &data, &vertices));
    buffer = (D3D11_BUFFER_DESC){.ByteWidth = sizeof(places[0]), .Usage = D3D11_USAGE_IMMUTABLE,
                                 .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    data.pSysMem = places[0];
    TRY(ID3D11Device_CreateBuffer(dev, &buffer, &data, &near_place));
    data.pSysMem = places[1];
    TRY(ID3D11Device_CreateBuffer(dev, &buffer, &data, &far_place));
    buffer.ByteWidth = sizeof(look);
    data.pSysMem = look;
    TRY(ID3D11Device_CreateBuffer(dev, &buffer, &data, &looks));
    TRY(ID3D11Device_CreateSamplerState(dev, &filter, &point));
    TRY(ID3D11Device_CreateRasterizerState(dev, &raster, &scissored));
    TRY(ID3D11Device_CreateDepthStencilState(dev, &state, &without));
    state.DepthEnable = TRUE;
    state.DepthWriteMask = D3D11_DEPTH_WRITE_MASK_ALL;
    TRY(ID3D11Device_CreateDepthStencilState(dev, &state, &less));
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &point);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &looks);
    ID3D11DeviceContext_RSSetState(ctx, scissored);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);

    static const FLOAT red[4] = {1, 0, 0, 1};
    Color screen = {0}, color = {0}, source = {0};
    uint64_t error = create_color(&screen, 0); // The first one without a view is the image of the window.
    if (error || (error = create_color(&color, D3D11_BIND_SHADER_RESOURCE)) ||
        (error = create_color(&source, D3D11_BIND_SHADER_RESOURCE)))
        return error;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, source.target, red);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &source.view);
    if ((error = check_depths(&color, FMT(D32_FLOAT), D3D11_CLEAR_DEPTH)))
        return error;
    if ((error = check_depths(&color, FMT(D32_FLOAT_S8X24_UINT), D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL)))
        return 1ull << 48 | error;
    if ((error = check_textures(&color)))
        return error;
    return GREEN;
}
