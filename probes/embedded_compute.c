#define COBJMACROS
#ifdef BLACK_PRESENT
#define INITGUID
#include <dxgi1_3.h>
#endif
#include <d3d11.h>
#include <stdint.h>
#ifdef BLACK_PRESENT
#include "compute_display11.h"
#endif

typedef struct { UINT w, h, d; } Extent;

static struct {
    uint64_t offset;
    UINT size, dim;
    Extent base;
    UINT batch, levels;
    WCHAR path[512];
} job;

static BYTE code[1 << 20], source[33 * 33 * 33 * 4];
#ifndef BLACK_PRESENT
static BYTE expected[16 * 16 * 16 * 4];
#endif

static int read_exact(HANDLE h, void *dst, DWORD size) {
    DWORD count;
    return ReadFile(h, dst, size, &count, NULL) && count == size;
}

static int read_program(HANDLE file) {
    if (!read_exact(file, &job, sizeof(job)) || !job.batch || job.batch > 256 ||
        !job.levels || job.levels > 4 || job.path[511] || job.size > sizeof(code) ||
        (job.dim != 2 && job.dim != 3) || !job.base.w || !job.base.h ||
        job.base.w > (job.dim == 2 ? 32u : 16u) || job.base.h > 16 ||
        (job.base.w | job.base.h) % 8 ||
        (job.dim == 2 ? job.base.d != 1 : (!job.base.d || job.base.d > 16 || job.base.d % 8)))
        return 0;
#ifdef BLACK_PRESENT
    if (job.dim != 2 || job.base.w != TILE_W || job.base.h != TILE_H)
        return 0;
#endif
    HANDLE dll = CreateFileW(job.path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (dll == INVALID_HANDLE_VALUE)
        return 0;
    LARGE_INTEGER pos = {.QuadPart = job.offset};
    int ok = SetFilePointerEx(dll, pos, NULL, FILE_BEGIN) && read_exact(dll, code, job.size);
    CloseHandle(dll);
    return ok;
}

static Extent mip(UINT i) {
    return (Extent){job.base.w >> i, job.base.h >> i, job.dim == 3 ? job.base.d >> i : 1};
}

static ID3D11Resource *texture(ID3D11Device *dev, Extent s, UINT flags, const BYTE *pixels) {
    D3D11_SUBRESOURCE_DATA init = {
        .pSysMem = pixels, .SysMemPitch = s.w * 4, .SysMemSlicePitch = s.w * s.h * 4};
    if (job.dim == 3) {
        ID3D11Texture3D *tex;
        D3D11_TEXTURE3D_DESC desc = {
            .Width = s.w, .Height = s.h, .Depth = s.d, .MipLevels = 1,
            .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .BindFlags = flags,
            .Usage = flags ? D3D11_USAGE_DEFAULT : D3D11_USAGE_STAGING,
            .CPUAccessFlags = flags ? 0 : D3D11_CPU_ACCESS_READ};
        if (FAILED(ID3D11Device_CreateTexture3D(dev, &desc, pixels ? &init : NULL, &tex)))
            return NULL;
        return (ID3D11Resource *)tex;
    }
    ID3D11Texture2D *tex;
    D3D11_TEXTURE2D_DESC desc = {
        .Width = s.w, .Height = s.h, .ArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .BindFlags = flags,
        .Usage = flags ? D3D11_USAGE_DEFAULT : D3D11_USAGE_STAGING,
        .CPUAccessFlags = flags ? 0 : D3D11_CPU_ACCESS_READ};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, pixels ? &init : NULL, &tex)))
        return NULL;
    return (ID3D11Resource *)tex;
}

#ifndef BLACK_PRESENT
static uint64_t compare(const D3D11_MAPPED_SUBRESOURCE *data, UINT mask, UINT level, Extent s) {
    if (!data->pData || data->RowPitch < s.w * 4 ||
        (s.d > 1 && data->DepthPitch < data->RowPitch * s.h))
        return 12;
    UINT i = 0;
    for (UINT z = 0; z < s.d; ++z) {
        for (UINT y = 0; y < s.h; ++y) {
            const BYTE *row = (const BYTE *)data->pData + data->DepthPitch * z + data->RowPitch * y;
            for (UINT k = 0; k < 4 * s.w; ++k, ++i) {
                UINT want = level < job.levels ? expected[i] : 0;
                int delta = (int)row[k] - (int)want;
                if (level < job.levels ? (delta < -1 || delta > 1) : delta != 0)
                    return (0xeeull << 56) | ((uint64_t)mask << 48) | ((uint64_t)level << 40) |
                           ((uint64_t)i << 16) | (want << 8) | row[k];
            }
        }
    }
    return 0;
}
#endif

uint64_t entry(void) {
    HANDLE file = CreateFileW(L"compute.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE || !read_program(file))
        return 1;
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)))
        return 2;
    ID3D11ComputeShader *cs;
    if (FAILED(ID3D11Device_CreateComputeShader(dev, code, job.size, NULL, &cs)))
        return 3;
    ID3D11SamplerState *sampler;
    D3D11_SAMPLER_DESC filter = {.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP,
        .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP, .ComparisonFunc = D3D11_COMPARISON_NEVER, .MaxLOD = 16};
    if (FAILED(ID3D11Device_CreateSamplerState(dev, &filter, &sampler)))
        return 4;
    ID3D11Resource *target[4];
    ID3D11UnorderedAccessView *uav[4];
    UINT bind = D3D11_BIND_UNORDERED_ACCESS;
#ifdef BLACK_PRESENT
    bind |= D3D11_BIND_SHADER_RESOURCE;
    LARGE_INTEGER reference_bytes = {0};
#else
    ID3D11Resource *stage[4];
