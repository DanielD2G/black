// Textures that are targets, shader resources and unordered views at once, in each common format.
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

#define SIDE 32
enum { REQUIRED = 1, INTEGER = 2 };
#define BINDS (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS)

struct shape {
    BYTE texture, view, channels, bytes, flags;
};
static const struct shape shapes[] = {
    {28, 28, 4, 4, REQUIRED},             // R8G8B8A8_UNORM
    {27, 28, 4, 4, REQUIRED},             // R8G8B8A8_TYPELESS
    {10, 10, 4, 8, REQUIRED},             // R16G16B16A16_FLOAT
    {9, 10, 4, 8, REQUIRED},              // R16G16B16A16_TYPELESS
    {2, 2, 4, 16, REQUIRED},              // R32G32B32A32_FLOAT
    {41, 41, 1, 4, REQUIRED},             // R32_FLOAT
    {39, 41, 1, 4, REQUIRED},             // R32_TYPELESS
    {54, 54, 1, 2, 0},                    // R16_FLOAT
    {53, 54, 1, 2, 0},                    // R16_TYPELESS
    {56, 56, 1, 2, 0},                    // R16_UNORM
    {61, 61, 1, 1, 0},                    // R8_UNORM
    {16, 16, 2, 8, 0},                    // R32G32_FLOAT
    {34, 34, 2, 4, 0},                    // R16G16_FLOAT
    {49, 49, 2, 2, 0},                    // R8G8_UNORM
    {24, 24, 4, 4, 0},                    // R10G10B10A2_UNORM
    {26, 26, 3, 4, 0},                    // R11G11B10_FLOAT
    {42, 42, 1, 4, REQUIRED | INTEGER},   // R32_UINT
    {39, 42, 1, 4, REQUIRED | INTEGER},   // R32_TYPELESS
    {43, 43, 1, 4, REQUIRED | INTEGER},   // R32_SINT
    {3, 3, 4, 16, REQUIRED | INTEGER},    // R32G32B32A32_UINT
    {1, 3, 4, 16, REQUIRED | INTEGER},    // R32G32B32A32_TYPELESS
    {12, 12, 4, 8, REQUIRED | INTEGER},   // R16G16B16A16_UINT
};
static const float positions[][4] = {{-1, 1, 0, 1}, {1, 1, 0, 1}, {-1, -1, 0, 1}, {1, -1, 0, 1}};
static const float coordinates[][2] = {{0, 0}, {1, 0}, {0, 1}, {1, 1}};
static const float ones[] = {1, 1, 1, 1}, identity[] = {0, 0, 0, 0, 1, 1, 1, 1};
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 1, 0, D3D11_INPUT_PER_VERTEX_DATA, 0}};

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *shown, *readback;
static ID3D11RenderTargetView *screen;

static ID3D11Buffer *buffer(UINT flags, UINT size, const void *data) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .Usage = D3D11_USAGE_IMMUTABLE, .BindFlags = flags};
    D3D11_SUBRESOURCE_DATA initial = {data, 0, 0};
    ID3D11Buffer *out;
    return FAILED(ID3D11Device_CreateBuffer(dev, &desc, &initial, &out)) ? NULL : out;
}

static ID3D11Texture2D *texture(UINT format, UINT bind) {
    D3D11_TEXTURE2D_DESC desc = {SIDE, SIDE, 1, 1, format, {1, 0}, D3D11_USAGE_DEFAULT, bind, 0, 0};
    if (!bind) {
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    }
    ID3D11Texture2D *out;
    return FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &out)) ? NULL : out;
}

static const BYTE *map(ID3D11Texture2D *staging, ID3D11Texture2D *from, UINT *pitch) {
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)from);
    D3D11_MAPPED_SUBRESOURCE data;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &data)))
        return NULL;
    *pitch = data.RowPitch;
    return data.pData;
}

