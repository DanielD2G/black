#include "pipeline12.h"
#include <dxgi1_5.h>
#include "pad12.h"

#ifndef BLACK_FRAMES
#define BLACK_FRAMES 8
#endif
_Static_assert(BLACK_FRAMES >= 8 && BLACK_FRAMES < 65536, "frame count outside probe range");

#ifdef BLACK_LARGE_DRAW
enum { FIRST = 0, INDEX_COUNT = 38169, INDEX_START = 3,
       GEOMETRY_BYTES = 768 + (INDEX_COUNT + INDEX_START) * 2 };
#elif defined(BLACK_GRID)
enum { FIRST = 2752, GEOMETRY_BYTES = 8 << 20 };
#else
enum { FIRST = 0, GEOMETRY_BYTES = 768 };
#endif
enum { W = 130, H = 128, PITCH = 768, SLICE = PITCH * H, WIDTH = 2 * W, HEIGHT = 2 * H, COUNT = 3 };
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM};
static const DXGI_SWAP_CHAIN_DESC1 display = {
    .Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
    .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = COUNT, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
static const D3D12_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
static const D3D12_RECT clip = {0, 0, WIDTH, HEIGHT};
static const float clear[] = {1, 0, 1, 0};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
static const D3D12_DESCRIPTOR_RANGE ranges[] = {
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0},
    {D3D12_DESCRIPTOR_RANGE_TYPE_CBV, 1, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND}};
static const D3D12_ROOT_PARAMETER table = {
    .ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {2, ranges}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static UINT64 serial;

static int submit(IDXGISwapChain3 *swap) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *batch[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, batch);
    ++serial;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)))
        return 0;
    if (swap && FAILED(IDXGISwapChain3_Present(swap, 1, 0)))
        return 0;
    return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL));
}

static int reset(ID3D12PipelineState *pso) {
    return SUCCEEDED(ID3D12CommandAllocator_Reset(pool)) && SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, pool, pso));
}

static HRESULT upload_buffer(UINT bytes, ID3D12Resource **buffer) {
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC storage = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &storage, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                 NULL, &IID_ID3D12Resource, (void **)buffer);
}

