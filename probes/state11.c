#define INITGUID
#define COBJMACROS
#include <d3d11_1.h>
#include <stdint.h>
#include <stddef.h>

_Static_assert(offsetof(IDXGIDeviceVtbl, GetAdapter) == 7 * 8, "GetAdapter slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, ClearState) == 110 * 8, "ClearState slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, Flush) == 111 * 8, "Flush slot");
#ifndef ROUNDS
#define ROUNDS 8
#endif

static HRESULT create(IDXGIAdapter *adapter, UINT flags, ID3D11Device **dev,
                      D3D_FEATURE_LEVEL *out, ID3D11DeviceContext **ctx) {
    const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0,
                                       D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
    D3D_DRIVER_TYPE driver = adapter ? D3D_DRIVER_TYPE_UNKNOWN : D3D_DRIVER_TYPE_HARDWARE;
    return D3D11CreateDevice(adapter, driver, NULL, flags, levels, 4, D3D11_SDK_VERSION, dev, out, ctx);
}

static int check_adapter(ID3D11Device *dev, IDXGIAdapter **selected) {
    IDXGIDevice *dxgi;
    if (FAILED(ID3D11Device_QueryInterface(dev, &IID_IDXGIDevice, (void **)&dxgi)) || !dxgi)
        return 31;
    ID3D11Device *d3d;
    IDXGIObject *object;
    IUnknown *identity;
    if (FAILED(IDXGIDevice_QueryInterface(dxgi, &IID_IUnknown, (void **)&identity)) ||
        identity != (IUnknown *)dev || IUnknown_Release(identity) != 2 ||
        FAILED(IDXGIDevice_QueryInterface(dxgi, &IID_ID3D11Device, (void **)&d3d)) ||
        d3d != dev || ID3D11Device_Release(d3d) != 2 ||
        FAILED(ID3D11Device_QueryInterface(dev, &IID_IDXGIObject, (void **)&object)) ||
        object != (IDXGIObject *)dxgi || IDXGIObject_Release(object) != 2) return 32;

    IDXGIAdapter *previous = *selected, *parent;
    if (previous && IDXGIAdapter_Release(previous)) return 33;
    if (IDXGIDevice_GetAdapter(dxgi, NULL) != E_INVALIDARG ||
        FAILED(IDXGIDevice_GetAdapter(dxgi, selected)) || !*selected ||
        (previous && *selected != previous)) return 34;
    if (FAILED(IDXGIDevice_GetParent(dxgi, &IID_IDXGIAdapter, (void **)&parent)) ||
        parent != *selected || IDXGIAdapter_Release(parent) != 1 ||
        IDXGIDevice_GetParent(dxgi, &IID_IDXGIFactory, (void **)&parent) != E_NOINTERFACE || parent)
        return 35;
    IDXGIFactory *factory;
    IDXGIAdapter *enumerated;
    DXGI_ADAPTER_DESC desc;
    if (FAILED(IDXGIAdapter_GetParent(*selected, &IID_IDXGIFactory, (void **)&factory)) ||
        FAILED(IDXGIFactory_EnumAdapters(factory, 0, &enumerated)) || enumerated != *selected ||
        FAILED(IDXGIAdapter_GetDesc(enumerated, &desc)) || !desc.VendorId || !desc.Description[0])
        return 36;
    if (IDXGIAdapter_Release(enumerated) != 1 || IDXGIFactory_Release(factory) != 1 ||
        IDXGIDevice_Release(dxgi) != 1) return 37;
    return 0;
}

