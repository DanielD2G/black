#include "pipeline12.h"
#include <dxgi1_4.h>

#ifndef BLACK_RTV_REPEATS
#define BLACK_RTV_REPEATS 1
#endif
enum { W = 128, H = 96, PITCH = 768, SLICE = PITCH * 112 };
static const float clear[][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}, {0, 0, 1, 1}};
static const DXGI_FORMAT format[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM,
                                     DXGI_FORMAT_R8G8B8A8_UNORM};
static const DXGI_SWAP_CHAIN_DESC1 display = {.Width = W,
                                              .Height = H,
                                              .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                              .SampleDesc = {1, 0},
                                              .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
                                              .BufferCount = 2,
                                              .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
static const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                                 .NumDescriptors = 3};
static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
static const D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_READBACK};
static const D3D12_HEAP_PROPERTIES writer = {.Type = D3D12_HEAP_TYPE_UPLOAD};
static const D3D12_RENDER_TARGET_VIEW_DESC bgra = {.Format = DXGI_FORMAT_B8G8R8A8_UNORM,
                                                   .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};

static int width(int i) {
    return i == 1 ? 160 : W;
}
static int height(int i) {
    return i == 1 ? 112 : H;
}

static int verify(const BYTE *pixels, int i, int frame) {
    int background = (i + frame) % 3;
    for (int y = 0; y < height(i); ++y) {
        int bottom = 4 * (2 * (y - (height(i) - H) / 2) - 23);
        for (int x = 0; x < width(i); ++x) {
            int right = 3 * (2 * (x - (width(i) - W) / 2 - frame * 8) - 31) - bottom / 2;
            int left = 576 - right - bottom;
            const BYTE *p = pixels + SLICE * i + y * PITCH + x * 4;
            int r = p[i == 1 ? 2 : 0], b = p[i == 1 ? 0 : 2];
            if (p[3] != 255)
                return 0;
            if (bottom < 0 || right < 0 || left < 0) {
                if (r != (background == 0) * 255 || p[1] != (background == 1) * 255 ||
                    b != (background == 2) * 255)
                    return 0;
            } else {
                int red = r - (left * 255 + 288) / 576;
                int green = p[1] - (right * 255 + 288) / 576;
                int blue = b - (bottom * 255 + 288) / 576;
                if (red < -1 || red > 1 || green < -1 || green > 1 || blue < -1 || blue > 1)
                    return 0;
            }
        }
    }
    return 1;
}