// Integer textures are cleared here and read back: float shaders cannot use them.
static UINT integers(const struct shape *shape, ID3D11Texture2D *image, ID3D11RenderTargetView *target) {
    static const float clear[] = {7, 300, 70000, 9};
    ID3D11Texture2D *staging = texture(shape->texture, 0);
    if (!staging)
        return 8;
    ID3D11DeviceContext_ClearRenderTargetView(ctx, target, clear);
    UINT pitch, size = shape->bytes / shape->channels;
    const BYTE *data = map(staging, image, &pitch);
    if (!data)
        return 9;
    for (UINT y = 0; y < SIDE; ++y) {
        for (UINT i = 0; i < SIDE * shape->channels; ++i) {
            const BYTE *at = data + y * pitch + i * size;
            uint32_t value = size == 4 ? *(const uint32_t *)at : *(const uint16_t *)at;
            uint32_t want = (uint32_t)clear[i % shape->channels];
            if (value != (size == 2 && want > 0xffff ? 0xffff : want))
                return 10;
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    ID3D11Texture2D_Release(staging);
    return 0;
}

static UINT floats(const struct shape *shape, ID3D11RenderTargetView *target,
                   ID3D11UnorderedAccessView *writable, ID3D11ShaderResourceView *readable) {
    // The shader writes the left half over the clear, so the right one shows that both saw one image.
    static const float clear[] = {1, 0, 1, 0}, dark[] = {0, 0, 0, 0};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, target, clear);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &writable, NULL);
    ID3D11DeviceContext_Dispatch(ctx, 2, 4, 1);
    ID3D11UnorderedAccessView *none = NULL;
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, screen, dark);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &readable);
    ID3D11DeviceContext_Draw(ctx, 4, 0);
    ID3D11ShaderResourceView *empty = NULL;
    ID3D11DeviceContext_PSSetShaderResources(ctx, 3, 1, &empty);
    UINT pitch, mask = shape->channels == 4 ? ~0u : (1u << shape->channels * 8) - 1;
    const BYTE *data = map(readback, shown, &pitch);
    if (!data)
        return 9;
    for (UINT y = 0; y < SIDE; ++y) {
        for (UINT x = 0; x < SIDE; ++x) {
            uint32_t color = x >= 16 ? 0x00ff00ff
                                     : 0xff000000 | ((x & 1) ? 0 : 255) | ((x & 2) ? 0xff00 : 0)
                                           | ((y & 1) ? 0xff0000 : 0);
            color = (color & mask) | (0xff000000 & ~mask);
            if (((const uint32_t *)(data + y * pitch))[x] != color)
                return 11;
        }
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)readback, 0);
    return 0;
}

static UINT check(const struct shape *shape) {
    UINT support = 0;
    D3D11_FEATURE_DATA_FORMAT_SUPPORT2 second = {shape->view, 0};
    ID3D11Device_CheckFormatSupport(dev, shape->view, &support);
    ID3D11Device_CheckFeatureSupport(dev, D3D11_FEATURE_FORMAT_SUPPORT2, &second, sizeof(second));
    if (shape->view == DXGI_FORMAT_R32_UINT &&
        (!(support & D3D11_FORMAT_SUPPORT_RENDER_TARGET) ||
         (support & (D3D11_FORMAT_SUPPORT_BLENDABLE | D3D11_FORMAT_SUPPORT_SHADER_SAMPLE))))
        return 12;
    int typed = !!(support & D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW);
    if (typed != !!(second.OutFormatSupport2 & D3D11_FORMAT_SUPPORT2_UAV_TYPED_STORE))
        return 1;
    ID3D11Texture2D *image = texture(shape->texture, BINDS);
    if (!typed)
        return (shape->flags & REQUIRED) ? 2 : image ? 3 : 0;
    if (!image)
        return 4;
    D3D11_RENDER_TARGET_VIEW_DESC rtv = {.Format = shape->view,
                                         .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    D3D11_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = shape->view,
                                            .ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC srv = {.Format = shape->view,
                                           .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D,
                                           .Texture2D = {0, 1}};
    ID3D11RenderTargetView *target;
    ID3D11UnorderedAccessView *writable;
    ID3D11ShaderResourceView *readable;
    ID3D11Resource *resource = (ID3D11Resource *)image;
    if (FAILED(ID3D11Device_CreateRenderTargetView(dev, resource, &rtv, &target)))
        return 5;
    if (FAILED(ID3D11Device_CreateUnorderedAccessView(dev, resource, &uav, &writable)))
        return 6;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, resource, &srv, &readable)))
        return 7;
    UINT error = (shape->flags & INTEGER) ? integers(shape, image, target)
                                          : floats(shape, target, writable, readable);
    ID3D11RenderTargetView_Release(target);
    ID3D11UnorderedAccessView_Release(writable);
    ID3D11ShaderResourceView_Release(readable);
    ID3D11Texture2D_Release(image);
    return error;
}

