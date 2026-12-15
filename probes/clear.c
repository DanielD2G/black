#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

enum { WIDTH = 127, HEIGHT = 65 };

uint64_t entry(void) {
    ID3D11Device *device;
    ID3D11DeviceContext *context;
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0,
                                D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
    D3D_FEATURE_LEVEL selected;
#ifdef TEST_BGRA
    const UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    const DXGI_FORMAT format = DXGI_FORMAT_B8G8R8A8_UNORM;
#else
    const UINT flags = 0;
    const DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
#endif
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, flags, levels, 4, D3D11_SDK_VERSION,
                                 &device, &selected, &context)) || selected != D3D_FEATURE_LEVEL_11_0)
        return 1;
    D3D11_TEXTURE2D_DESC desc = {
        .Width = WIDTH,
        .Height = HEIGHT,
        .MipLevels = 1,
        .ArraySize = 1,
        .Format = format,
        .SampleDesc = {1, 0},
        .Usage = D3D11_USAGE_DEFAULT,
        .BindFlags = D3D11_BIND_RENDER_TARGET,
    };
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &target)))
        return 2;
    if (FAILED(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)target, NULL, &view)))
        return 3;
#ifdef BLACK_GPU_COPY
    ID3D11Texture2D *local;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &local)))
        return 7;
#endif
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &staging)))
        return 4;

    const FLOAT colors[][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}};
    const uint32_t expected[] = {flags ? 0xffff0000 : 0xff0000ff, 0xff00ff00};
    uint32_t verified = 0;
    for (unsigned i = 0; i < 2; ++i) {
        ID3D11DeviceContext_ClearRenderTargetView(context, view, colors[i]);
#ifdef BLACK_GPU_COPY
        ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)local, (ID3D11Resource *)target);
        ID3D11DeviceContext_ClearRenderTargetView(context, view, colors[1 - i]);
#ifdef BLACK_COPY_OOB
        ID3D11DeviceContext_CopySubresourceRegion(context, (ID3D11Resource *)target, 0, 1, 0, 0,
                                                  (ID3D11Resource *)local, 0, NULL);
#else
        ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)target, (ID3D11Resource *)local);
#endif
#endif
        ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(context, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0,
                                           &map)))
            return 5;
        for (unsigned y = 0; y < HEIGHT; ++y) {
            const uint32_t *row = (const uint32_t *)((const BYTE *)map.pData + y * map.RowPitch);
            for (unsigned x = 0; x < WIDTH; ++x) {
                if (row[x] != expected[i])
                    return 6;
                ++verified;
            }
        }
        ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)staging, 0);
    }
#ifdef BLACK_GPU_COPY
    ID3D11Texture2D_Release(local);
#endif
    ID3D11Texture2D_Release(staging);
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(context);
    ID3D11Device_Release(device);
    return verified;
}
