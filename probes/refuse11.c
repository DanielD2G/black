// What a program sees when it asks for objects that Black cannot make: an error code and no object.
#define COBJMACROS
#define INITGUID
#include <d3d11.h>
#include <d3d12.h>
#include <stdint.h>
#include "shaders.h"

#define JUNK ((void *)0x1234)
#define NOT_IMPLEMENTED ((HRESULT)0x80004001)
#define INVALID_ARGUMENT ((HRESULT)0x80070057)

static int refused(HRESULT result, HRESULT expected, void **out) {
    int right = result == expected && !*out;
    *out = JUNK;
    return right;
}

static UINT modern(void) {
    static const BYTE garbage[64] = {'D', 'X', 'B', 'C', 1, 2, 3};
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 0x40;
    void *out = JUNK;
    if (!refused(ID3D12Device_CreateRootSignature(dev, 0, garbage, sizeof(garbage),
                                                  &IID_ID3D12RootSignature, &out),
                 INVALID_ARGUMENT, &out))
        return 0x41;
    D3D12_COMPUTE_PIPELINE_STATE_DESC compute = {.CS = {garbage, sizeof(garbage)}};
    if (!refused(ID3D12Device_CreateComputePipelineState(dev, &compute, &IID_ID3D12PipelineState, &out),
                 INVALID_ARGUMENT, &out))
        return 0x42;
    ID3D12Fence *fence;
    if (FAILED(ID3D12Device_CreateFence(dev, 7, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)) ||
        ID3D12Fence_GetCompletedValue(fence) != 7)
        return 0x43;
    return 0;
}

static DWORD WINAPI wait(void *event) { return WaitForSingleObject(event, INFINITE); }

// More buffers than Black has room for. The one that fails leaves the others and the device alone.
static UINT crowded(ID3D11Device *dev) {
    static ID3D11Buffer *all[8193];
    static const UINT vertex[4] = {1, 2, 3, 4};
    D3D11_BUFFER_DESC desc = {16, D3D11_USAGE_DEFAULT, D3D11_BIND_VERTEX_BUFFER, 0, 0, 0};
    D3D11_SUBRESOURCE_DATA initial = {vertex, 0, 0};
    UINT count = 0;
    HRESULT result = S_OK;
    while (count < 8193) {
        all[count] = JUNK;
        result = ID3D11Device_CreateBuffer(dev, &desc, &initial, &all[count]);
        if (FAILED(result))
            break;
        ++count;
    }
    if (count != 8192 || result != E_OUTOFMEMORY || all[count])
        return 0x50;
    ID3D11Buffer_Release(all[0]);
    if (FAILED(ID3D11Device_CreateBuffer(dev, &desc, &initial, &all[0])))
        return 0x51;
    for (UINT i = 0; i < 8192; ++i)
        ID3D11Buffer_Release(all[i]);
    return 0;
}

uint64_t entry(void) {
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 1;
    void *out = JUNK;
    D3D11_TEXTURE1D_DESC line = {16, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_DEFAULT,
                                 D3D11_BIND_SHADER_RESOURCE, 0, 0};
    if (!refused(ID3D11Device_CreateTexture1D(dev, &line, NULL, (ID3D11Texture1D **)&out),
                 NOT_IMPLEMENTED, &out))
        return 2;
    if (!refused(ID3D11Device_CreateGeometryShader(dev, vs, sizeof(vs), NULL,
                                                   (ID3D11GeometryShader **)&out),
                 NOT_IMPLEMENTED, &out))
        return 3;
    if (!refused(ID3D11Device_CreateDeferredContext(dev, 0, (ID3D11DeviceContext **)&out),
                 NOT_IMPLEMENTED, &out))
        return 4;
    // Damaged code, then code of another stage.
    BYTE damaged[sizeof(vs)];
    for (UINT i = 0; i < sizeof(vs); ++i)
        damaged[i] = i < 64 ? vs[i] : 0xff;
    if (!refused(ID3D11Device_CreateVertexShader(dev, damaged, sizeof(damaged), NULL,
                                                 (ID3D11VertexShader **)&out),
                 INVALID_ARGUMENT, &out))
        return 5;
    if (SUCCEEDED(ID3D11Device_CreatePixelShader(dev, vs, sizeof(vs), NULL, (ID3D11PixelShader **)&out))
        || out)
        return 6;
    // An immutable texture needs contents. The failure must not take the place of the next one.
    out = JUNK;
    D3D11_TEXTURE2D_DESC desc = {4, 4, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0},
                                 D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE, 0, 0};
    if (!refused(ID3D11Device_CreateTexture2D(dev, &desc, NULL, (ID3D11Texture2D **)&out),
                 INVALID_ARGUMENT, &out))
        return 7;
    static const UINT texels[16] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3};
    D3D11_SUBRESOURCE_DATA initial = {texels, 16, 0};
    ID3D11Texture2D *texture, *staging;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &initial, &texture)))
        return 8;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 9;
    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)texture);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
        return 10;
    for (UINT i = 0; i < 16; ++i)
        if (((const UINT *)((const BYTE *)map.pData + i / 4 * map.RowPitch))[i % 4] != texels[i])
            return 11;
    ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    UINT error = crowded(dev);
    if (error)
        return error;
    // With a second thread, the device makes buffers on a thread of its own.
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE thread = CreateThread(NULL, 0, wait, event, 0, NULL);
    if (!event || !thread)
        return 12;
    error = crowded(dev);
    SetEvent(event);
    WaitForSingleObject(thread, INFINITE);
    if (error)
        return error + 0x10;
    error = modern();
    return error ? error : 0x4ef05e00;
}