static int commands(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    UINT flags, levels;
    const UINT depth = D3D11_FORMAT_SUPPORT_TEXTURE2D | D3D11_FORMAT_SUPPORT_DEPTH_STENCIL;
    const UINT required = D3D11_FORMAT_SUPPORT_RENDER_TARGET | D3D11_FORMAT_SUPPORT_TEXTURE2D |
                          D3D11_FORMAT_SUPPORT_SHADER_SAMPLE;
    D3D11_FEATURE_DATA_FORMAT_SUPPORT format = {.InFormat = DXGI_FORMAT_R8G8B8A8_UNORM};
    if (FAILED(ID3D11Device_CheckFormatSupport(dev, format.InFormat, &flags)) ||
        (flags & required) != required ||
        FAILED(ID3D11Device_CheckFeatureSupport(dev, D3D11_FEATURE_FORMAT_SUPPORT, &format, sizeof(format))) ||
        format.OutFormatSupport != flags) return 41;
    if (FAILED(ID3D11Device_CheckMultisampleQualityLevels(dev, format.InFormat, 1, &levels)) ||
        levels != 1 || FAILED(ID3D11Device_CheckMultisampleQualityLevels(dev, format.InFormat, 4, &levels)) ||
        levels != 0 || ID3D11Device_CheckMultisampleQualityLevels(dev, format.InFormat, 0, &levels) != E_INVALIDARG ||
        FAILED(ID3D11Device_CheckFormatSupport(dev, DXGI_FORMAT_D32_FLOAT, &flags)) ||
        (flags & depth) != depth) return 42;

    D3D11_TEXTURE2D_DESC desc = {.Width = 32, .Height = 8, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_B8G8R8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *image, *staging;
    ID3D11RenderTargetView *view;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &image)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)image, NULL, &view)))
        return 21;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging))) return 22;

    ID3D11Buffer *vertex;
    D3D11_BUFFER_DESC b = {.ByteWidth = 64, .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    UINT stride = 16, offset = 0;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &b, NULL, &vertex))) return 23;
    UINT tag = 0x11223344, size = 0, readback = 0;
    ID3D11Device *owner = NULL;
    ID3D11Buffer_GetDevice(vertex, &owner);
    if (owner != dev) return 43;
    ID3D11Device_Release(owner);
    if (ID3D11Buffer_GetPrivateData(vertex, &IID_ID3D11Buffer, &size, NULL) != DXGI_ERROR_NOT_FOUND ||
        FAILED(ID3D11Buffer_SetPrivateData(vertex, &IID_ID3D11Buffer, sizeof(tag), &tag)) ||
        ID3D11Buffer_GetPrivateData(vertex, &IID_ID3D11Buffer, &size, &readback) != DXGI_ERROR_MORE_DATA ||
        size != sizeof(tag) ||
        FAILED(ID3D11Buffer_GetPrivateData(vertex, &IID_ID3D11Buffer, &size, &readback)) ||
        readback != tag) return 44;
    ID3D11ShaderResourceView *empty[2] = {0};
    ID3D11DeviceContext_GSSetShaderResources(ctx, 126, 2, empty);
    ID3D11DeviceContext_HSSetShaderResources(ctx, 0, 2, empty);
    ID3D11DeviceContext_DSSetShaderResources(ctx, 0, 2, empty);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 2, empty);
    static ID3D11UnorderedAccessView *clear_uavs[64] = {0};
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 8, 56, clear_uavs, NULL);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 64, clear_uavs, NULL);
    D3D11_VIEWPORT empty_area = {0};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &empty_area);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &vertex, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    D3D11_VIEWPORT vp = {0, 0, 32, 8, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11RenderTargetView *current = NULL;
    ID3D11DeviceContext_OMGetRenderTargets(ctx, 1, &current, NULL);
    if (current != view || ID3D11RenderTargetView_Release(current) == 0) return 45;
    D3D11_PRIMITIVE_TOPOLOGY topology;
    ID3D11DeviceContext_IAGetPrimitiveTopology(ctx, &topology);
    UINT count = 1;
    ID3D11DeviceContext_RSGetViewports(ctx, &count, &vp);
    if (count != 1 || topology != D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST || vp.Width != 32) return 24;

    const float red[4] = {1, 0, 0, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, red);
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11DeviceContext_OMGetRenderTargets(ctx, 1, &current, NULL);
    if (current) return 46;
    ID3D11DeviceContext_IAGetPrimitiveTopology(ctx, &topology);
    ID3D11DeviceContext_RSGetViewports(ctx, &count, NULL);
    if (count || topology != D3D11_PRIMITIVE_TOPOLOGY_UNDEFINED || ID3D11Buffer_Release(vertex))
        return 25;
    ID3D11DeviceContext_Flush(ctx);
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)image);
    ID3D11DeviceContext_Flush(ctx);
    ID3D11DeviceContext_Flush(ctx);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 26;
    for (unsigned y = 0; y < desc.Height; ++y) {
        const uint32_t *row = (const uint32_t *)((BYTE *)map.pData + y * map.RowPitch);
        for (unsigned x = 0; x < desc.Width; ++x)
            if (row[x] != 0xffff0000) return 27;
    }
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(staging);
    ID3D11Texture2D_Release(image);
    return 0;
}

