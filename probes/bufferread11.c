#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"
#define RES(t) ((ID3D11Resource *)(t))

enum { SIDE = 64 };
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
    static const UINT counts[] = {99, 19, 37, 73, 127};
    static const float colors[5][4] = {{0}, {1,0,0,1}, {0,1,0,1}, {0,0,1,1}, {1,1,1,1}};
    ID3D11Buffer *buffers[2];
    ID3D11ShaderResourceView *views[2];
    for (UINT i = 0; i < 2; ++i) {
        UINT stride = i ? 16 : 4;
        D3D11_BUFFER_DESC buffer = {.ByteWidth = 5 * stride, .BindFlags = D3D11_BIND_SHADER_RESOURCE,
            .MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, .StructureByteStride = stride};
        D3D11_SUBRESOURCE_DATA data = {.pSysMem = i ? (const void *)colors : (const void *)counts};
        D3D11_SHADER_RESOURCE_VIEW_DESC srv = {.ViewDimension = D3D11_SRV_DIMENSION_BUFFER,
            .Buffer = {.FirstElement = 1, .NumElements = 4}};
        if (FAILED(ID3D11Device_CreateBuffer(dev, &buffer, &data, &buffers[i])) ||
            FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(buffers[i]), &srv, &views[i])))
            return 3;
    }
    D3D11_SHADER_RESOURCE_VIEW_DESC first = {.ViewDimension = D3D11_SRV_DIMENSION_BUFFER,
        .Buffer = {.FirstElement = 0, .NumElements = 4}};
    ID3D11ShaderResourceView *shifted;
    if (FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(buffers[0]), &first, &shifted)))
        return 7;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, buffer_read_ps, sizeof(buffer_read_ps), NULL, &ps)))
        return 4;
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 2, views);
    const FLOAT clear[4] = {1, 0, 1, 1};
    ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
    D3D11_VIEWPORT vp = {0, 0, SIDE, SIDE, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    // Both subranges now have GPU storage. Rebinding the first must also
    // update the descriptor when there is no intervening state change.
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &shifted);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, views);
    ID3D11DeviceContext_Draw(ctx, 3, 0);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 5;
    for (UINT y = 0; y < SIDE; ++y) {
        const UINT *row = (const UINT *)((const BYTE *)map.pData + y * map.RowPitch);
        for (UINT x = 0; x < SIDE; ++x) {
            static const UINT expected[] = {0x130000ff, 0x2500ff00, 0x49ff0000, 0x7fffffff};
            if (row[x] != (x < 4 ? expected[x] : 0))
                return 0xee00000000000000ull | ((uint64_t)(y * SIDE + x) << 32) | row[x];
        }
    }
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11ShaderResourceView_Release(shifted);
    for (UINT i = 0; i < 2; ++i) {
        ID3D11ShaderResourceView_Release(views[i]);
        if (ID3D11Buffer_Release(buffers[i]))
            return 6;
    }
    ID3D11RenderTargetView_Release(rtv);
    ID3D11VertexShader_Release(vs);
    ID3D11PixelShader_Release(ps);
    ID3D11Texture2D_Release(stage);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    return SIDE * SIDE;
}