static int upload_textures(ID3D12Resource *staging, ID3D12Resource **src, int refresh) {
    const UINT count = refresh ? 1 : 2;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(staging, 0, NULL, &mapped)))
        return 0;
    for (UINT i = 0; i < count; ++i) {
        for (UINT y = 0; y < H; ++y) {
            UINT *row = (UINT *)((BYTE *)mapped + 512 + i * SLICE + y * PITCH);
            UINT color = 0xff000000 | (i ? 0xff0000 : refresh ? 128 : 0);
            if (y >= H / 2)
                color |= i ? 255 : 0xff0000;
            for (UINT x = 0; x < W; ++x)
                row[x] = color | (x >= W / 2 ? 0xff00 : 0);
            for (UINT x = W; x < PITCH / 4; ++x)
                row[x] = 0x13579bdf;
        }
    }
    ID3D12Resource_Unmap(staging, 0, NULL);
    for (UINT i = 0; i < count; ++i) {
        if (refresh)
            transition(list, src[i], D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = staging,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {512 + i * SLICE, {formats[i], W, H, 1, PITCH}}};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = src[i]};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        transition(list, src[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    return submit(NULL);
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    IDXGISwapChain3 *swap;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)))
        return 2;
    IDXGISwapChain1_Release(base);
    ID3D12Resource *targets[COUNT], *src[2], *geometry_cb, *staging;
    ID3D12DescriptorHeap *views, *bindings;
    D3D12_DESCRIPTOR_HEAP_DESC rt = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = COUNT};
    D3D12_DESCRIPTOR_HEAP_DESC visible = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 8, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &rt, &IID_ID3D12DescriptorHeap, (void **)&views)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &visible, &IID_ID3D12DescriptorHeap, (void **)&bindings)))
        return 3;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[COUNT];
    for (UINT i = 0; i < COUNT; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&targets[i])))
            return 4;
        rtv[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
        rtv[i].ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, rt.Type);
        ID3D12Device_CreateRenderTargetView(dev, targets[i], NULL, rtv[i]);
    }
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 5;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){sample12_ps, sizeof(sample12_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 6;
    void *mapped;
    if (FAILED(upload_buffer(GEOMETRY_BYTES, &geometry_cb)) || FAILED(upload_buffer(512 + SLICE * 2, &staging)) ||
        FAILED(ID3D12Resource_Map(geometry_cb, 0, NULL, &mapped)))
        return 7;
    const UINT start = FIRST * sizeof(quad[0]);
    for (UINT i = 0; i < sizeof(quad); ++i)
        ((BYTE *)mapped)[start + i] = ((const BYTE *)quad)[i];
    *(float *)((BYTE *)mapped + 256) = 1;
    *(float *)((BYTE *)mapped + 512) = 0.25f;
#ifdef BLACK_LARGE_DRAW
    uint16_t *indices = (uint16_t *)((BYTE *)mapped + 768);
    for (UINT i = 0; i < INDEX_COUNT + INDEX_START - 6; ++i)
        indices[i] = 1;
    for (UINT i = 0; i < 6; ++i)
        indices[INDEX_START + INDEX_COUNT - 6 + i] = i + 1;
    D3D12_INDEX_BUFFER_VIEW ib = {ID3D12Resource_GetGPUVirtualAddress(geometry_cb) + 768,
                                  GEOMETRY_BYTES - 768, DXGI_FORMAT_R16_UINT};
#endif
    ID3D12Resource_Unmap(geometry_cb, 0, NULL);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(geometry_cb), start + sizeof(quad), sizeof(quad[0])};
    D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}};
    for (UINT i = 0; i < 2; ++i) {
        texture.Format = i ? DXGI_FORMAT_B8G8R8A8_TYPELESS : formats[0];
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &texture, D3D12_RESOURCE_STATE_COPY_DEST,
                                                        NULL, &IID_ID3D12Resource, (void **)&src[i])))
            return 8;
    }
    const UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, visible.Type);
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(bindings);
    D3D12_GPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(bindings);
    for (UINT i = 0; i < 4; ++i) {
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = formats[i & 1],
            .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
        ID3D12Device_CreateShaderResourceView(dev, src[i & 1], &srv, slot);
        slot.ptr += stride;
        D3D12_CONSTANT_BUFFER_VIEW_DESC cb = {vb.BufferLocation + (i >= 2 ? 512 : 256), 256};
        ID3D12Device_CreateConstantBufferView(dev, &cb, slot);
        slot.ptr += stride;
    }
    if (!upload_textures(staging, src, 0))
        return 9;
    UINT events = 0;
    for (UINT frame = 0; frame < BLACK_FRAMES; ++frame) {
        if (frame == 4 && (!reset(NULL) || !upload_textures(staging, src, 1)))
            return 10;
        UINT n = IDXGISwapChain3_GetCurrentBackBufferIndex(swap);
        if (n != frame % COUNT || !reset(pso))
            return 11;
        if (!read_pad(&events))
            return 12;
        D3D12_GPU_DESCRIPTOR_HANDLE gpu_table = first;
        gpu_table.ptr += (frame & 3) * 2 * stride;
        transition(list, targets[n], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &bindings);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, gpu_table);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv[n], FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[n], clear, 0, NULL);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
#ifdef BLACK_GRID
        for (UINT y = 0; y < HEIGHT; y += 8) {
            for (UINT x = 0; x < WIDTH; x += 10) {
                D3D12_RECT tile = {x, y, x + 10, y + 8};
                const UINT side = (x / 10 + y / 8) & 1;
                gpu_table.ptr = first.ptr + ((frame & 3) ^ side) * 2 * stride;
                ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, gpu_table);
                ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &tile);
                ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, FIRST, 0);
            }
        }
#elif defined(BLACK_LARGE_DRAW)
        ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, INDEX_COUNT, 1, INDEX_START, -1, 0);
#else
        ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, FIRST, 0);
#endif
        transition(list, targets[n], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
        if (!submit(swap))
            return 13;
    }
    UINT frames;
    if (FAILED(IDXGISwapChain3_GetLastPresentCount(swap, &frames)) || frames != BLACK_FRAMES ||
        ID3D12Fence_GetCompletedValue(fence) != serial)
        return 14;
    ID3D12Resource_Release(geometry_cb);
    ID3D12Resource_Release(staging);
    ID3D12Resource_Release(src[0]);
    ID3D12Resource_Release(src[1]);
    for (UINT i = 0; i < COUNT; ++i)
        ID3D12Resource_Release(targets[i]);
    ID3D12DescriptorHeap_Release(views);
    ID3D12DescriptorHeap_Release(bindings);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Fence_Release(fence);
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
    IDXGISwapChain3_Release(swap);
    IDXGIFactory2_Release(factory);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0xd1300000u | (events << 16) | frames;
}
