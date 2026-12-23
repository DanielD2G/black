#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Compute shaders write the vertices that later draws read, the way engines
// animate characters. Depth bias and disabled depth clipping are here too.
#define RES(p) ((ID3D11Resource *)(p))
enum { SIDE = 16, VERTICES = 4, STRIDE = 24, BYTES = VERTICES * STRIDE };

typedef struct {
    ID3D11Buffer *buffer;
    ID3D11ShaderResourceView *srv;
    ID3D11UnorderedAccessView *uav;
} Shared;

static const float quad[VERTICES][6] = {
    {-1, 1, .5f, 1, 0, 0}, {1, 1, .5f, 1, 1, 0}, {1, -1, .5f, 1, 1, 1}, {-1, -1, .5f, 1, 0, 1}};
static const uint16_t order[] = {0, 1, 2, 2, 3, 0};
static const BYTE colors[4][4] = {{255, 0, 0, 255}, {0, 255, 0, 255}, {0, 0, 255, 255}, {255, 255, 255, 255}};

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *target, *stage, *paint[4];
static ID3D11RenderTargetView *rtv, *paint_rtv[4];
static ID3D11ShaderResourceView *paint_srv[4];
static ID3D11Buffer *constants, *indices;
static ID3D11ComputeShader *skin, *bone;

static int buffer(Shared *s, UINT bind, UINT stride, UINT size, const void *init) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind, .StructureByteStride = stride,
        .MiscFlags = stride ? D3D11_RESOURCE_MISC_BUFFER_STRUCTURED : D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = init};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &desc, init ? &data : NULL, &s->buffer)))
        return 0;
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_BUFFEREX, .BufferEx = {0, size / 4, D3D11_BUFFEREX_SRV_FLAG_RAW}};
    D3D11_UNORDERED_ACCESS_VIEW_DESC ua = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D11_UAV_DIMENSION_BUFFER, .Buffer = {0, size / 4, D3D11_BUFFER_UAV_FLAG_RAW}};
    return SUCCEEDED(ID3D11Device_CreateShaderResourceView(dev, RES(s->buffer), stride ? NULL : &sr, &s->srv)) &&
           SUCCEEDED(ID3D11Device_CreateUnorderedAccessView(dev, RES(s->buffer), stride ? NULL : &ua, &s->uav));
}

static int release(Shared *s) {
    ID3D11Resource *res;
    ID3D11UnorderedAccessView_GetResource(s->uav, &res);
    int same = res == RES(s->buffer);
    ID3D11Resource_Release(res);
    ID3D11Buffer_Release(s->buffer);
    ID3D11ShaderResourceView_Release(s->srv);
    return same && !ID3D11UnorderedAccessView_Release(s->uav);
}

static void dispatch(ID3D11ComputeShader *cs, UINT count, const float move[4], Shared *vertices, Shared *bones,
                     Shared *out0, Shared *out1) {
    struct { UINT count, pad[3]; float bone[4]; } data = {.count = count};
    for (UINT i = 0; i < 4 && move; ++i)
        data.bone[i] = move[i];
    ID3D11ShaderResourceView *in[2] = {vertices ? vertices->srv : NULL, bones ? bones->srv : NULL};
    ID3D11UnorderedAccessView *out[2] = {out0->uav, out1 ? out1->uav : NULL}, *none[2] = {NULL, NULL};
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(constants), 0, NULL, &data, 0, 0);
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &constants);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 2, in);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 2, out, NULL);
    ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 2, none, NULL);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 2, (ID3D11ShaderResourceView **)none);
}

static void draw(ID3D11Buffer *vertices, UINT color) {
    UINT stride = STRIDE, offset = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertices, &stride, &offset);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &paint_srv[color]);
    ID3D11DeviceContext_DrawIndexed(ctx, 6, 0, 0);
}

