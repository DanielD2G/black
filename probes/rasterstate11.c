#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D11_DEPTH_STENCIL_DESC) == 52 && sizeof(D3D11_RASTERIZER_DESC) == 40 &&
               offsetof(ID3D11DeviceVtbl, CreateDepthStencilState) == 21 * 8 &&
               offsetof(ID3D11DeviceVtbl, CreateRasterizerState) == 22 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, OMSetDepthStencilState) == 36 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, OMGetDepthStencilState) == 92 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, RSSetState) == 43 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, RSGetState) == 94 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, RSSetScissorRects) == 45 * 8 &&
               offsetof(ID3D11DeviceContextVtbl, RSGetScissorRects) == 96 * 8,
               "D3D11 state Win64 ABI");

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    D3D11_DEPTH_STENCIL_DESC d = {
        TRUE, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_COMPARISON_GREATER_EQUAL, TRUE, 0x35, 0xc0,
        {D3D11_STENCIL_OP_ZERO, D3D11_STENCIL_OP_INCR_SAT, D3D11_STENCIL_OP_KEEP, D3D11_COMPARISON_NEVER},
        {D3D11_STENCIL_OP_REPLACE, D3D11_STENCIL_OP_INVERT, D3D11_STENCIL_OP_DECR, D3D11_COMPARISON_ALWAYS}};
    D3D11_RASTERIZER_DESC r = {
        D3D11_FILL_SOLID, D3D11_CULL_FRONT, TRUE, -2, 0.5f, -1.25f, TRUE, TRUE, FALSE, FALSE};
    ID3D11DepthStencilState *depth, *again;
    ID3D11RasterizerState *raster, *other;
    if (ID3D11Device_CreateDepthStencilState(dev, &d, NULL) != S_FALSE ||
        ID3D11Device_CreateRasterizerState(dev, &r, NULL) != S_FALSE ||
        ID3D11Device_CreateDepthStencilState(dev, &d, &depth) != S_OK || !depth ||
        ID3D11Device_CreateRasterizerState(dev, &r, &raster) != S_OK || !raster)
        return 2;
#ifdef BLACK_STATE_TYPE
    ID3D11DeviceContext_RSSetState(ctx, (ID3D11RasterizerState *)depth);
    return 3;
#elif defined(BLACK_STATE_RECTS)
    ID3D11DeviceContext_RSSetScissorRects(ctx, 17, NULL);
    return 4;
