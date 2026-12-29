#include "pipeline12.h"
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

#ifdef BLACK_WIDE
#define BLACK_MIXED
enum { MAX_TEXEL = 16 };
#else
enum { MAX_TEXEL = 8 };
#endif
enum { SIDE = 64, COUNT = 4, PITCH = SIDE * MAX_TEXEL, BYTES = SIDE * PITCH };
static const float vertices[][8] = {
    {-1, 1, 0.5f, 1}, {3, 1, 0.5f, 1}, {-1, -3, 0.5f, 1},
};
#ifdef BLACK_WIDE
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16_UNORM,
                                      DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R16G16_UNORM};
static const UINT sizes[] = {4, 4, 16, 4};
static const UINT expected[] = {0x3f800000, 0xffff0000, 0, 0xffff};
#elif defined(BLACK_MIXED)
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_UNORM,
                                      DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R8G8_UNORM};
static const UINT sizes[] = {4, 8, 4, 2};
static const UINT expected[] = {0x3ff, 0xffff0000, 0x3ff00000, 0xff};
#else
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
                                      DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM};
static const UINT sizes[] = {4, 4, 4, 4};
#ifdef BLACK_BLEND
static const UINT expected[] = {0xff0000ff, 0xffff00ff, 0xffff0000, 0x00ffffff};
#else
static const UINT expected[] = {0x000000ff, 0x0000ff00, 0x00ff0000, 0xff0000ff};
#endif
#endif

static HRESULT resource(ID3D12Device *dev, D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info,
                        D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                              &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                   (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    ID3D12Resource *color[COUNT], *depth, *upload, *readback;
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE,
        .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
#ifndef BLACK_MIXED
    texture.Flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
#endif
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = SIDE, .Height = SIDE, .Format = texture.Format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)))
        return 92;
#endif

    ID3D12DescriptorHeap *rt_heap, *ds_heap;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = COUNT + 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&rt_heap)))
        return 2;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[COUNT + 1], handles[COUNT];
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
    rtv[0] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt_heap);
    for (UINT i = 0; i < COUNT; ++i) {
        texture.Format = formats[i];
        if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_RENDER_TARGET, &color[i])))
            return 3;
        ID3D12Device_CreateRenderTargetView(dev, color[i], NULL, rtv[i]);
#ifdef BLACK_MIXED
        handles[i] = rtv[i];
#else
        handles[COUNT - 1 - i] = rtv[i];
#endif
        rtv[i + 1].ptr = rtv[i].ptr + stride;
    }
#ifdef BLACK_REMOTE_BLIT
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, rtv[COUNT]);
#endif
    heap.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV;
    heap.NumDescriptors = 1;
    texture.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
#ifdef BLACK_MIXED
    texture.Format = DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
#else
    texture.Format = DXGI_FORMAT_D32_FLOAT;
#endif
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&ds_heap)))
        return 4;
    D3D12_CPU_DESCRIPTOR_HANDLE dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(ds_heap);
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = texture.Format, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv);
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *less;
    D3D12_ROOT_SIGNATURE_DESC signature = root_desc;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 8;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;

    desc.PS = (D3D12_SHADER_BYTECODE){mrt12_ps, sizeof(mrt12_ps)};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.DSVFormat = texture.Format;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    desc.NumRenderTargets = COUNT;
    desc.BlendState.IndependentBlendEnable = TRUE;
    const BYTE masks[] = {1, 2, 4, 9};
    for (UINT i = 0; i < COUNT; ++i) {
        desc.RTVFormats[i] = formats[i];
        desc.BlendState.RenderTarget[i] = desc.BlendState.RenderTarget[0];
        desc.BlendState.RenderTarget[i].RenderTargetWriteMask = masks[i];
    }
#ifdef BLACK_BLEND
    D3D12_RENDER_TARGET_BLEND_DESC *blend = desc.BlendState.RenderTarget;
    for (UINT i = 0; i < COUNT; ++i) {
        blend[i].BlendEnable = TRUE;
        blend[i].RenderTargetWriteMask = i == 1 ? 2 : 15;
        blend[i].DestBlend = D3D12_BLEND_ONE;
    }
    blend[0].SrcBlend = D3D12_BLEND_SRC_ALPHA;
    blend[0].DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
    blend[1].BlendOp = D3D12_BLEND_OP_REV_SUBTRACT;
    blend[2].BlendOp = D3D12_BLEND_OP_MIN;
    blend[3].BlendOp = D3D12_BLEND_OP_MAX;
    blend[3].DestBlendAlpha = D3D12_BLEND_ONE;
    blend[3].BlendOpAlpha = D3D12_BLEND_OP_SUBTRACT;