static UINT depth_queries(void) {
    ID3D11ComputeShader *cs, *query;
    ID3D11SamplerState *sampler;
    ID3D11Texture2D *depth = texture(DXGI_FORMAT_R32_TYPELESS, D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE);
    ID3D11Texture2D *output = texture(DXGI_FORMAT_R8G8B8A8_UNORM, BINDS);
    ID3D11Texture2D *staging = texture(DXGI_FORMAT_R8G8B8A8_UNORM, 0);
    ID3D11DepthStencilView *dsv;
    ID3D11ShaderResourceView *srv;
    ID3D11UnorderedAccessView *uav;
    D3D11_DEPTH_STENCIL_VIEW_DESC writable = {.Format = DXGI_FORMAT_D32_FLOAT,
                                             .ViewDimension = D3D11_DSV_DIMENSION_TEXTURE2D};
    D3D11_SHADER_RESOURCE_VIEW_DESC sampled = {.Format = DXGI_FORMAT_R32_FLOAT,
                                             .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
    D3D11_SAMPLER_DESC compare = {.Filter = D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_LESS, .MaxLOD = 16};
    if (!depth || !output || !staging ||
        FAILED(ID3D11Device_CreateDepthStencilView(dev, (ID3D11Resource *)depth, &writable, &dsv)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)depth, &sampled, &srv)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, (ID3D11Resource *)output, NULL, &uav)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &compare, &sampler)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, depth_compare_cs, sizeof(depth_compare_cs), NULL, &cs)))
        return 60;
    if (FAILED(ID3D11Device_CreateComputeShader(dev, resinfo_cs, sizeof(resinfo_cs), NULL, &query)))
        return 64;
    ID3D11DeviceContext_CSSetSamplers(ctx, 2, 1, &sampler);
    for (UINT pass = 0; pass < 3; ++pass) {
        ID3D11DeviceContext_CSSetShader(ctx, pass == 2 ? query : cs, NULL, 0);
        ID3D11DeviceContext_ClearDepthStencilView(ctx, dsv, D3D11_CLEAR_DEPTH, pass ? 0.25f : 0.75f, 0);
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &srv);
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &uav, NULL);
        ID3D11DeviceContext_Dispatch(ctx, SIDE / 8, SIDE / 8, 1);
        ID3D11ShaderResourceView *empty = NULL;
        ID3D11UnorderedAccessView *none = NULL;
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &empty);
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
        UINT pitch;
        const BYTE *data = map(staging, output, &pitch);
        if (!data) return 61;
        // Width, height, width at a missing mip, and number of levels.
        UINT expected = pass == 2 ? (1u << 24) | (SIDE << 8) | SIDE : (pass ? 0 : ~0u);
        for (UINT y = 0; y < SIDE; ++y)
            for (UINT x = 0; x < SIDE; ++x)
                if (((const uint32_t *)(data + y * pitch))[x] != expected) return 62 + pass;
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    }
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11ComputeShader_Release(query);
    ID3D11ComputeShader_Release(cs);
    ID3D11SamplerState_Release(sampler);
    ID3D11ShaderResourceView_Release(srv);
    ID3D11DepthStencilView_Release(dsv);
    ID3D11UnorderedAccessView_Release(uav);
    ID3D11Texture2D_Release(staging);
    ID3D11Texture2D_Release(output);
    ID3D11Texture2D_Release(depth);
    return 0;
}

