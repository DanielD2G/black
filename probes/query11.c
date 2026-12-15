#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(offsetof(ID3D11DeviceContextVtbl, Begin) == 27 * 8, "Begin slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, End) == 28 * 8, "End slot");
_Static_assert(offsetof(ID3D11DeviceContextVtbl, GetData) == 29 * 8, "GetData slot");
_Static_assert(offsetof(ID3D11QueryVtbl, GetDesc) == 8 * 8, "GetDesc slot");
_Static_assert(sizeof(D3D11_QUERY_DATA_TIMESTAMP_DISJOINT) == 16, "timestamp ABI");

static HRESULT create(ID3D11Device *dev, D3D11_QUERY kind, ID3D11Query **query) {
    D3D11_QUERY_DESC desc = {kind, 0};
    return ID3D11Device_CreateQuery(dev, &desc, query);
}

#define ASYNC(q) ((ID3D11Asynchronous *)(q))
#define START(q) ID3D11DeviceContext_Begin(ctx, ASYNC(q))
#define STOP(q) ID3D11DeviceContext_End(ctx, ASYNC(q))
#define GET(q, data, size, flags) ID3D11DeviceContext_GetData(ctx, ASYNC(q), data, size, flags)
#define POLL(q, data) GET(q, data, sizeof(*(data)), D3D11_ASYNC_GETDATA_DONOTFLUSH)

static HRESULT ready(ID3D11DeviceContext *ctx, ID3D11Query *query, UINT flags) {
    ULONGLONG start = GetTickCount64();
    do {
        if (flags & D3D11_ASYNC_GETDATA_DONOTFLUSH) Sleep(1);
        HRESULT hr = GET(query, NULL, 0, flags);
        if (hr != S_FALSE) return hr;
        flags = D3D11_ASYNC_GETDATA_DONOTFLUSH;
    } while (GetTickCount64() - start < 2000);
    return S_FALSE;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL,
                                 D3D11_CREATE_DEVICE_BGRA_SUPPORT, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx))) return 1;
    ID3D11Query *event, *disjoint, *start, *stop, *extra;
    D3D11_QUERY_DESC desc = {D3D11_QUERY_EVENT, 1};
    if (ID3D11Device_CreateQuery(dev, &desc, &event) != E_INVALIDARG || event ||
        create(dev, D3D11_QUERY_OCCLUSION, &event) != DXGI_ERROR_UNSUPPORTED || event ||
        create(dev, D3D11_QUERY_EVENT, NULL) != S_FALSE ||
        FAILED(create(dev, D3D11_QUERY_EVENT, &event))) return 2;
    ID3D11Query_GetDesc(event, &desc);
    if (desc.Query != D3D11_QUERY_EVENT || desc.MiscFlags || ID3D11Query_GetDataSize(event) != 4)
        return 3;
    ID3D11Asynchronous *async;
    if (FAILED(ID3D11Query_QueryInterface(event, &IID_ID3D11Asynchronous, (void **)&async)) ||
        async != ASYNC(event) || ID3D11Asynchronous_Release(async) != 1 ||
        FAILED(ID3D11Query_QueryInterface(event, &IID_ID3D11Query, (void **)&extra)) ||
        extra != event || ID3D11Query_Release(extra) != 1 ||
        ID3D11Query_QueryInterface(event, &IID_ID3D11Device, (void **)&extra) != E_NOINTERFACE || extra)
        return 4;
    ID3D11Device *parent;
    ID3D11Query_GetDevice(event, &parent);
    if (parent != dev || ID3D11Device_Release(parent) != 1) return 5;
    BOOL done = -1;
    STOP(event);
    if (GET(event, NULL, 4, 0) != E_INVALIDARG || GET(event, &done, 8, 0) != E_INVALIDARG ||
        GET(event, NULL, 0, 2) != E_INVALIDARG || POLL(event, &done) != S_FALSE || done != -1)
        return 6;
    if (ready(ctx, event, 0) != S_OK || POLL(event, &done) != S_OK || !done) return 7;
    if (FAILED(create(dev, D3D11_QUERY_TIMESTAMP_DISJOINT, &disjoint)) ||
        FAILED(create(dev, D3D11_QUERY_TIMESTAMP, &start)) ||
        FAILED(create(dev, D3D11_QUERY_TIMESTAMP, &stop)) ||
        FAILED(create(dev, D3D11_QUERY_TIMESTAMP, &extra))) return 8;
    if (ID3D11Query_GetDataSize(disjoint) != 16 || ID3D11Query_GetDataSize(start) != 8) return 9;
    D3D11_TEXTURE2D_DESC td = {.Width = 128, .Height = 128, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *image;
    ID3D11RenderTargetView *view;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &td, NULL, &image)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)image, NULL, &view))) return 10;
    const float green[] = {0, 1, 0, 1};
    START(disjoint);
    STOP(start);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, green);
    for (UINT i = 0; i < 70; ++i) STOP(extra);
    if (ID3D11Query_Release(extra)) return 11;
    STOP(stop);
    STOP(disjoint);
    STOP(event);
    ID3D11DeviceContext_ClearState(ctx);
    if (GET(disjoint, NULL, 0, 1) != S_FALSE || GET(stop, NULL, 0, 1) != S_FALSE) return 12;
    ID3D11DeviceContext_Flush(ctx);
    if (ready(ctx, event, 1) != S_OK) return 13;
    D3D11_QUERY_DATA_TIMESTAMP_DISJOINT freq;
    UINT64 t0, t1, repeated;
    if (POLL(disjoint, &freq) != S_OK || !freq.Frequency || POLL(start, &t0) != S_OK ||
        POLL(stop, &t1) != S_OK || (!freq.Disjoint && t1 < t0) || !(t0 | t1)) return 14;
    START(disjoint);
    if (GET(disjoint, NULL, 0, 0) != S_FALSE) return 15;
    STOP(event);
    if (GET(stop, &repeated, sizeof(repeated), 0) != S_OK || repeated != t1 ||
        GET(event, NULL, 0, 1) != S_FALSE || ready(ctx, event, 0) != S_OK) return 16;
    STOP(stop);
    STOP(disjoint);
    if (GET(stop, NULL, 0, 1) != S_FALSE || ready(ctx, disjoint, 0) != S_OK ||
        POLL(stop, &repeated) != S_OK || POLL(disjoint, &freq) != S_OK || !freq.Frequency) return 17;
    if (POLL(start, &repeated) != S_OK || repeated != t0) return 18;
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(image);
    ID3D11Query_Release(disjoint);
    ID3D11Query_Release(event);
    ID3D11Query_Release(start);
    ID3D11Query_Release(stop);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx))) return 19;
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return 0x51313154;
}