static int check_runtime(ID3D11Device *dev, ID3D11DeviceContext *ctx) {
    ID3D11Device1 *runtime;
    ID3D11DeviceContext1 *immediate, *queried, *deferred = (void *)1;
    D3D11_FEATURE_DATA_D3D11_OPTIONS options;
    if (FAILED(ID3D11Device_QueryInterface(dev, &IID_ID3D11Device1, (void **)&runtime)) ||
        !runtime || ID3D11Device1_GetFeatureLevel(runtime) != D3D_FEATURE_LEVEL_11_0)
        return 6;
    options.ConstantBufferOffsetting = TRUE;
    if (FAILED(ID3D11Device1_CheckFeatureSupport(runtime, D3D11_FEATURE_D3D11_OPTIONS,
                                                &options, sizeof(options))) ||
        options.ConstantBufferOffsetting || options.ConstantBufferPartialUpdate ||
        options.ClearView || options.OutputMergerLogicOp)
        return 51;
    ID3D11Device1_GetImmediateContext1(runtime, &immediate);
    if (FAILED(ID3D11DeviceContext_QueryInterface(ctx, &IID_ID3D11DeviceContext1, (void **)&queried)) ||
        !immediate || immediate != queried || ID3D11DeviceContext1_Release(queried) != 2 ||
        ID3D11DeviceContext1_Release(immediate) != 1)
        return 52;
    if (SUCCEEDED(ID3D11Device1_CreateDeferredContext1(runtime, 0, &deferred)) || deferred ||
        ID3D11Device1_Release(runtime) != 1)
        return 53;
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev, *again;
    ID3D11DeviceContext *ctx, *other;
    D3D_FEATURE_LEVEL level;
    UINT bgra = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    IDXGIAdapter *adapter = NULL;
    if (create(NULL, D3D11_CREATE_DEVICE_DEBUG, &dev, &level, &ctx) != DXGI_ERROR_SDK_COMPONENT_MISSING ||
        dev || ctx || level) return 1;
    if (create(NULL, 0x80000000, &dev, &level, &ctx) != E_INVALIDARG || dev || ctx || level) return 2;
    for (UINT i = 0; i < ROUNDS + 2; i++) {
        const UINT flags = bgra | ((i & 1) ? D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS : 0);
        if (FAILED(create(adapter, flags, &dev, &level, &ctx)) || !dev || !ctx ||
            level != D3D_FEATURE_LEVEL_11_0) return 3;
        if (i < 2) {
            int result = check_adapter(dev, &adapter);
            if (result) return result;
            if (i == 1) {
                if (IDXGIAdapter_Release(adapter)) return 38;
                adapter = NULL;
            }
        }
        if (ID3D11Device_GetCreationFlags(dev) != flags || ID3D11Device_GetFeatureLevel(dev) != level ||
            ID3D11DeviceContext_GetType(ctx) != D3D11_DEVICE_CONTEXT_IMMEDIATE ||
            ID3D11DeviceContext_GetContextFlags(ctx)) return 4;
        if (FAILED(ID3D11Device_QueryInterface(dev, &IID_ID3D11Device, (void **)&again)) ||
            again != dev || ID3D11Device_Release(again) != 1) return 5;
        int runtime = check_runtime(dev, ctx);
        if (runtime) return runtime;
        if (FAILED(ID3D11DeviceContext_QueryInterface(ctx, &IID_ID3D11DeviceChild, (void **)&other)) ||
            other != ctx || ID3D11DeviceContext_Release(other) != 1) return 7;
        ID3D11Device_GetImmediateContext(dev, &other);
        ID3D11DeviceContext_GetDevice(ctx, &again);
        if (again != dev || other != ctx || ID3D11Device_Release(again) != 1 ||
            ID3D11DeviceContext_Release(other) != 1) return 8;
#ifndef NO_DRAW
        if (i >= ROUNDS) {
            int result = commands(dev, ctx);
            if (result) return result;
        }
#endif
        ID3D11DeviceContext_ClearState(ctx);
        ID3D11DeviceContext_Flush(ctx);
        if (ID3D11DeviceContext_Release(ctx) != 0 || ID3D11Device_Release(dev) != 0) return 9;
    }
    return 0x44313153;
}
