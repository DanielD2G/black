#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "frame_timer.h"
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
enum { W = 1920, H = 1080, SIDE = 512, FACE = 250, SCENE = 6 * FACE, LEVELS = 4 };
static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static IDXGISwapChain *chain;
static ID3D11RenderTargetView *back, *gbuffer[4];
static ID3D11DepthStencilView *depth, *faces[6];
static ID3D11ShaderResourceView *shadow, *channels[4], *mips[LEVELS], *pyramid;
static ID3D11UnorderedAccessView *writes[LEVELS];
static ID3D11SamplerState *compare, *linear, *point;
static ID3D11ComputeShader *post[LEVELS];
static ID3D11PixelShader *material, *composite, *solid;
typedef struct { float x, y, z, w, a, b, c, d; } Vertex;
static Vertex vertices[2 * FACE + SCENE + 1][4];
static uint16_t indices[2 * FACE + SCENE][6];

static int targets(void) {
    IDXGIFactory1 *factory;
    ID3D11Texture2D *tex;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = W, .Height = H, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&tex)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(tex), NULL, &back)))
        return 10;
    D3D11_TEXTURE2D_DESC t = {.Width = W, .Height = H, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    for (UINT i = 0; i < 4; ++i) {
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &t, NULL, &tex)) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(tex), NULL, &gbuffer[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(tex), NULL, &channels[i])))
            return 11;
    }
    t.BindFlags = D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE;
    t.MipLevels = LEVELS;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &t, NULL, &tex)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(tex), NULL, &pyramid)))
        return 12;
    for (UINT i = 0; i < LEVELS; ++i) {
        D3D11_UNORDERED_ACCESS_VIEW_DESC u = {.Format = t.Format,
            .ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2D, .Texture2D = {i}};
        D3D11_SHADER_RESOURCE_VIEW_DESC s = {.Format = t.Format,
            .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {i, 1}};
        if (FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(tex), &u, &writes[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(tex), &s, &mips[i])))
            return 13;
    }
    t.MipLevels = 1;
    t.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
    t.BindFlags = D3D11_BIND_DEPTH_STENCIL;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &t, NULL, &tex)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(tex), NULL, &depth)))
        return 14;
    t.Width = t.Height = SIDE;
    t.ArraySize = 6;
    t.MiscFlags = D3D11_RESOURCE_MISC_TEXTURECUBE;
    t.Format = DXGI_FORMAT_R32G8X24_TYPELESS;
    t.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
    D3D11_SHADER_RESOURCE_VIEW_DESC cube = {.Format = DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBE, .TextureCube = {0, 1}};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &t, NULL, &tex)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(tex), &cube, &shadow)))
        return 15;
    for (UINT i = 0; i < 6; ++i) {
        D3D11_DEPTH_STENCIL_VIEW_DESC z = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
            .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {0, i, 1}};
        if (FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(tex), &z, &faces[i])))
            return 16;
    }
    return 0;
}