// Compares the four quadrants: top left, top right, bottom left, bottom right.
// The value 4 is black.
static uint64_t verify(UINT step, const BYTE want[4]) {
    static const BYTE black[4] = {0};
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 0x100 + step;
    uint64_t error = 0;
    for (UINT y = 0; y < SIDE && !error; ++y)
        for (UINT x = 0; x < SIDE && !error; ++x) {
            UINT q = (x >= SIDE / 2) + 2 * (y >= SIDE / 2);
            const BYTE *p = (const BYTE *)map.pData + y * map.RowPitch + x * 4;
            const BYTE *c = want[q] < 4 ? colors[want[q]] : black;
            if (p[0] != c[0] || p[1] != c[1] || p[2] != c[2] || p[3] != c[3])
                error = 0x8000000000000000ull | (uint64_t)step << 48 | (uint64_t)y << 40 | (uint64_t)x << 32 |
                        *(const UINT *)p;
        }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return error;
}

static const float corners[4][4] = {{-.5f, .5f, .5f, .5f}, {.5f, .5f, .5f, .5f}, {-.5f, -.5f, .5f, .5f}, {.5f, -.5f, .5f, .5f}};
static const FLOAT zero[4] = {0};

static uint64_t animate(void) {
    Shared source, moved, again, bones;
    float all[4][4];
    if (!buffer(&source, D3D11_BIND_VERTEX_BUFFER | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS, 0, BYTES, quad) ||
        !buffer(&moved, D3D11_BIND_VERTEX_BUFFER | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS, 0, BYTES, NULL) ||
        !buffer(&again, D3D11_BIND_VERTEX_BUFFER | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS, 0, BYTES, NULL) ||
        !buffer(&bones, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS, 16, sizeof(all), NULL))
        return 0x10;
    for (UINT round = 0; round < 2; ++round) {
        // Each draw must see its own dispatch, though all share one output.
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        for (UINT i = 0; i < 4; ++i) {
            for (UINT j = 0; j < 16; ++j)
                all[j / 4][j % 4] = corners[i][j % 4];
            ID3D11DeviceContext_UpdateSubresource(ctx, RES(bones.buffer), 0, NULL, all, 0, 0);
            // Lanes past the buffers read zero and write nothing.
            dispatch(skin, i & 1 ? 64 : VERTICES, NULL, &source, &bones, &moved, NULL);
            draw(moved.buffer, i);
        }
        uint64_t error = verify(1 + round, (const BYTE[]){0, 1, 2, 3});
        if (error)
            return error;
        // The shader writes the bones and mirrors in place what another one wrote.
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        dispatch(bone, 0, corners[1], NULL, NULL, &again, &bones);
        dispatch(skin, VERTICES, NULL, &source, &bones, &again, NULL);
        dispatch(bone, 0, corners[2], NULL, NULL, &again, &bones);
        // The mirror flips the winding, so culling is off.
        draw(again.buffer, 2);
        dispatch(skin, VERTICES, NULL, &source, &bones, &moved, NULL);
        draw(moved.buffer, 1);
        error = verify(3 + round, (const BYTE[]){2, 4, 1, 4});
        if (error)
            return error;
        // An update lands between the draws around it.
        float half[VERTICES][6];
        for (UINT i = 0; i < VERTICES * 6; ++i)
            half[i / 6][i % 6] = quad[i / 6][i % 6];
        for (UINT i = 0; i < VERTICES; ++i)
            half[i][0] = half[i][0] < 0 ? 0 : 1;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        draw(source.buffer, 0);
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(source.buffer), 0, NULL, half, 0, 0);
        draw(source.buffer, 3);
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(source.buffer), 0, NULL, quad, 0, 0);
        error = verify(5 + round, (const BYTE[]){0, 3, 0, 3});
        if (error)
            return error;
    }
    ID3D11Buffer *none = NULL;
    UINT null = 0;
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &none, &null, &null);
    return release(&source) && release(&moved) && release(&again) && release(&bones) ? 0 : 0x11;
}

