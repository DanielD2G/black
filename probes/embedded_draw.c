#define COBJMACROS
#ifdef BLACK_LAB
#define INITGUID
#include <dxgi1_3.h>
#endif
#include <d3d11.h>
#include <stdint.h>

enum { BLIT, ARRAY_BLIT, SOLID, OUTLINE, GAMMA_CORRECTION };
#ifdef BLACK_SWITCH
#include "shaders.h"
#endif
#if defined(BLACK_SWITCH) && !defined(BLACK_EMBEDDED)
#define BLACK_SYNTHETIC
#define vertex blit_vs
#define pixel blit_ps
static const struct { UINT vs_size, ps_size, mode; } job = {sizeof(blit_vs), sizeof(blit_ps), BLIT};
#else
static struct {
    uint64_t vs, ps;
    uint32_t vs_size, ps_size;
    uint64_t mode;
    WCHAR path[512];
} job;
_Static_assert(sizeof(job) == 1056, "draw.bin layout");

static BYTE vertex[1 << 20], pixel[1 << 20];

static int read_at(HANDLE file, uint64_t offset, BYTE *buffer, uint32_t size) {
    LARGE_INTEGER pos = {.QuadPart = offset};
    DWORD n;
    return SetFilePointerEx(file, pos, NULL, FILE_BEGIN) &&
           ReadFile(file, buffer, size, &n, NULL) && n == size;
}

static int read_programs(void) {
    HANDLE file = CreateFileW(L"draw.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 0;
    int ok = read_at(file, 0, (BYTE *)&job, sizeof(job));
    CloseHandle(file);
    if (!ok || job.path[511] || job.mode > GAMMA_CORRECTION ||
        job.vs_size > sizeof(vertex) || job.ps_size > sizeof(pixel))
        return 0;
    file = CreateFileW(job.path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 0;
    ok = read_at(file, job.vs, vertex, job.vs_size) && read_at(file, job.ps, pixel, job.ps_size);
    CloseHandle(file);
    return ok;
}

#endif

#if !defined(BLACK_LAB) && !defined(BLACK_CHURN)
static int matches(uint32_t actual, uint32_t texel, int edge) {
    if (job.mode == SOLID)
        return actual == 0xffbf8040;
    if (job.mode == OUTLINE) {
        UINT alpha = edge ? 56 : 0;
        return actual == (0x00bf8040 | (alpha << 24));
    }
    if (job.mode == GAMMA_CORRECTION) {
        for (UINT shift = 0; shift < 24; shift += 8) {
            UINT channel = (texel >> shift) & 255;
            UINT expected = (3 * channel * channel + 510) / 1020;
            UINT value = (actual >> shift) & 255;
            if (value > expected + 1 || expected > value + 1)
                return 0;
        }
        return (actual >> 24) == 255;
    }
    return actual == texel;
}
#endif

uint64_t entry(void) {
#ifndef BLACK_SYNTHETIC
    if (!read_programs())
        return 1;
#endif
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 2;
#ifdef BLACK_LAB
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)dev, &swap, &chain)))
        return 15;
#endif
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, vertex, job.vs_size, NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, pixel, job.ps_size, NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, vertex, job.vs_size, &input)))
        return 3;
    static const float quad[][6] = {
        {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
        {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
    D3D11_BUFFER_DESC verts = {.ByteWidth = sizeof(quad), .Usage = D3D11_USAGE_IMMUTABLE,
                               .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = quad};
    ID3D11Buffer *vb;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &verts, &data, &vb)))
        return 4;
    ID3D11Texture2D *src, *target;
    ID3D11ShaderResourceView *srv;
    ID3D11RenderTargetView *rtv;
    ID3D11SamplerState *sampler;
    static const uint32_t pattern[4] = {0xff00af00, 0xff179155, 0xfff0a021, 0xff10bbef};
    D3D11_TEXTURE2D_DESC desc = {.Width = 2, .Height = 2, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    static const uint32_t other_layer[4] = {1, 2, 3, 4};
    D3D11_SUBRESOURCE_DATA texels[2] = {
        {.pSysMem = pattern, .SysMemPitch = 8}, {.pSysMem = other_layer, .SysMemPitch = 8}};
    desc.ArraySize = job.mode == ARRAY_BLIT ? 2 : 1;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, texels, &src)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)src, NULL, &srv)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)))
        return 5;
#ifdef BLACK_LAB
    if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)))
        return 6;
#else
    ID3D11Texture2D *stage;
    desc.ArraySize = 1;
    desc.Width = desc.Height = 64;
    desc.BindFlags = D3D11_BIND_RENDER_TARGET;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)))
        return 6;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 7;
#endif
    if (FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)target, NULL, &rtv)))
        return 6;
    D3D11_BUFFER_DESC constant = {.ByteWidth = 16, .Usage = D3D11_USAGE_IMMUTABLE,
                                  .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    if (job.mode >= SOLID) {
        static const float color[4] = {0.25f, 0.5f, 0.75f, 1};
        static const float gamma[4] = {0.75f, 2, 0, 0};
        ID3D11Buffer *values;
        data = (D3D11_SUBRESOURCE_DATA){.pSysMem = job.mode == GAMMA_CORRECTION ? gamma : color};
        if (FAILED(ID3D11Device_CreateBuffer(dev, &constant, &data, &values)))
            return 16;
        ID3D11DeviceContext_PSSetConstantBuffers(ctx, 0, 1, &values);
        ID3D11Buffer_Release(values);
    }
    UINT stride = sizeof(quad[0]), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, 64, 64, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vb, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    const FLOAT clear[4] = {1, 0, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
#ifdef BLACK_SWITCH
    ID3D11VertexShader *other;
    ID3D11InputLayout *reverse;
    ID3D11PixelShader *uniform, *solid;
    ID3D11Buffer *cb;
    static const float blue[4] = {0, 0, 1, 1};
    data = (D3D11_SUBRESOURCE_DATA){.pSysMem = blue};
    if (FAILED(ID3D11Device_CreateVertexShader(dev, swap_vs, sizeof(swap_vs), NULL, &other)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, swap_vs, sizeof(swap_vs), &reverse)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, uniform_ps, sizeof(uniform_ps), NULL, &uniform)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, solid_ps, sizeof(solid_ps), NULL, &solid)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &constant, &data, &cb)))
        return 9;
    if (ID3D11PixelShader_AddRef(ps) != 3 || ID3D11PixelShader_Release(ps) != 2)
        return 10;