#endif
    for (UINT level = 0; level < 4; ++level) {
        Extent s = mip(level);
        target[level] = texture(dev, s, bind, NULL);
#ifdef BLACK_PRESENT
        reference_bytes.QuadPart += s.w * s.h * 4;
#else
        stage[level] = texture(dev, s, 0, NULL);
        if (!stage[level])
            return 5;
#endif
        if (!target[level] ||
            FAILED(ID3D11Device_CreateUnorderedAccessView(dev, target[level], NULL, &uav[level])))
            return 5;
    }
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11DeviceContext_CSSetSamplers(ctx, 0, 1, &sampler);
#ifdef BLACK_PRESENT
    if (!open_display(dev, ctx, target))
        return 13;
#else
    LARGE_INTEGER freq, begin, end;
    if (!QueryPerformanceFrequency(&freq) || !freq.QuadPart)
        return 6;
    uint64_t ticks = 0, verified = 0;
#endif
    Extent out = job.base;
    for (UINT mask = 0; mask < (1u << job.dim); ++mask) {
        Extent in = {out.w * 2 + (mask & 1), out.h * 2 + ((mask >> 1) & 1),
                     job.dim == 3 ? out.d * 2 + (mask >> 2) : 1};
        if (!read_exact(file, source, in.w * in.h * in.d * 4))
            return 7;
        ID3D11Resource *src = texture(dev, in, D3D11_BIND_SHADER_RESOURCE, source);
        ID3D11ShaderResourceView *srv;
        if (!src || FAILED(ID3D11Device_CreateShaderResourceView(dev, src, NULL, &srv)))
            return 8;
        struct {
            float texel_size[3];
            UINT src_mip, levels, parity, pad[2];
        } params = {{1.0f / out.w, 1.0f / out.h, 1.0f / out.d}, 0, job.levels, mask, {0}};
        D3D11_BUFFER_DESC desc = {.ByteWidth = sizeof(params), .Usage = D3D11_USAGE_IMMUTABLE,
                                  .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
        D3D11_SUBRESOURCE_DATA init = {.pSysMem = &params};
        ID3D11Buffer *cb;
        if (FAILED(ID3D11Device_CreateBuffer(dev, &desc, &init, &cb)))
            return 9;
        ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &cb);
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &srv);
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 4, uav, NULL);
        UINT groups_z = job.dim == 3 ? out.d / 8 : 1;
#ifndef BLACK_PRESENT
        if (!mask && job.batch > 1) {
            D3D11_MAPPED_SUBRESOURCE warm;
            ID3D11DeviceContext_Dispatch(ctx, out.w / 8, out.h / 8, groups_z);
            ID3D11DeviceContext_CopyResource(ctx, stage[0], target[0]);
            if (FAILED(ID3D11DeviceContext_Map(ctx, stage[0], 0, D3D11_MAP_READ, 0, &warm)))
                return 12;
            ID3D11DeviceContext_Unmap(ctx, stage[0], 0);
        }
        QueryPerformanceCounter(&begin);
#endif
        for (UINT iteration = 0; iteration < job.batch; ++iteration)
            ID3D11DeviceContext_Dispatch(ctx, out.w / 8, out.h / 8, groups_z);
        ID3D11UnorderedAccessView *empty[4] = {NULL};
        ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 4, empty, NULL);
#ifdef BLACK_PRESENT
        if (!present_mips(ctx))
            return 14;
        if (!SetFilePointerEx(file, reference_bytes, NULL, FILE_CURRENT))
            return 11;
#else
        for (UINT level = 0; level < 4; ++level)
            ID3D11DeviceContext_CopyResource(ctx, stage[level], target[level]);
        D3D11_MAPPED_SUBRESOURCE data[4];
        for (UINT level = 0; level < 4; ++level) {
            if (FAILED(ID3D11DeviceContext_Map(ctx, stage[level], 0, D3D11_MAP_READ, 0, &data[level])))
                return 10;
        }
        QueryPerformanceCounter(&end);
        ticks += end.QuadPart - begin.QuadPart;
        for (UINT level = 0; level < 4; ++level) {
            Extent s = mip(level);
            if (!read_exact(file, expected, s.w * s.h * s.d * 4))
                return 11;
            uint64_t result = compare(&data[level], mask, level, s);
            ID3D11DeviceContext_Unmap(ctx, stage[level], 0);
            if (result)
                return result;
            verified += s.w * s.h * s.d;
        }
#endif
        ID3D11ShaderResourceView *no_srv = NULL;
        ID3D11Buffer *no_cb = NULL;
        ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &no_srv);
        ID3D11DeviceContext_CSSetConstantBuffers(ctx, 0, 1, &no_cb);
        ID3D11Buffer_Release(cb);
        ID3D11ShaderResourceView_Release(srv);
        ID3D11Resource_Release(src);
    }
    ID3D11SamplerState *no_sampler = NULL;
    ID3D11DeviceContext_CSSetSamplers(ctx, 0, 1, &no_sampler);
    ID3D11DeviceContext_CSSetShader(ctx, NULL, NULL, 0);
#ifdef BLACK_PRESENT
    if (!close_display(ctx))
        return 15;
#endif
    for (UINT level = 0; level < 4; ++level) {
        ID3D11UnorderedAccessView_Release(uav[level]);
#ifndef BLACK_PRESENT
        ID3D11Resource_Release(stage[level]);
#endif
        ID3D11Resource_Release(target[level]);
    }
    ID3D11SamplerState_Release(sampler);
    ID3D11ComputeShader_Release(cs);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev);
    CloseHandle(file);
#ifdef BLACK_PRESENT
    return 0xbb110004;
#else
    return (0xbbull << 56) | (verified << 32) | (UINT)(ticks * 1000000 / freq.QuadPart);
#endif
}