static uint64_t biased(void) {
    // One unit is 2^-24 for depths between 0.5 and 1.
    static const struct { float z; INT bias; FLOAT clamp; BYTE passes; } cases[] = {
        {.5f, 0, 0, 0}, {.5f, -64, 0, 1}, {.5f, 64, 0, 0}, {.6f, 0, 0, 0},
        {.6f, -(1 << 22), 0, 1}, {.6f, -(1 << 22), -.01f, 0}, {.4f, 1 << 22, 0, 0}, {.4f, 1 << 22, .01f, 1}};
    D3D11_TEXTURE2D_DESC z = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_DEPTH_STENCIL};
    D3D11_BUFFER_DESC desc = {.ByteWidth = BYTES, .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    ID3D11Texture2D *depth;
    ID3D11DepthStencilView *dsv;
    ID3D11Buffer *vb;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), NULL, &dsv)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &desc, NULL, &vb)))
        return 0x20;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
    for (UINT i = 0; i <= sizeof(cases) / sizeof(*cases); ++i) {
        // The last case is past the far plane and needs clipping off.
        int clamp = i == sizeof(cases) / sizeof(*cases);
        float vertices[VERTICES][6];
        D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE,
            .DepthBias = clamp ? 0 : cases[i].bias, .DepthBiasClamp = clamp ? 0 : cases[i].clamp, .DepthClipEnable = !clamp};
        ID3D11RasterizerState *state;
        if (FAILED(ID3D11Device_CreateRasterizerState(dev, &raster, &state)))
            return 0x30 + i;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, clamp ? 1.f : .5f, 0);
        for (UINT j = 0; j < VERTICES * 6; ++j)
            vertices[j / 6][j % 6] = j % 6 != 2 ? quad[j / 6][j % 6] : clamp ? -.5f : cases[i].z;
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(vb), 0, NULL, vertices, 0, 0);
        ID3D11DeviceContext_RSSetState(ctx, state);
        draw(vb, 1);
        ID3D11DeviceContext_RSSetState(ctx, NULL);
        ID3D11RasterizerState_Release(state);
        BYTE color = clamp || cases[i].passes ? 1 : 4;
        uint64_t error = verify(0x20 + i, (const BYTE[]){color, color, color, color});
        if (error)
            return error;
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DepthStencilView_Release(dsv);
    ID3D11Texture2D_Release(depth);
    return 0;
}

// A read-only view tests depth while the same draw samples it, and drops the
// writes that the depth state still enables.
static uint64_t sampled(void) {
    D3D11_TEXTURE2D_DESC z = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R32G8X24_TYPELESS, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE};
    D3D11_DEPTH_STENCIL_VIEW_DESC view = {.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC sr = {.Format = DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
    D3D11_BUFFER_DESC desc = {.ByteWidth = BYTES, .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    ID3D11ShaderResourceView *srv, *copied, *color = paint_srv[0], *none = NULL;
    ID3D11DepthStencilView *dsv, *fixed;
    ID3D11Texture2D *depth, *copy;
    ID3D11Buffer *vb;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &depth)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &z, NULL, &copy)) ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &dsv)))
        return 0x40;
    view.Flags = D3D11_DSV_READ_ONLY_DEPTH;
    if (FAILED(ID3D11Device_CreateDepthStencilView(dev, RES(depth), &view, &fixed)))
        return 0x41;
    ID3D11DepthStencilView_GetDesc(fixed, &view);
    if (view.Flags != D3D11_DSV_READ_ONLY_DEPTH ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(depth), &sr, &srv)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(copy), &sr, &copied)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &desc, NULL, &vb)))
        return 0x42;
    uint64_t error = 0;
    for (UINT i = 0; i < 6 && !error; ++i) {
        // The left half is nearer than every later draw.
        float vertices[VERTICES][6];
        for (UINT j = 0; j < VERTICES * 6; ++j)
            vertices[j / 6][j % 6] = quad[j / 6][j % 6];
        for (UINT j = 0; j < VERTICES; ++j) {
            vertices[j][0] = vertices[j][0] < 0 ? -1 : 0;
            vertices[j][2] = .25f;
        }
        if (i % 3 == 0) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, dsv);
            ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, 1, 0);
            ID3D11DeviceContext_UpdateSubresource(ctx, RES(vb), 0, NULL, vertices, 0, 0);
            draw(vb, 0);
            // The second round samples a copy.
            if (i)
                ID3D11DeviceContext_CopyResource(ctx, RES(copy), RES(depth));
            else
                ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(copy), 0, 0, 0, 0, RES(depth), 0, NULL);
        }
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, fixed);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, fixed, D3D11_CLEAR_DEPTH, 0, 0);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, zero);
        for (UINT j = 0; j < VERTICES; ++j) {
            vertices[j][0] = quad[j][0];
            vertices[j][2] = .5f + .1f * (i % 3);
        }
        ID3D11DeviceContext_UpdateSubresource(ctx, RES(vb), 0, NULL, vertices, 0, 0);
        paint_srv[0] = i < 3 ? srv : copied;
        draw(vb, 0);
        paint_srv[0] = color;
        ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &none);
        error = verify(0x40 + i, (const BYTE[]){4, 0, 4, 0});
    }
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11ShaderResourceView_Release(copied);
    ID3D11Texture2D_Release(copy);
    ID3D11ShaderResourceView_Release(srv);
    ID3D11DepthStencilView_Release(fixed);
    ID3D11DepthStencilView_Release(dsv);
    ID3D11Texture2D_Release(depth);
    return error;
}

