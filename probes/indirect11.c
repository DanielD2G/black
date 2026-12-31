#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"
#define RES(t) ((ID3D11Resource *)(t))

// Byte addressing adds one to the first three words and a structured
// access increments the vertex count once more. Only the GPU copy
// has a nonempty draw (three vertices starting at four, one instance).
uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    ID3D11Buffer *args, *groups, *indices;
    ID3D11UnorderedAccessView *view;
    ID3D11ComputeShader *cs, *word;
    ID3D11VertexShader *vs;
    ID3D11PixelShader *ps;
    static const UINT init[] = {1, 0, 3, 0, 0, 3, 1, 0, 0, 0};
    static const UINT commands[] = {0, 1, 1, 1, 3, 1, 0, 0, 0};
    static const UINT order[] = {4, 5, 6};
    D3D11_BUFFER_DESC buf = {.ByteWidth = sizeof(init), .BindFlags = D3D11_BIND_UNORDERED_ACCESS,
        .MiscFlags = D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS, .StructureByteStride = 20};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = init};
    D3D11_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = DXGI_FORMAT_R32_UINT,
        .ViewDimension = D3D11_UAV_DIMENSION_BUFFER, .Buffer = {0, 10, 0}};
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &args)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(args), &uav, &view)))
        return 2;
    buf.ByteWidth = sizeof(commands);
    data.pSysMem = commands;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &groups)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, arg_word_cs, sizeof(arg_word_cs), NULL, &word)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, add_cs, sizeof(add_cs), NULL, &cs)) ||
        FAILED(ID3D11Device_CreateVertexShader(dev, vertexid_vs, sizeof(vertexid_vs), NULL, &vs)) ||
        FAILED(ID3D11Device_CreatePixelShader(dev, structured_ps, sizeof(structured_ps), NULL, &ps)))
        return 3;
    buf.ByteWidth = sizeof(order);
    buf.BindFlags = D3D11_BIND_INDEX_BUFFER;
    buf.MiscFlags = buf.StructureByteStride = 0;
    data.pSysMem = order;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &indices)))
        return 4;
    ID3D11Texture2D *target, *stage;
    ID3D11RenderTargetView *rtv;
    D3D11_TEXTURE2D_DESC desc = {.Width = 16, .Height = 16, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_RENDER_TARGET};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(target), NULL, &rtv)))
        return 5;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)))
        return 6;
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &view, NULL);
    ID3D11DeviceContext_DispatchIndirect(ctx, groups, 4);
    ID3D11UnorderedAccessView *none = NULL;
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
    ID3D11DeviceContext_VSSetShader(ctx, vs, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, ps, NULL, 0);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_IASetIndexBuffer(ctx, indices, DXGI_FORMAT_R32_UINT, 0);
    D3D11_VIEWPORT vp = {0, 0, 16, 16, 0, 1};
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &vp);
    // Resolve two records from one dispatch, then change the first on
    // the GPU. Its two vertices become a complete triangle only then.
    static const UINT expected[] = {0, 0xff00ff00u, 0xff0000ffu, 0xff00ff00u};
    for (UINT i = 0; i < 4; ++i) {
        static const FLOAT clear[4] = {0};
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &rtv, NULL);
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rtv, clear);
        if (i == 2) {
            ID3D11DeviceContext_CSSetShader(ctx, word, NULL, 0);
            ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &view, NULL);
            ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
            ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
        }
        if (i == 3)
            ID3D11DeviceContext_DrawIndexedInstancedIndirect(ctx, groups, 16);
        else if (i == 1)
            ID3D11DeviceContext_DrawIndexedInstancedIndirect(ctx, args, 20);
        else
            ID3D11DeviceContext_DrawInstancedIndirect(ctx, args, 0);
        ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(target));
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
            return 7;
        for (UINT y = 0; y < 16; ++y) {
            const UINT *row = (const UINT *)((BYTE *)map.pData + y * map.RowPitch);
            for (UINT x = 0; x < 16; ++x)
                if (row[x] != expected[i])
                    return 0xee00000000000000ull | ((uint64_t)i << 32) | row[x];
        }
        ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    }
    // Copy the GPU-written record into an interior byte range, leaving
    // sentinel values at both ends. A later dispatch must not change it.
    ID3D11Buffer *readback;
    const UINT sentinels[6] = {11, 12, 13, 14, 15, 16};
    buf = (D3D11_BUFFER_DESC){.ByteWidth = sizeof(sentinels), .Usage = D3D11_USAGE_STAGING,
                               .CPUAccessFlags = D3D11_CPU_ACCESS_READ};
    data.pSysMem = sentinels;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &readback)))
        return 8;
    D3D11_BOX box = {0, 0, 0, 16, 1, 1};
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(readback), 0, 4, 0, 0, RES(args), 0, &box);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &view, NULL);
    ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
    D3D11_MAPPED_SUBRESOURCE mapped;
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(readback), 0, D3D11_MAP_READ, 0, &mapped)))
        return 9;
    const UINT *record = mapped.pData;
    if (record[0] != 11 || record[1] != 3 || record[2] != 1 || record[3] != 4 ||
        record[4] != 0 || record[5] != 16)
        return 10;
    ID3D11DeviceContext_Unmap(ctx, RES(readback), 0);
    ID3D11Buffer_Release(readback);
    ID3D11DeviceContext_ClearState(ctx);
    return 0xd311a260;
}
