#define INITGUID
#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

static int raw(ID3D11Device *dev, ID3D11DeviceContext *ctx, UINT size, UINT stride) {
    D3D11_BUFFER_DESC d = {size, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
                           0, D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS, stride};
    ID3D11Buffer *buf, *again;
    if (ID3D11Device_CreateBuffer(dev, &d, NULL, NULL) != S_FALSE ||
        ID3D11Device_CreateBuffer(dev, &d, NULL, &buf) != S_OK || !buf)
        return 1;
    D3D11_RESOURCE_DIMENSION dim;
    D3D11_BUFFER_DESC copy;
    ID3D11Buffer_GetType(buf, &dim);
    ID3D11Buffer_GetDesc(buf, &copy);
    ID3D11Buffer_SetEvictionPriority(buf, 0x50000000);
    if (dim != D3D11_RESOURCE_DIMENSION_BUFFER || copy.ByteWidth != size || copy.Usage ||
        copy.StructureByteStride != stride || copy.BindFlags != d.BindFlags || copy.CPUAccessFlags ||
        copy.MiscFlags != d.MiscFlags || ID3D11Buffer_GetEvictionPriority(buf) != 0x50000000 ||
        FAILED(ID3D11Buffer_QueryInterface(buf, &IID_ID3D11Buffer, (void **)&again)) ||
        again != buf || ID3D11Buffer_Release(again) != 1 ||
        FAILED(ID3D11Buffer_QueryInterface(buf, &IID_ID3D11Resource, (void **)&again)) ||
        again != buf || ID3D11Buffer_Release(again) != 1 ||
        ID3D11Buffer_QueryInterface(buf, &IID_ID3D11Texture2D, (void **)&again) != E_NOINTERFACE || again)
        return 2;
    UINT first = size > 4 ? 3 : 0;
    UINT count = size / 4 - first;
    D3D11_SHADER_RESOURCE_VIEW_DESC s = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D11_SRV_DIMENSION_BUFFEREX, .BufferEx = {first, count, D3D11_BUFFEREX_SRV_FLAG_RAW}};
    D3D11_UNORDERED_ACCESS_VIEW_DESC u = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D11_UAV_DIMENSION_BUFFER, .Buffer = {first, count, D3D11_BUFFER_UAV_FLAG_RAW}};
    ID3D11Resource *res = (ID3D11Resource *)buf, *parent;
    ID3D11ShaderResourceView *srv;
    ID3D11UnorderedAccessView *uav;
    if (ID3D11Device_CreateShaderResourceView(dev, res, &s, NULL) != S_FALSE ||
        ID3D11Device_CreateUnorderedAccessView(dev, res, &u, NULL) != S_FALSE ||
        ID3D11Device_CreateShaderResourceView(dev, res, &s, &srv) != S_OK || !srv ||
        ID3D11Device_CreateUnorderedAccessView(dev, res, &u, &uav) != S_OK || !uav)
        return 3;
    D3D11_SHADER_RESOURCE_VIEW_DESC rs;
    D3D11_UNORDERED_ACCESS_VIEW_DESC ru;
    ID3D11ShaderResourceView_GetDesc(srv, &rs);
    ID3D11UnorderedAccessView_GetDesc(uav, &ru);
    ID3D11ShaderResourceView_GetResource(srv, &parent);
    if (parent != res || ID3D11Resource_Release(parent) != 3 ||
        rs.Format != s.Format || rs.ViewDimension != s.ViewDimension || rs.BufferEx.FirstElement != first ||
        rs.BufferEx.NumElements != count || rs.BufferEx.Flags != s.BufferEx.Flags ||
        ru.Format != u.Format || ru.ViewDimension != u.ViewDimension || ru.Buffer.FirstElement != first ||
        ru.Buffer.NumElements != count || ru.Buffer.Flags != u.Buffer.Flags)
        return 4;
    ID3D11UnorderedAccessView *bad = uav;
    u.Buffer.NumElements++;
    if (ID3D11Device_CreateUnorderedAccessView(dev, res, &u, &bad) != E_INVALIDARG || bad)
        return 5;
    u.Buffer.NumElements = 1;
    u.Buffer.Flags = 0;
    s.BufferEx.FirstElement = UINT32_MAX;
    if (ID3D11Device_CreateUnorderedAccessView(dev, res, &u, &bad) != E_INVALIDARG || bad ||
        ID3D11Device_CreateShaderResourceView(dev, res, &s, NULL) != E_INVALIDARG)
        return 6;
    UINT value = 0x10203040;
    D3D11_BOX box = {size - 4, 0, 0, size, 1, 1};
    ID3D11DeviceContext_UpdateSubresource(ctx, res, 0, &box, &value, 0, 0);
    ID3D11DeviceContext_PSSetShaderResources(ctx, 0, 1, &srv);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &uav, NULL);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 1, 1, &srv);
    if (ID3D11ShaderResourceView_Release(srv) || ID3D11UnorderedAccessView_Release(uav) != 1 ||
        ID3D11Buffer_Release(buf) != 1)
        return 7;
    ID3D11DeviceContext_ClearState(ctx);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    int err = raw(dev, ctx, 4, 4);
    if (err)
        return 10 + err;
    err = raw(dev, ctx, 512, 16);
    if (err)
        return 20 + err;
    D3D11_BUFFER_DESC d = {512, D3D11_USAGE_DYNAMIC, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE,
                           D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, 16};
    ID3D11Buffer *buf;
    ID3D11ShaderResourceView *srv;
    D3D11_SHADER_RESOURCE_VIEW_DESC s = {.Format = DXGI_FORMAT_UNKNOWN, .ViewDimension = D3D11_SRV_DIMENSION_BUFFER};
    s.Buffer.NumElements = 32;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &d, NULL, &buf)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)buf, &s, &srv)))
        return 30;
    ID3D11Resource *res = (ID3D11Resource *)buf;
    D3D11_MAPPED_SUBRESOURCE mapped;
    if (ID3D11DeviceContext_Map(ctx, res, 0, D3D11_MAP_READ, 0, &mapped) != E_INVALIDARG ||
        FAILED(ID3D11DeviceContext_Map(ctx, res, 0, D3D11_MAP_WRITE_DISCARD, 0, &mapped)) ||
        !mapped.pData || mapped.RowPitch < 512 || mapped.DepthPitch < 512)
        return 31;
    ((UINT *)mapped.pData)[127] = 0x11223344;
    if (ID3D11DeviceContext_Map(ctx, res, 0, D3D11_MAP_WRITE_DISCARD, 0, &mapped) != E_INVALIDARG)
        return 32;
    ID3D11DeviceContext_Unmap(ctx, res, 0);
    s.Buffer.NumElements++;
    if (ID3D11Device_CreateShaderResourceView(dev, res, &s, NULL) != E_INVALIDARG ||
        ID3D11Device_CreateUnorderedAccessView(dev, res, NULL, NULL) != E_INVALIDARG ||
        ID3D11Buffer_Release(buf) != 1 || ID3D11ShaderResourceView_Release(srv))
        return 33;
    d.StructureByteStride = 0;
    if (ID3D11Device_CreateBuffer(dev, &d, NULL, &buf) != E_INVALIDARG || buf)
        return 34;
    d = (D3D11_BUFFER_DESC){1280, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
                            0, D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS, 4};
    s.Format = DXGI_FORMAT_R32_UINT;
    s.Buffer.NumElements = 320;
    D3D11_UNORDERED_ACCESS_VIEW_DESC u = {.Format = DXGI_FORMAT_R32_UINT,
        .ViewDimension = D3D11_UAV_DIMENSION_BUFFER, .Buffer = {0, 320, 0}};
    ID3D11UnorderedAccessView *uav;
    if (FAILED(ID3D11Device_CreateBuffer(dev, &d, NULL, &buf)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, (ID3D11Resource *)buf, &s, &srv)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, (ID3D11Resource *)buf, &u, &uav)) ||
        ID3D11Buffer_Release(buf) != 2 || ID3D11ShaderResourceView_Release(srv) ||
        ID3D11UnorderedAccessView_Release(uav) || ID3D11DeviceContext_Release(ctx) || ID3D11Device_Release(dev))
        return 35;
    return 0xb0110003;
}