uint64_t entry(void) {
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 2;
    D3D11_TEXTURE2D_DESC read = desc;
    read.BindFlags = 0;
    read.Usage = D3D11_USAGE_STAGING;
    read.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &read, NULL, &stage)))
        return 3;
    desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
    for (UINT i = 0; i < 4; ++i) {
        FLOAT color[4];
        for (UINT j = 0; j < 4; ++j)
            color[j] = colors[i][j] / 255.f;
        if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &paint[i])) ||
            FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(paint[i]), NULL, &paint_rtv[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(paint[i]), NULL, &paint_srv[i])))
            return 4;
        ID3D11DeviceContext_ClearRenderTargetView(ctx, paint_rtv[i], color);
    }
    static const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    D3D11_BUFFER_DESC cb = {.ByteWidth = 32, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    D3D11_BUFFER_DESC ib = {.ByteWidth = sizeof(order), .Usage = D3D11_USAGE_IMMUTABLE, .BindFlags = D3D11_BIND_INDEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = order};
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE, .DepthClipEnable = TRUE};
    ID3D11RasterizerState *both;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    ID3D11InputLayout *input;
    ID3D11SamplerState *linear;
    if (FAILED(ID3D11Device_CreateComputeShader(dev, skin_cs, sizeof(skin_cs), NULL, &skin)))
        return 5;
    if (FAILED(ID3D11Device_CreateComputeShader(dev, bone_cs, sizeof(bone_cs), NULL, &bone)))
        return 6;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, blit_vs, sizeof(blit_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, blit_ps, sizeof(blit_ps), NULL, &ps)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, layout, 2, blit_vs, sizeof(blit_vs), &input)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &cb, NULL, &constants)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &ib, &data, &indices)) ||
        FAILED(ID3D11Device_CreateRasterizerState(dev, &raster, &both)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)))
        return 7;
    D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, input);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, indices, DXGI_FORMAT_R16_UINT, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_RSSetState(ctx, both);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    uint64_t error = animate();
    if (!error)
        error = biased();
    if (!error) {
        filter.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT;
        if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)))
            return 8;
        ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);
        error = sampled();
        if (!error) {
            // A shader that only samples ignores the comparison of its sampler.
            filter.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT;
            filter.ComparisonFunc = D3D11_COMPARISON_LESS;
            if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &linear)))
                return 9;
            ID3D11DeviceContext_PSSetSamplers(ctx, 0, 1, &linear);
            error = sampled();
        }
    }
    return error ? error : 0x5c105110;
}
