#include "pipeline12.h"
#ifdef BLACK_TESSELLATION
#include "patch12.h"
#endif
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

enum { SIDE = 64, PITCH = SIDE * 4, BYTES = SIDE * PITCH };
#define CENTER(x, y) ((2 * (x) + 1) / (float)SIDE - 1), (1 - (2 * (y) + 1) / (float)SIDE)
static const float vertices[][8] = {
    {-1, 1, 0, 1, 0, 0, 1, 1}, {3, 1, 0, 1, 0, 0, 1, 1}, {-1, -3, 0, 1, 0, 0, 1, 1},
    {CENTER(8, 16), 0, 1, 1, 0, 0, 1}, {CENTER(55, 16), 0, 1, 1, 0, 0, 1},
    {CENTER(40, 24), 0, 1, 0, 1, 0, 1}, {CENTER(40, 55), 0, 1, 0, 1, 0, 1},
    {-1, 1, 0, 1, 1, 1, 0, 1}, {3, 1, 0, 1, 1, 1, 0, 1}, {-1, -3, 0, 1, 1, 1, 0, 1},
};

static int pixel(UINT x, UINT y, UINT value) {
#ifdef BLACK_TESSELLATION
    // The left edge passes through (0,0), (18,32), (24,64) at level four.
    UINT edge = y < 32 ? 18 * (2 * y + 1) : 18 * 64 + 6 * (2 * y + 1 - 64);
    return value == (y >= 60 ? 0xff00ffff : (2 * x + 1) * 32 < edge ? 0xffff0000 : 0xff0000ff);
#else
    const UINT blue = 0xffff0000, red = 0xff0000ff, green = 0xff00ff00, yellow = 0xff00ffff;
    // Rasterizers may differ on endpoint coverage. Adjacent pixels must remain blue.
    if (y == 16 && x >= 8 && x <= 55)
        return value == red || ((x == 8 || x == 55) && value == blue);
    if (x == 40 && y >= 24 && y <= 55)
        return value == green || ((y == 24 || y == 55) && value == blue);
    return value == (y >= 60 ? yellow : blue);
#endif
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *heap;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC output = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &output, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 1;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *triangles, *lines;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&triangles)))
        return 3;
#ifdef BLACK_TESSELLATION
    desc.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH;
    desc.VS = (D3D12_SHADER_BYTECODE){vertex, sizeof(vertex)};
    desc.HS = (D3D12_SHADER_BYTECODE){hull, sizeof(hull)};
    desc.DS = (D3D12_SHADER_BYTECODE){domain, sizeof(domain)};
    desc.PS = (D3D12_SHADER_BYTECODE){fragment, sizeof(fragment)};
    desc.InputLayout.NumElements = 1;
#else
    desc.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE;
#endif
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&lines)))
        return 4;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, triangles,
                                             &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 5;
    ID3D12Resource *target, *upload, *read;
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    const DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = SIDE, .Height = SIDE, .Format = format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&target)))
        return 6;
    transition(list, target, D3D12_RESOURCE_STATE_PRESENT, rt);
#else
    const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = SIDE, .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = format,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &image, rt, NULL,
                                                    &IID_ID3D12Resource, (void **)&target)))
        return 6;
#endif
    const D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD}, host = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)) || !mapped)
        return 7;
    for (UINT i = 0; i < sizeof(vertices) / sizeof(vertices[0]); ++i)
        __builtin_memcpy((BYTE *)mapped + i * sizeof(vertices[0]), vertices[i], sizeof(vertices[0]));
    ID3D12Resource_Unmap(upload, 0, NULL);
    buffer.Width = BYTES;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 8;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices), sizeof(vertices[0])};
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT full = {0, 0, SIDE, SIDE}, stripe = {0, 60, SIDE, SIDE};
    const float clear[] = {0, 0, 0, 1};
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &full);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    ID3D12GraphicsCommandList_SetPipelineState(list, lines);
#ifdef BLACK_TESSELLATION
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
#else
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_LINELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 4, 1, 3, 0);
#endif
    ID3D12GraphicsCommandList_SetPipelineState(list, triangles);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &stripe);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 7, 0);
    transition(list, target, rt, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target};
    const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {format, SIDE, SIDE, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_REMOTE_BLIT
    transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 9;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 10;
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)) || !mapped)
        return 11;
    for (UINT i = 0; i < SIDE * SIDE; ++i) {
        UINT value = ((const UINT *)mapped)[i];
        if (!pixel(i % SIDE, i / SIDE, value))
            return (0xeeull << 56) | ((uint64_t)i << 32) | value;
    }
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(lines);
    ID3D12PipelineState_Release(triangles);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(target);
#ifdef BLACK_REMOTE_BLIT
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xd12c0000u | (SIDE * SIDE);
}
