// The price of the calls of a Direct3D 11 frame, in a program with one thread.
// Built for 32 and 64 bits. Every kernel presents once in FRAME rounds, and what
// that costs is in its numbers.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define RES(t) ((ID3D11Resource *)(t))
#define COUNT(a) (sizeof(a) / sizeof(*(a)))
enum { SIDE = 64, QUADS = 1024, CROWD = 128, FRAME = 1024, REPEATS = 7 };

typedef uint32_t u32;
typedef uint64_t u64;
typedef struct { float x, y, z, w, u, v; } Vertex;

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static IDXGISwapChain *chain;
static ID3D11RenderTargetView *view;
static ID3D11Buffer *vertices[2], *crowd, *indices, *moving, *constants[2];
static ID3D11Texture2D *images[2];
static ID3D11ShaderResourceView *textures[2];
static ID3D11PixelShader *pixel[2];
static ID3D11BlendState *blend[2];
static ID3D11RasterizerState *raster[2];
static ID3D11DepthStencilState *depth[2];
static HWND window;

static int buffer(ID3D11Buffer **out, UINT size, UINT bind, int dynamic, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind,
        .Usage = dynamic ? D3D11_USAGE_DYNAMIC : D3D11_USAGE_DEFAULT,
        .CPUAccessFlags = dynamic ? D3D11_CPU_ACCESS_WRITE : 0};
    D3D11_SUBRESOURCE_DATA init = {.pSysMem = data};
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, data ? &init : NULL, out));
}

static void target(void) {
    static const float black[4];
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, black);
}

static int present(void) {
    const HRESULT shown = IDXGISwapChain_Present(chain, 0, 0);
    target();
    return FAILED(shown);
}

static int frame(u32 i) {
    return i % FRAME == 0 && present();
}

static u32 frames(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i)
        bad += present();
    return bad;
}

static u32 update(u32 n) {
    static const Vertex data[4];
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        const UINT at = i % QUADS * sizeof(data);
        const D3D11_BOX box = {at, 0, 0, at + sizeof(data), 1, 1};
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(vertices[1]), 0, &box, data, 0, 0);
        bad += frame(i);
    }
    return bad;
}

// Many sprites in one buffer: half of them change after a draw, and the rest stay.
static u32 parts(u32 n) {
    static const UINT stride = sizeof(Vertex), zero;
    static const Vertex data[2 * CROWD];
    static const D3D11_BOX box = {0, 0, 0, sizeof(data), 1, 1};
    u32 bad = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &crowd, &stride, &zero);
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(crowd), 0, &box, data, 0, 0);
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
        bad += frame(i);
    }
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices[0], &stride, &zero);
    return bad;
}

static u32 texels(u32 n) {
    static const u32 data[16];
    static const D3D11_BOX box = {8, 8, 0, 12, 12, 1};
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(images[0]), 0, &box, data, 16, 0);
        bad += frame(i);
    }
    return bad;
}

static u32 uniforms(u32 n) {
    static const float data[16];
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(constants[0]), 0, NULL, data, 0, 0);
        bad += frame(i);
    }
    return bad;
}

static u32 copies(u32 n) {
    static const D3D11_BOX box = {8, 8, 0, 12, 12, 1};
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(images[1]), 0, 4, 4, 0, RES(images[0]), 0, &box);
        bad += frame(i);
    }
    return bad;
}

static int map(void) {
    D3D11_MAPPED_SUBRESOURCE out;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(moving), 0, D3D11_MAP_WRITE_DISCARD, 0, &out)))
        return 1;
    *(volatile u32 *)out.pData = 0;
    ID3D11DeviceContext_Unmap(ctx, RES(moving), 0);
    return 0;
}

static u32 maps(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i)
        bad += map() + frame(i);
    return bad;
}

static void attach(u32 i) {
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &constants[i & 1]);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &textures[i & 1]);
}

static u32 binds(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        attach(i);
        bad += frame(i);
    }
    return bad;
}

static void state(u32 i) {
    ID3D11DeviceContext_OMSetBlendState(ctx, blend[i & 1], NULL, ~0u);
    ID3D11DeviceContext_RSSetState(ctx, raster[i & 1]);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, depth[i & 1], 0);
}