#ifdef BLACK_SYNTHETIC
    enum { rounds = 96, held = 1 };
#else
    enum { rounds = 1, held = 0 };
    ID3D11Buffer *second;
    static const float red[4] = {1, 0, 0, 1};
    data = (D3D11_SUBRESOURCE_DATA){.pSysMem = red};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &constant, &data, &second)))
        return 17;
#endif
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &cb);
    viewport.Width = 16;
    ID3D11PixelShader *shaders[] = {ps, solid, uniform, ps};
    for (unsigned round = 0; round < rounds; ++round) {
        for (unsigned part = 0; part < 4; ++part) {
#ifdef BLACK_SYNTHETIC
            int alternate = part & 1;
#else
            int alternate = part == 1 || part == 2;
            viewport.Width = part == 2 ? 8 : 16;
#endif
            viewport.TopLeftX = 16 * part;
            ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
            ID3D11DeviceContext_VSSetShader(ctx, alternate ? other : vs, NULL, 0);
            ID3D11DeviceContext_IASetInputLayout(ctx, alternate ? reverse : input);
            ID3D11DeviceContext_PSSetShader(ctx, shaders[part], NULL, 0);
            ID3D11DeviceContext_Draw(ctx, 6, 0);
#ifndef BLACK_SYNTHETIC
            if (part == 2) {
                viewport.TopLeftX = 40;
                ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
                ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &second);
                ID3D11DeviceContext_Draw(ctx, 6, 0);
            }
#endif
        }
    }
#ifndef BLACK_SYNTHETIC
    ID3D11Buffer_Release(second);
#endif
#ifdef BLACK_CHURN
    viewport.Width = viewport.Height = 4;
    for (unsigned i = 0; i < 256; ++i) {
        ID3D11PixelShader *fresh;
        int alternate = (i ^ (i >> 4)) & 1;
        if (FAILED(ID3D11Device_CreatePixelShader(dev, alternate ? uniform_ps : solid_ps,
                    alternate ? sizeof(uniform_ps) : sizeof(solid_ps), NULL, &fresh)))
            return 12;
        viewport.TopLeftX = 4 * (i % 16);
        viewport.TopLeftY = 4 * (i / 16);
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
        ID3D11DeviceContext_PSSetShader(ctx, fresh, NULL, 0);
        if (ID3D11PixelShader_Release(fresh) != 1)
            return 13;
        ID3D11DeviceContext_Draw(ctx, 6, 0);
        ID3D11DeviceContext_PSSetShader(ctx, NULL, NULL, 0);
        if (i % 32 == 31) {
            D3D11_MAPPED_SUBRESOURCE read;
            ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)stage, (ID3D11Resource *)target);
            if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ, 0, &read)))
                return 14;
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, 0);
        }
    }
#endif
    if (ID3D11VertexShader_Release(other) != held || ID3D11InputLayout_Release(reverse) != held ||
        ID3D11PixelShader_Release(solid) != 0 || ID3D11PixelShader_Release(uniform) != 0)
        return 11;
    ID3D11Buffer_Release(cb);
#else
    ID3D11DeviceContext_Draw(ctx, 6, 0);
#endif
#ifdef BLACK_LAB
    UINT frames;
    if (FAILED(IDXGISwapChain_Present(chain, 0, 0)) ||
        FAILED(IDXGISwapChain_GetLastPresentCount(chain, &frames)) || frames != 1)
        return 18;
    unsigned verified = frames;
#else
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)stage, (ID3D11Resource *)target);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ, 0, &map)))
        return 8;
    unsigned verified = 0;
    for (unsigned y = 0; y < 64; ++y) {
        const uint32_t *row = (const uint32_t *)((const BYTE *)map.pData + y * map.RowPitch);
        for (unsigned x = 0; x < 64; ++x) {
#ifdef BLACK_CHURN
            verified += row[x] == ((((x / 4) ^ (y / 4)) & 1) ? 0xffff0000 : 0xff00ffff);
#elif defined(BLACK_SWITCH)
            if (x >= 16 && x < 48) {
                uint32_t color = x < 32 ? 0xff00ffff : 0xffff0000;
#ifndef BLACK_SYNTHETIC
                if (x >= 40) color = 0xff0000ff;
#endif
                verified += row[x] == color;
            } else {
                verified += matches(row[x], pattern[(y / 32) * 2 + (x % 16) / 8], y == 0 || y == 63);
            }
#else
            verified += matches(row[x], pattern[(y / 32) * 2 + x / 32],
                                x == 0 || x == 63 || y == 0 || y == 63);
#endif
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)stage, 0);
    ID3D11Texture2D_Release(stage);
#endif
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
#ifdef BLACK_LAB
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
#endif
    ID3D11SamplerState_Release(sampler);
    ID3D11ShaderResourceView_Release(srv);
    ID3D11Texture2D_Release(src);
    ID3D11Buffer_Release(vb);
    ID3D11InputLayout_Release(input);
    ID3D11PixelShader_Release(ps);
    ID3D11VertexShader_Release(vs);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0xe0000000 | verified;
}