static int setup(void) {
    ID3D11VertexShader *vertex;
    ID3D11InputLayout *input;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vs, sizeof(vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, vs, sizeof(vs), &input)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, solid_ps, sizeof(solid_ps), NULL, &solid)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, gbuffer_ps, sizeof(gbuffer_ps), NULL, &material)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, composite_ps, sizeof(composite_ps), NULL, &composite)))
        return 20;
    const BYTE *code[] = {post0_cs, post1_cs, post2_cs, post3_cs};
    UINT sizes[] = {sizeof(post0_cs), sizeof(post1_cs), sizeof(post2_cs), sizeof(post3_cs)};
    for (UINT i = 0; i < LEVELS; ++i)
        if (FAILED(ID3D11Device_CreateComputeShader(dev, code[i], sizes[i], NULL, &post[i])))
            return 21 + i;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_LESS,
        .MaxAnisotropy = 1, .MaxLOD = 16};
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &compare)))
        return 25;
    filter.ComparisonFunc = D3D11_COMPARISON_NEVER;
    filter.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &point)))
        return 26;
    filter.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)))
        return 27;

    // Two 25x10 grids at different depths alternate between cube faces.
    // The scene consists of six columns of materials, each with five bands.
    static const float dir[][3] = {{1,0,0}, {-1,0,0}, {0,1,0}, {0,-1,0}, {0,0,1}, {0,0,-1}};
    static const UINT order[] = {0, 1, 2, 2, 3, 0};
    for (UINT i = 0; i < 2 * FACE + SCENE; ++i) {
        UINT n = i % FACE, face = i < 2 * FACE ? 0 : i / FACE - 2;
        for (UINT j = 0; j < 4; ++j) {
            float u = (n % 25 + (j == 1 || j == 2)) / 25.f;
            float v = (n / 25 + (j >= 2)) / 10.f;
            float x = i < 2 * FACE ? u : (face + u) / 6;
            vertices[i][j] = (Vertex){2*x-1, 1-2*v, i < FACE ? .25f : .75f, 1,
                dir[face][0], dir[face][1], dir[face][2], (1 + n / 50) * (40.f / 255)};
        }
        for (UINT j = 0; j < 6; ++j)
            indices[i][j] = 4*i + order[j];
    }
    Vertex *quad = vertices[2 * FACE + SCENE];
    for (UINT j = 0; j < 3; ++j) {
        float u = (j & 1) * 2, v = (j >> 1) * 2;
        quad[j] = (Vertex){2*u-1, 1-2*v, 0, 1, u, v, 0, 0};
    }
    ID3D11Buffer *vb, *ib;
    D3D11_BUFFER_DESC b = {.ByteWidth = sizeof(vertices), .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = vertices};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &b, &data, &vb)))
        return 28;
    b.ByteWidth = sizeof(indices);
    b.BindFlags = D3D11_BIND_INDEX_BUFFER;
    data.pSysMem = indices;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &b, &data, &ib)))
        return 29;
    UINT stride = sizeof(Vertex), offset = 0;
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, ib, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_CSSetSamplers(ctx, 0, 1, &linear);
    return 0;
}

static void draw(UINT frame) {
    D3D11_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11ShaderResourceView *empty[4] = {0};
    ID3D11UnorderedAccessView *none = NULL;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_PSSetShader(ctx, solid, NULL, 0);
    for (UINT f = 0; f < 6; ++f) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, faces[f]);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, faces[f], D3D11_CLEAR_DEPTH, 1, 0);
        UINT first = ((frame + f) & 1) * FACE;
        for (UINT i = 0; i < FACE; ++i)
            ID3D11DeviceContext_DrawIndexed(ctx, 6, 6 * (first + i), 0);
    }
    vp.Width = W;
    vp.Height = H;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 4, gbuffer, depth);
    ID3D11DeviceContext_ClearDepthStencilView(ctx, depth, D3D11_CLEAR_DEPTH, 1, 0);
    ID3D11DeviceContext_PSSetShader(ctx, material, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &compare);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &shadow);
    for (UINT i = 0; i < SCENE; ++i)
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 6 * (2 * FACE + i), 0);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
    for (UINT i = 0; i < LEVELS; ++i) {
        ID3D11DeviceContext_CSSetShader(ctx, post[i], NULL, 0);
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, i ? 1 : 4, i ? &mips[i - 1] : channels);
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &writes[i], NULL);
        ID3D11DeviceContext_Dispatch(ctx, (W >> i) / 16, (H >> i) / 5, 1);
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, i ? 1 : 4, empty);
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &back, NULL);
    ID3D11DeviceContext_PSSetShader(ctx, composite, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &point);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &pyramid);
    ID3D11DeviceContext_Draw(ctx, 3, 4 * (2 * FACE + SCENE));
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, empty);
}

uint64_t entry(void) {
    FrameTimer timer = {0};
    begin_probe(&timer);
    int error = targets();
    if (!error)
        error = setup();
    if (error)
        return error;
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        draw(frame);
        if (FAILED(IDXGISwapChain_Present(chain, 0, 0)))
            return 6;
        if (!frame)
            first_present(&timer);
    }
    return finish_probe(&timer, chain);
}
