#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"
#define RES(t) ((ID3D11Resource *)(t))

enum { SIDE = 64, VERTICES = 3280 };
static const float triangle[VERTICES + 1][5] = {
    {0}, {-1, 1, 0, 1, 0}, {3, 1, 0, 1, 0}, {-1, -3, 0, 1, 0}
};

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *target, *stage;
    ID3D11RenderTargetView *rtv;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 2;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 3;
    ID3D11Buffer *positions, *color;
    D3D11_BUFFER_DESC buffer = {.ByteWidth=sizeof(triangle), .Usage=D3D11_USAGE_DEFAULT,
        .BindFlags=D3D11_BIND_SHADER_RESOURCE, .MiscFlags=D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
        .StructureByteStride=20};
    D3D11_SUBRESOURCE_DATA initial = {.pSysMem=triangle};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &initial, &positions)))
        return 4;
    buffer.ByteWidth = 12;
    buffer.StructureByteStride = 4;
    buffer.Usage = D3D11_USAGE_DYNAMIC;
    buffer.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, NULL, &color)))
        return 5;
    ID3D11ShaderResourceView *views[2];
    D3D11_SHADER_RESOURCE_VIEW_DESC srv = {.ViewDimension=D3D11_SRV_DIMENSION_BUFFER,
        .Buffer={.FirstElement=1, .NumElements=VERTICES}};
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(positions), &srv, &views[0])))
        return 6;
    srv.Buffer.NumElements=1;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(color), &srv, &views[1])))
        return 7;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    if (FAILED(ID3D11Device_CreateVertexShader(dev, structured_vs, sizeof(structured_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, structured_ps, sizeof(structured_ps), NULL, &ps)))
        return 8;
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_VSSetShaderResources(ctx, 0, 2, views);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    const FLOAT clear[4] = {1,0,1,1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx,rtv,clear);
    D3D11_MAPPED_SUBRESOURCE map;
    for (UINT pass = 0; pass < 4; ++pass) {
        if (pass==2) {
            float green=1;
            for (UINT i=0;i<3;++i) {
                UINT first=20*(i+1)+16;
                D3D11_BOX box={first,0,0,first+4,1,1};
                ID3D11DeviceContext_UpdateSubresource(ctx,RES(positions),0,&box,&green,0,0);
            }
        }
        if (FAILED(ID3D11DeviceContext_Map(ctx,RES(color),0,D3D11_MAP_WRITE_DISCARD,0,&map)))
            return 9;
        float *p=map.pData;
        p[0]=p[2]=1;
        p[1]=(pass & 1) ? 1 : 0;
        ID3D11DeviceContext_Unmap(ctx,RES(color),0);
        D3D11_VIEWPORT vp={pass * 16,0,16,SIDE,0,1};
        ID3D11DeviceContext_RSSetViewports(ctx,1,&vp);
        ID3D11DeviceContext_Draw(ctx,3,0);
    }
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 10;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x) {
            UINT expected = (x & 16 ? 255 : 0) | (x & 32 ? 0xff00 : 0);
            if (row[x] != expected)
                return 0xee00000000000000ull | ((uint64_t)(y * SIDE + x) << 32) | row[x];
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11DeviceContext_ClearState(ctx);
    for (UINT i=0;i<2;++i)
        ID3D11ShaderResourceView_Release(views[i]);
    if (ID3D11Buffer_Release(positions) || ID3D11Buffer_Release(color))
        return 11;
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11Texture2D_Release(stage);
    ID3D11RenderTargetView_Release(rtv);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return SIDE * SIDE;
}