static u32 states(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        state(i);
        bad += frame(i);
    }
    return bad;
}

static u32 draws(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
        bad += frame(i);
    }
    return bad;
}

// A sprite engine: each draw brings its own shader, state, constants and texture.
static u32 sprites(u32 n) {
    static const UINT stride = sizeof(Vertex), zero;
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i) {
        ID3D11DeviceContext_PSSetShader(ctx, pixel[i & 1], NULL, 0);
        state(i);
        bad += map();
        attach(i);
        ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices[i & 1], &stride, &zero);
        ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
        bad += frame(i);
    }
    return bad;
}

// How a window procedure finds its object.
static u32 words(u32 n) {
    u32 bad = 0;
    for (u32 i = 0; i < n; ++i)
        bad += GetWindowLongPtrW(window, GWLP_USERDATA) != 7;
    return bad;
}

static const struct { const char *name; u32 (*run)(u32); } kernels[] = {
    {"frames", frames}, {"update", update}, {"parts", parts}, {"texels", texels}, {"uniforms", uniforms},
    {"copies", copies}, {"maps", maps}, {"binds", binds}, {"states", states}, {"draws", draws}, {"sprites", sprites},
    {"words", words}};

static int64_t now(void) {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}

static void report(const char *name, u64 ns, u64 count, u64 bad) {
    char line[128], *p = line;
    for (const char *s = "case "; *s; ++s) *p++ = *s;
    while (*name) *p++ = *name++;
    const u64 values[] = {ns, count, bad};
    for (unsigned i = 0; i < 3; ++i) {
        *p++ = ' ';
        for (int shift = 60; shift >= 0; shift -= 4) *p++ = "0123456789abcdef"[values[i] >> shift & 15];
    }
    *p = 0;
    OutputDebugStringA(line);
}