#endif
    ((BYTE *)&d)[18] = 0x7f;
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &d, &again)) || again != depth ||
        ID3D11DepthStencilState_Release(again) != 1 ||
        FAILED(ID3D11Device_CreateRasterizerState(dev, &r, &other)) || other != raster ||
        ID3D11RasterizerState_Release(other) != 1)
        return 5;
    ID3D11DepthStencilState_GetDesc(depth, &d);
    ID3D11RasterizerState_GetDesc(raster, &r);
    if (!d.DepthEnable || d.DepthWriteMask || d.DepthFunc != D3D11_COMPARISON_GREATER_EQUAL ||
        !d.StencilEnable || d.StencilReadMask != 0x35 || d.StencilWriteMask != 0xc0 ||
        d.FrontFace.StencilFailOp != D3D11_STENCIL_OP_ZERO ||
        d.BackFace.StencilPassOp != D3D11_STENCIL_OP_DECR || d.BackFace.StencilFunc != D3D11_COMPARISON_ALWAYS ||
        r.FillMode != D3D11_FILL_SOLID || r.CullMode != D3D11_CULL_FRONT || !r.FrontCounterClockwise ||
        r.DepthBias != -2 || r.DepthBiasClamp != 0.5f || r.SlopeScaledDepthBias != -1.25f ||
        !r.DepthClipEnable || !r.ScissorEnable || r.MultisampleEnable || r.AntialiasedLineEnable)
        return 6;
    ID3D11Device *parent;
    ID3D11DeviceChild *child;
    IUnknown *unknown;
    ID3D11DepthStencilState_GetDevice(depth, &parent);
    if (parent != dev || ID3D11Device_Release(parent) != 1 ||
        FAILED(ID3D11DepthStencilState_QueryInterface(depth, &IID_ID3D11DepthStencilState, (void **)&again)) ||
        again != depth || ID3D11DepthStencilState_Release(again) != 1 ||
        FAILED(ID3D11RasterizerState_QueryInterface(raster, &IID_ID3D11RasterizerState, (void **)&other)) ||
        other != raster || ID3D11RasterizerState_Release(other) != 1 ||
        FAILED(ID3D11DepthStencilState_QueryInterface(depth, &IID_ID3D11DeviceChild, (void **)&child)) ||
        (void *)child != depth || ID3D11DeviceChild_Release(child) != 1 ||
        FAILED(ID3D11RasterizerState_QueryInterface(raster, &IID_IUnknown, (void **)&unknown)) ||
        (void *)unknown != raster || IUnknown_Release(unknown) != 1 ||
        ID3D11DepthStencilState_QueryInterface(depth, &IID_ID3D11RasterizerState, (void **)&other) != E_NOINTERFACE ||
        other || ID3D11RasterizerState_AddRef(raster) != 2 || ID3D11RasterizerState_Release(raster) != 1)
        return 7;
    d.BackFace.StencilFunc = 0;
    r.CullMode = 0;
    if (ID3D11Device_CreateDepthStencilState(dev, &d, &again) != E_INVALIDARG || again ||
        ID3D11Device_CreateRasterizerState(dev, &r, &other) != E_INVALIDARG || other)
        return 8;
    UINT ref = 42;
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, &again, &ref);
    ID3D11DeviceContext_RSGetState(ctx, &other);
    if (again || other || ref)
        return 9;
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, depth, 8);
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, depth, 37);
    ID3D11DeviceContext_RSSetState(ctx, raster);
    ID3D11DeviceContext_RSSetState(ctx, raster);
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, NULL, &ref);
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, &again, NULL);
    ID3D11DeviceContext_RSGetState(ctx, &other);
    if (ref != 37 || again != depth || other != raster ||
        ID3D11DepthStencilState_Release(again) != 2 || ID3D11RasterizerState_Release(other) != 2)
        return 10;
    D3D11_RECT rects[3] = {{1, 2, 3, 4}, {5, 6, 7, 8}, {9, 10, 11, 12}};
    ID3D11DeviceContext_RSSetScissorRects(ctx, 2, rects);
    rects[0].left = 23;
    UINT n = 0;
    ID3D11DeviceContext_RSGetScissorRects(ctx, &n, NULL);
    if (n != 2)
        return 11;
    n = 3;
    ID3D11DeviceContext_RSGetScissorRects(ctx, &n, rects);
    if (n != 2 || rects[0].left != 1 || rects[1].bottom != 8 || rects[2].right)
        return 12;
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, &again, &ref);
    ID3D11DeviceContext_RSGetState(ctx, &other);
    ID3D11DeviceContext_RSGetScissorRects(ctx, &n, NULL);
    if (again || other || ref || n || ID3D11DepthStencilState_Release(depth) ||
        ID3D11RasterizerState_Release(raster))
        return 13;
    D3D11_DEPTH_STENCIL_DESC off = {0};
    if (FAILED(ID3D11Device_CreateDepthStencilState(dev, &off, &depth)))
        return 14;
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, depth, 7);
    if (ID3D11DepthStencilState_Release(depth) != 1)
        return 15;
    ID3D11DeviceContext_OMSetDepthStencilState(ctx, NULL, 33);
    ID3D11DeviceContext_OMGetDepthStencilState(ctx, &again, &ref);
    if (again || ref != 33 || ID3D11DeviceContext_Release(ctx) || ID3D11Device_Release(dev))
        return 16;
    return 0x52533131;
}