uint64_t entry(void) {
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    shown = texture(DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_BIND_RENDER_TARGET);
    readback = texture(DXGI_FORMAT_R8G8B8A8_UNORM, 0);
    if (!shown || !readback ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)shown, NULL, &screen)))
        return 2;
    D3D11_SAMPLER_DESC point = {.Filter = D3D11_FILTER_MIN_MAG_MIP_POINT,
                                .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP,
                                .ComparisonFunc = D3D11_COMPARISON_NEVER,
                                .MaxLOD = D3D11_FLOAT32_MAX};
    ID3D11SamplerState *sampler;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11ComputeShader *compute;
    ID3D11InputLayout *layout;
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &point, &sampler)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, material_vs, sizeof(material_vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, material_ps, sizeof(material_ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, tile_cs, sizeof(tile_cs), NULL, &compute)) ||
        FAILED(ID3D11Device_CreateInputLayout(dev, elements, 2, material_vs, sizeof(material_vs),
                                              &layout)))
        return 3;
    ID3D11Buffer *streams[] = {buffer(D3D11_BIND_VERTEX_BUFFER, sizeof(positions), positions),
                               buffer(D3D11_BIND_VERTEX_BUFFER, sizeof(coordinates), coordinates)};
    ID3D11Buffer *scale = buffer(D3D11_BIND_CONSTANT_BUFFER, sizeof(ones), ones);
    ID3D11Buffer *range = buffer(D3D11_BIND_CONSTANT_BUFFER, sizeof(identity), identity);
    if (!streams[0] || !streams[1] || !scale || !range)
        return 4;
    UINT strides[] = {16, 8}, offsets[] = {0, 0};
    D3D11_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 2, streams, strides, offsets);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 1, 1, &scale);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_PSSetConstantBuffers(ctx, 1, 1, &range);
    ID3D11DeviceContext_PSSetSamplers(ctx, 2, 1, &sampler);
    ID3D11DeviceContext_CSSetShader(ctx, compute, NULL, 0);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &screen, NULL);
    for (UINT i = 0; i < sizeof(shapes) / sizeof(*shapes); ++i) {
        UINT error = check(&shapes[i]);
        if (error)
            return 0x80000000u | (shapes[i].texture << 16) | (shapes[i].view << 8) | error;
    }
    ID3D11PixelShader *uint_pixel;
    if (FAILED(ID3D11Device_CreatePixelShader(dev, uint_target_ps, sizeof(uint_target_ps), NULL, &uint_pixel)))
        return 50;
    ID3D11DeviceContext_PSSetShader(ctx, uint_pixel, NULL, 0);
    for (UINT i = 0; i < 2; ++i) {
        ID3D11Texture2D *image = texture(i ? DXGI_FORMAT_R32_TYPELESS : DXGI_FORMAT_R32_UINT,
                                       i ? BINDS : D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE);
        ID3D11Texture2D *staging = texture(i ? DXGI_FORMAT_R32_TYPELESS : DXGI_FORMAT_R32_UINT, 0);
        ID3D11RenderTargetView *target;
        D3D11_RENDER_TARGET_VIEW_DESC desc = {.Format = DXGI_FORMAT_R32_UINT,
                                             .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
        if (!image || !staging || FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)image,
                                                                             &desc, &target)))
            return 51;
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &target, NULL);
        ID3D11DeviceContext_Draw(ctx, 4, 0);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 0, NULL, NULL);
        UINT pitch;
        const BYTE *data = map(staging, image, &pitch);
        if (!data) return 52;
        for (UINT y = 0; y < SIDE; y++)
            for (UINT x = 0; x < SIDE; x++)
                if (((const uint32_t *)(data + y * pitch))[x] != 0x12345678) return 53 + i;
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
        ID3D11RenderTargetView_Release(target);
        ID3D11Texture2D_Release(image);
        ID3D11Texture2D_Release(staging);
    }
    ID3D11PixelShader_Release(uint_pixel);
    UINT error = depth_queries();
    return error ? error : 0x570a8000;
}