uint64_t entry(void) {
    ID3D12Device *d;
    ID3D12CommandQueue *q;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *f;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12DescriptorHeap *heap;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&d)) ||
        FAILED(ID3D12Device_CreateCommandQueue(d, &direct, &IID_ID3D12CommandQueue, (void **)&q)) ||
        FAILED(
            ID3D12Device_CreateCommandAllocator(d, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(d, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(d, 0, 0, &IID_ID3D12Fence, (void **)&f)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)q, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(
            ID3D12Device_CreateDescriptorHeap(d, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 1;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(d, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    ID3D12PipelineState *pso[2];
    ID3D12Resource *color[3], *upload, *read;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[3];
    rtv[0] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(d, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    for (int i = 0; i < 2; ++i) {
        desc.RTVFormats[0] = format[i];
        D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                                   .Width = width(i),
                                   .Height = height(i),
                                   .DepthOrArraySize = 1,
                                   .MipLevels = 1,
                                   .Format = i ? DXGI_FORMAT_B8G8R8A8_TYPELESS : format[i],
                                   .SampleDesc = {1, 0},
                                   .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        UINT state = D3D12_RESOURCE_STATE_RENDER_TARGET;
#ifdef BLACK_RTV_STATE
        state = D3D12_RESOURCE_STATE_COPY_SOURCE;
#endif
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(d, &desc, &IID_ID3D12PipelineState,
                                                            (void **)&pso[i])) ||
            FAILED(ID3D12Device_CreateCommittedResource(d, &gpu, 0, &tex, state, NULL,
                                                        &IID_ID3D12Resource, (void **)&color[i])))
            return 3 + i;
        rtv[i + 1].ptr = rtv[i].ptr + stride;
        ID3D12Device_CreateRenderTargetView(d, color[i], i ? &bgra : NULL, rtv[i]);
    }
    if (FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&color[2])))
        return 5;
    ID3D12Device_CreateRenderTargetView(d, color[2], NULL, rtv[2]);
    D3D12_RESOURCE_DESC buf = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
                               .Width = 3 * SLICE,
                               .Height = 1,
                               .DepthOrArraySize = 1,
                               .MipLevels = 1,
                               .SampleDesc = {1, 0},
                               .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommittedResource(d, &host, 0, &buf, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 6;
    buf.Width = sizeof(geometry);
    void *data;
    if (FAILED(ID3D12Device_CreateCommittedResource(d, &writer, 0, &buf,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &data)))
        return 7;
    *(Geometry *)data = geometry;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_GPU_VIRTUAL_ADDRESS addr = ID3D12Resource_GetGPUVirtualAddress(upload);
    D3D12_VERTEX_BUFFER_VIEW vb = {addr, sizeof(geometry.vertex), sizeof(geometry.vertex[0])};
    D3D12_INDEX_BUFFER_VIEW ib = {addr + offsetof(Geometry, index), sizeof(geometry.index),
                                  DXGI_FORMAT_R16_UINT};
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
    unsigned checked = 0;
    for (int frame = 0; frame < 2; ++frame) {
        int count = 2 + frame;
        if (frame) {
            if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
                return 8;
            for (int i = 0; i < count; ++i)
                transition(list, color[i],
                           i == 2 ? D3D12_RESOURCE_STATE_PRESENT : D3D12_RESOURCE_STATE_COPY_SOURCE,
                           D3D12_RESOURCE_STATE_RENDER_TARGET);
        }
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
        for (int pass = 0; pass < 2 * BLACK_RTV_REPEATS; ++pass) {
            int part = pass & 1;
            for (int j = 0; j < count; ++j) {
                int i = part ? count - j - 1 : j;
                if (frame && i)
                    i = count - i;
                int mid = width(i) / 2;
                D3D12_RECT clip = {part ? mid : 0, 0, part ? width(i) : mid, height(i)};
                D3D12_VIEWPORT vp = {(width(i) - W) / 2 + frame * 8, (height(i) - H) / 2, W, H, 0, 1};
                ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
                ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
#if !defined(BLACK_RTV_STATE) && !defined(BLACK_RTV_STALE)
                if (!part)
                    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[i],
                                                                    clear[(i + frame) % 3], 0, NULL);
#endif
                ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv[i], 0, NULL);
                // OMSetRenderTargets consumes the descriptor during recording.
                if (!i && !pass)
                    ID3D12Device_CreateRenderTargetView(d, color[1], &bgra, rtv[0]);
#ifdef BLACK_RTV_FORMAT
                ID3D12GraphicsCommandList_SetPipelineState(list, pso[1]);
#else
                ID3D12GraphicsCommandList_SetPipelineState(list, pso[i == 1]);
#endif
                if (part)
                    ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 3, 1, 1, -1, 0);
                else
                    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
                if (!i && !pass)
                    ID3D12Device_CreateRenderTargetView(d, color[0], NULL, rtv[0]);
            }
        }
        for (int i = 0; i < count; ++i) {
            transition(list, color[i], D3D12_RESOURCE_STATE_RENDER_TARGET,
                       D3D12_RESOURCE_STATE_COPY_SOURCE);
            D3D12_TEXTURE_COPY_LOCATION src = {.pResource = color[i],
                                               .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
            D3D12_TEXTURE_COPY_LOCATION dst = {
                .pResource = read,
                .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {i * SLICE, {format[i], width(i), height(i), 1, PITCH}}};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        }
        if (frame)
            transition(list, color[2], D3D12_RESOURCE_STATE_COPY_SOURCE,
                       D3D12_RESOURCE_STATE_PRESENT);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 9;
#ifdef BLACK_RTV_STALE
        if (!frame)
            ID3D12Resource_Release(color[0]);
#endif
        ID3D12CommandQueue_ExecuteCommandLists(q, 1, cmd);
        if (frame && ID3D12Resource_Release(color[1]) != 0)
            return 17;
        if (FAILED(ID3D12CommandQueue_Signal(q, f, frame + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(f, frame + 1, NULL)) ||
            (frame && FAILED(IDXGISwapChain1_Present(swap, 1, 0))) ||
            FAILED(ID3D12Resource_Map(read, 0, NULL, &data)))
            return 10;
        for (int i = 0; i < count; ++i) {
            if (!verify(data, i, frame))
                return 11 + i + frame * 3;
            checked += width(i) * height(i);
        }
        ID3D12Resource_Unmap(read, 0, NULL);
    }
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
#ifndef BLACK_RTV_STALE
    ID3D12Resource_Release(color[0]);
#endif
    ID3D12Resource_Release(color[2]);
    ID3D12PipelineState_Release(pso[0]);
    ID3D12PipelineState_Release(pso[1]);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Fence_Release(f);
    ID3D12CommandQueue_Release(q);
    ID3D12Device_Release(d);
    return checked;
}
