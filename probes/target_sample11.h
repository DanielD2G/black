static int sample_back_buffer(ID3D11Device *dev, ID3D11DeviceContext *ctx, ID3D11Resource *back,
                              ID3D11RenderTargetView *rt) {
    ID3D11ComputeShader *shader;
    ID3D11SamplerState *sampler;
    ID3D11Texture2D *output, *staging;
    ID3D11UnorderedAccessView *uav;
    ID3D11Buffer *cb;
    D3D11_SAMPLER_DESC filter = {.AddressU = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP,
                                 .ComparisonFunc = D3D11_COMPARISON_NEVER,
                                 .MaxAnisotropy = 1, .MaxLOD = D3D11_FLOAT32_MAX};
    D3D11_TEXTURE2D_DESC desc = {8, 8, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0},
                                D3D11_USAGE_DEFAULT, D3D11_BIND_UNORDERED_ACCESS, 0, 0};
    D3D11_BUFFER_DESC buf = {.ByteWidth = 16, .Usage = D3D11_USAGE_IMMUTABLE,
                             .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const float uv[] = {0.125f, 0.125f, 0.0625f, 0.0625f};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = uv};
    if (FAILED(ID3D11Device_CreateComputeShader(dev, filter_cs, sizeof(filter_cs), NULL, &shader)) ||
        FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)) ||
        FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &output)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, (ID3D11Resource *)output, NULL, &uav)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &buf, &data, &cb)))
        return 41;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &staging)))
        return 42;
    ID3D11DeviceContext_CSSetShader(ctx, shader, NULL, 0);
    ID3D11DeviceContext_CSSetSamplers(ctx, 0, 1, &sampler);
    ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &cb);
    for (UINT srgb = 0; srgb < 2; srgb++) {
        D3D11_SHADER_RESOURCE_VIEW_DESC view = {
            .Format = srgb ? DXGI_FORMAT_R8G8B8A8_UNORM_SRGB : DXGI_FORMAT_R8G8B8A8_UNORM,
            .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D, .Texture2D = {0, 1}};
        ID3D11ShaderResourceView *srv;
        if (FAILED(ID3D11Device_CreateShaderResourceView(dev, back, &view, &srv)))
            return 43;
        ID3D11Resource *parent;
        ID3D11ShaderResourceView_GetResource(srv, &parent);
        if (parent != back)
            return 44;
        ID3D11Resource_Release(parent);
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &srv);
        ID3D11ShaderResourceView_Release(srv);
        for (UINT i = 0; i < 2; i++) {
            float color[] = {0.5f, i, 1, 1};
            ID3D11DeviceContext_ClearRenderTargetView(ctx, rt, color);
            ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &uav, NULL);
            ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
            ID3D11DeviceContext_Dispatch(ctx, 1, 1, 1);
            ID3D11UnorderedAccessView *none = NULL;
            ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 1, &none, NULL);
            ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)output);
            D3D11_MAPPED_SUBRESOURCE map;
            if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
                return 45;
            for (UINT y = 0; y < 8; y++) {
                const BYTE *p = (const BYTE *)map.pData + y * map.RowPitch;
                for (UINT x = 0; x < 8; x++, p += 4) {
                    int red = srgb ? 55 : 128;
                    if (p[0] != 255 || p[1] != i * 255 || p[2] < red - 1 || p[2] > red + 1 || p[3] != 255)
                        return 46 + 2 * srgb + i;
                }
            }
            ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
        }
    }
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11UnorderedAccessView_Release(uav);
    ID3D11Texture2D_Release(output);
    ID3D11Texture2D_Release(staging);
    ID3D11SamplerState_Release(sampler);
    ID3D11Buffer_Release(cb);
    ID3D11ComputeShader_Release(shader);
    return 0;
}