static int setup(void) {
    IDXGIFactory1 *factory;
    ID3D11Texture2D *back;
    ID3D11VertexShader *vertex;
    ID3D11InputLayout *layout;
    ID3D11SamplerState *sampler;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = SIDE, .Height = SIDE, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)) ||
        FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&back)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(back), NULL, &view)))
        return 1;
    static const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, crowd_vs, sizeof(crowd_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, crowd_vs, sizeof(crowd_vs), &layout)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, crowd_ps, sizeof(crowd_ps), NULL, &pixel[0])) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, crowd_cut_ps, sizeof(crowd_cut_ps), NULL, &pixel[1])))
        return 2;
    static const Vertex zeros[4 * QUADS];
    static const uint16_t order[] = {0, 1, 2, 2, 1, 3};
    if (!buffer(&vertices[0], sizeof(zeros), D3D11_BIND_VERTEX_BUFFER, 0, zeros) ||
        !buffer(&vertices[1], sizeof(zeros), D3D11_BIND_VERTEX_BUFFER, 0, zeros) ||
        !buffer(&crowd, 4 * CROWD * sizeof(Vertex), D3D11_BIND_VERTEX_BUFFER, 0, zeros) ||
        !buffer(&indices, sizeof(order), D3D11_BIND_INDEX_BUFFER, 0, order) ||
        !buffer(&moving, 64, D3D11_BIND_CONSTANT_BUFFER, 1, NULL) ||
        !buffer(&constants[0], 64, D3D11_BIND_CONSTANT_BUFFER, 0, zeros) ||
        !buffer(&constants[1], 64, D3D11_BIND_CONSTANT_BUFFER, 0, zeros))
        return 3;
    static const u32 pixels[32 * 32];
    static const D3D11_BLEND_DESC mix[2] = {
        {.RenderTarget = {{.SrcBlend = D3D11_BLEND_ONE, .DestBlend = D3D11_BLEND_ZERO,
            .BlendOp = D3D11_BLEND_OP_ADD, .SrcBlendAlpha = D3D11_BLEND_ONE, .DestBlendAlpha = D3D11_BLEND_ZERO,
            .BlendOpAlpha = D3D11_BLEND_OP_ADD, .RenderTargetWriteMask = 15}}},
        {.RenderTarget = {{.BlendEnable = TRUE, .SrcBlend = D3D11_BLEND_ONE, .DestBlend = D3D11_BLEND_INV_SRC_ALPHA,
            .BlendOp = D3D11_BLEND_OP_ADD, .SrcBlendAlpha = D3D11_BLEND_ONE, .DestBlendAlpha = D3D11_BLEND_ONE,
            .BlendOpAlpha = D3D11_BLEND_OP_ADD, .RenderTargetWriteMask = 15}}}};
    for (unsigned i = 0; i < 2; ++i) {
        const D3D11_TEXTURE2D_DESC texture = {.Width = 32, .Height = 32, .MipLevels = 1, .ArraySize = 1,
            .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
        const D3D11_SUBRESOURCE_DATA data = {.pSysMem = pixels, .SysMemPitch = 32 * 4};
        const D3D11_RASTERIZER_DESC solid = {.FillMode = D3D11_FILL_SOLID, .DepthClipEnable = TRUE,
            .CullMode = i ? D3D11_CULL_BACK : D3D11_CULL_NONE};
        const D3D11_DEPTH_STENCIL_DESC test = {.DepthEnable = FALSE, .DepthFunc = D3D11_COMPARISON_LESS + i};
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &texture, &data, &images[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(images[i]), NULL, &textures[i])) ||
            FAILED(ID3D11Device_CreateBlendState(dev, &mix[i], &blend[i])) ||
            FAILED(ID3D11Device_CreateRasterizerState(dev, &solid, &raster[i])) ||
            FAILED(ID3D11Device_CreateDepthStencilState(dev, &test, &depth[i])))
            return 4;
    }
    const D3D11_SAMPLER_DESC smooth = {.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        .AddressU = D3D11_TEXTURE_ADDRESS_WRAP, .AddressV = D3D11_TEXTURE_ADDRESS_WRAP,
        .AddressW = D3D11_TEXTURE_ADDRESS_WRAP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &smooth, &sampler)))
        return 5;
    static const UINT stride = sizeof(Vertex), zero;
    const D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11Buffer *const shared[] = {constants[0], moving, constants[0], constants[0]};
    ID3D11Buffer *const looks[] = {constants[0], constants[1], constants[0], constants[0]};
    for (unsigned i = 0; i < 8; ++i) {
        ID3D11DeviceContext_PSSetShaderResources(ctx, i, 1, &textures[0]);
        ID3D11DeviceContext_PSSetSamplers(ctx, i, 1, &sampler);
    }
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, indices, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices[0], &stride, &zero);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel[0], NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 0, 4, shared);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 0, 4, looks);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
    target();
    const WNDCLASSW kind = {.lpfnWndProc = DefWindowProcW, .lpszClassName = L"calls"};
    if (!RegisterClassW(&kind) ||
        !(window = CreateWindowExW(0, kind.lpszClassName, L"", WS_POPUP, 0, 0, SIDE, SIDE, NULL, NULL, NULL, NULL)))
        return 6;
    SetWindowLongPtrW(window, GWLP_USERDATA, 7);
    return map();
}

void entry(void) {
    LARGE_INTEGER hz;
    QueryPerformanceFrequency(&hz);
    const int failed = setup();
    if (failed)
        report("setup", 0, 1, failed);
    for (unsigned i = 0; i < COUNT(kernels) && !failed; ++i) {
        const int64_t floor = hz.QuadPart / 50;
        int64_t best, elapsed;
        // The first round compiles its pipelines.
        u32 count = 1024, bad = kernels[i].run(count);
        for (;; count *= 2) {
            const int64_t start = now();
            bad |= kernels[i].run(count);
            best = now() - start;
            if (best >= floor || count >= 1u << 24) break;
        }
        for (int n = 0; n < REPEATS; ++n) {
            const int64_t start = now();
            bad |= kernels[i].run(count);
            elapsed = now() - start;
            if (elapsed < best) best = elapsed;
        }
        report(kernels[i].name, best * (1000000000 / hz.QuadPart), count, bad);
    }
    ExitProcess(0);
}