#endif
#ifdef BLACK_CACHE
    static ID3D12PipelineState *programs[BLACK_CACHE - 1];
    for (UINT i = 0; i < BLACK_CACHE - 1; ++i) {
        for (UINT j = 0; j < COUNT; ++j)
            desc.BlendState.RenderTarget[j].RenderTargetWriteMask = (i >> (4 * j)) & 15;
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                            (void **)&programs[i])) || !programs[i])
            return 0xe0000000u | (i + 1);
    }
    for (UINT i = 0; i < COUNT; ++i)
        desc.BlendState.RenderTarget[i].RenderTargetWriteMask = masks[i];
#endif
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&less)))
        return 9;
#ifdef BLACK_CACHE
    ID3D12PipelineState *same;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&same)) || !same)
        return 40;
    ID3D12PipelineState_Release(same);
#if BLACK_CACHE == 4096
    desc.BlendState.RenderTarget[3].RenderTargetWriteMask = 15;
    same = less;
    if (ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                 (void **)&same) != E_OUTOFMEMORY || same)
        return 41;
#endif
    for (UINT i = 0; i < BLACK_CACHE - 1; ++i)
        ID3D12PipelineState_Release(programs[i]);
#endif
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)))
        return 11;
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 12;
    for (UINT i = 0; i < sizeof(vertices); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)vertices)[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices),
                                   sizeof(vertices[0])};
    buffer.Width = BYTES * COUNT;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &readback)))
        return 13;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, allocator, less,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 14;
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};

#ifdef BLACK_BLEND
    const FLOAT clear[4] = {1, 1, 1, 1};
#else
    const FLOAT clear[4] = {0};
#endif
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    for (UINT i = 0; i < COUNT; ++i)
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[i], clear, 0, NULL);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);

    for (UINT i = 0; i < 2; ++i) {
        LONG x = i * SIDE / 2;
        D3D12_RECT rect = {x, 0, x + SIDE / 2, SIDE};
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, COUNT, i ? handles : rtv, !i, &dsv);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    }
#ifdef BLACK_REMOTE_BLIT
    transition(list, back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[COUNT], clear, 0, NULL);
    transition(list, back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
#endif
    for (UINT i = 0; i < COUNT; ++i) {
        transition(list, color[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = color[i], .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {BYTES * i, {formats[i], SIDE, SIDE, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 15;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 93;
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) || ID3D12Fence_GetCompletedValue(fence) != 1)
        return 16;

    const D3D12_RANGE range = {0, COUNT * BYTES};
    if (FAILED(ID3D12Resource_Map(readback, 0, &range, &mapped)))
        return 17;
    for (UINT i = 0; i < COUNT; ++i) {
        for (UINT j = 0; j < SIDE * SIDE; ++j) {
            const BYTE *p = (const BYTE *)mapped + i * BYTES + j / SIDE * PITCH + j % SIDE * sizes[i];
            UINT slot = i;
#ifndef BLACK_MIXED
            if (j % SIDE >= SIDE / 2)
                slot = COUNT - 1 - i;
#endif
            for (UINT k = 0; k < sizes[i]; ++k) {
                UINT word = k < 4 ? expected[slot] : 0;
#ifdef BLACK_WIDE
                if (k >= 8 && k < 12)
                    word = 0x3f800000;
#endif
                if (p[k] != (BYTE)(word >> ((k & 3) * 8)))
                    return (0xeeull << 56) | ((uint64_t)i << 48) | ((uint64_t)j << 32) | (k << 8) | p[k];
            }
        }
        ID3D12Resource_Release(color[i]);
    }
    ID3D12Resource_Unmap(readback, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(less);
    ID3D12RootSignature_Release(root);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(depth);
    ID3D12DescriptorHeap_Release(ds_heap);
    ID3D12DescriptorHeap_Release(rt_heap);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xd1240000 | (SIDE * SIDE * COUNT);
}
