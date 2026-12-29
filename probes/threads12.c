// A frame in the way of a large engine: several threads record lists at the
// same time, constants and descriptors go through rings with two frames in
// flight, two textures share memory and each frame blends the one before.
#include "pipeline12.h"
#include <dxgi1_5.h>
#include "textured12.h"

#ifndef FRAMES
#define FRAMES 90
#endif
enum { W = 640, H = 360, COUNT = 3, THREADS = 3, DRAWS = 48, FLIGHTS = 2, T = 64,
       CB = 256, SLOTS = 2 * (THREADS * DRAWS + 8), QUAD = 6 * 24, RING = SLOTS * CB + SLOTS * QUAD };
static const D3D12_DESCRIPTOR_RANGE ranges[] = {
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0},
    {D3D12_DESCRIPTOR_RANGE_TYPE_CBV, 1, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND}};
static const D3D12_ROOT_PARAMETER table = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {2, ranges}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};

static ID3D12RootSignature *root;
static ID3D12PipelineState *pso;
static ID3D12DescriptorHeap *ring, *shelf, *outputs;
static ID3D12Resource *memory, *picture, *scene, *scratch, *history[2], *targets[COUNT];
static BYTE *mapped;
static UINT64 memory_at;
static UINT step, rtv_step, frame;
static ID3D12CommandAllocator *pools[THREADS + 1][FLIGHTS];
static ID3D12GraphicsCommandList *lists[THREADS + 1];
static HANDLE go[THREADS], done[THREADS];
static volatile LONG failed;
static IDXGIAdapter *adapter;
static IDXGISwapChain3 *swap;
static ID3D12Resource *seen;

static D3D12_CPU_DESCRIPTOR_HANDLE cpu(ID3D12DescriptorHeap *h, UINT i, UINT size) {
    D3D12_CPU_DESCRIPTOR_HANDLE v = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(h);
    v.ptr += (UINT64)i * size;
    return v;
}

// Draws a texture of the shelf into a box, through the next part of the rings.
static void draw(ID3D12GraphicsCommandList *l, UINT slot, UINT texture, float scale, float x, float y, float w, float h) {
    slot += (frame % FLIGHTS) * SLOTS;
    UINT64 cb = (UINT64)slot * CB, vb = (UINT64)SLOTS * FLIGHTS * CB + (UINT64)slot * QUAD;
    *(volatile float *)(mapped + cb) = scale;
    float left = x * 2 - 1, top = 1 - y * 2, right = (x + w) * 2 - 1, bottom = 1 - (y + h) * 2;
    const float corner[6][6] = {{left, top, 0, 1, 0, 0}, {right, top, 0, 1, 1, 0}, {right, bottom, 0, 1, 1, 1},
                                {right, bottom, 0, 1, 1, 1}, {left, bottom, 0, 1, 0, 1}, {left, top, 0, 1, 0, 0}};
    for (UINT i = 0; i < 36; ++i)
        ((volatile float *)(mapped + vb))[i] = ((const float *)corner)[i];
    ID3D12Device_CopyDescriptorsSimple(dev, 1, cpu(ring, slot * 2, step), cpu(shelf, texture, step),
                                       D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CONSTANT_BUFFER_VIEW_DESC view = {memory_at + cb, CB};
    ID3D12Device_CreateConstantBufferView(dev, &view, cpu(ring, slot * 2 + 1, step));
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(ring);
    gpu.ptr += (UINT64)slot * 2 * step;
    D3D12_VERTEX_BUFFER_VIEW v = {memory_at + vb, QUAD, 24};
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(l, 0, gpu);
    ID3D12GraphicsCommandList_IASetVertexBuffers(l, 0, 1, &v);
    ID3D12GraphicsCommandList_DrawInstanced(l, 6, 1, 0, 0);
}

static void prepare(ID3D12GraphicsCommandList *l, UINT target) {
    D3D12_VIEWPORT viewport = {0, 0, W, H, 0, 1};
    D3D12_RECT clip = {0, 0, W, H};
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = cpu(outputs, target, rtv_step);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(l, 1, &ring);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(l, root);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(l, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_RSSetViewports(l, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(l, 1, &clip);
    ID3D12GraphicsCommandList_OMSetRenderTargets(l, 1, &rtv, FALSE, NULL);
}

static int open_list(UINT i) {
    ID3D12CommandAllocator *a = pools[i][frame % FLIGHTS];
    return SUCCEEDED(ID3D12CommandAllocator_Reset(a)) && SUCCEEDED(ID3D12GraphicsCommandList_Reset(lists[i], a, pso));
}

#ifdef LOOKS
// What an engine asks in each frame, while the queue runs the one before.
static int look(void) {
    IDXGIOutput *output, *none;
    IDXGIFactory2 *parent;
    DXGI_OUTPUT_DESC d;
    BOOL full = TRUE;
    BYTE *p;
    if (FAILED(IDXGIAdapter_EnumOutputs(adapter, 0, &output)) || FAILED(IDXGIOutput_GetDesc(output, &d)) ||
        !d.AttachedToDesktop || IDXGIAdapter_EnumOutputs(adapter, 1, &none) != DXGI_ERROR_NOT_FOUND ||
        FAILED(IDXGIAdapter_GetParent(adapter, &IID_IDXGIFactory2, (void **)&parent)))
        return 0;
    IDXGIFactory2_Release(parent);
    IDXGIOutput_Release(output);
    IDXGISwapChain3_AddRef(swap);
    IDXGISwapChain3_Release(swap);
    if (FAILED(IDXGISwapChain3_GetFullscreenState(swap, &full, NULL)) || full ||
        FAILED(ID3D12Resource_Map(seen, 0, NULL, (void **)&p)))
        return 0;
    int kept = p[7] == 0;
    ID3D12Resource_Unmap(seen, 0, NULL);
    return kept;
}
#endif

static DWORD WINAPI worker(void *arg) {
    UINT me = (UINT)(uintptr_t)arg;
    for (;;) {
        WaitForSingleObject(go[me], INFINITE);
        ID3D12GraphicsCommandList *l = lists[me];
        if (!open_list(me))
            InterlockedIncrement(&failed);
#ifdef LOOKS
        for (UINT i = 0; i < LOOKS; ++i)
            if (!look())
                InterlockedIncrement(&failed);
#endif
        if (!me) {
            D3D12_RESOURCE_BARRIER wake = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {scratch, scene}};
            ID3D12GraphicsCommandList_ResourceBarrier(l, 1, &wake);
            transition(l, scene, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        }
        prepare(l, COUNT);
        if (!me) {
            const float dark[] = {0.02f, 0.03f, 0.05f, 1};
            ID3D12GraphicsCommandList_ClearRenderTargetView(l, cpu(outputs, COUNT, rtv_step), dark, 0, NULL);
        }
        for (UINT i = 0; i < DRAWS; ++i) {
            UINT at = (i * 7 + frame + me * 5) % DRAWS;
            draw(l, me * DRAWS + i, 0, 0.3f + 0.7f * (float)at / DRAWS, ((float)me + (float)(at % 8) / 8) / THREADS,
                 (float)(i / 8) / 6, 0.03f, 0.12f);
        }
        if (FAILED(ID3D12GraphicsCommandList_Close(l)))
            InterlockedIncrement(&failed);
        SetEvent(done[me]);
    }
    return 0;
}

static HRESULT image(ID3D12Heap *heap, UINT width, UINT height, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state,
                     ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC d = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = width, .Height = height,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .Flags = flags};
    return heap ? ID3D12Device_CreatePlacedResource(dev, heap, 0, &d, state, NULL, &IID_ID3D12Resource, (void **)out)
                : ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &d, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    DXGI_SWAP_CHAIN_DESC1 display = {.Width = W, .Height = H, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = COUNT, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    D3D12_HEAP_PROPERTIES back = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC bytes = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 1024, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &display, NULL, NULL,
                                                    &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)) ||
        FAILED(IDXGIFactory2_EnumAdapters(factory, 0, &adapter)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &back, 0, &bytes, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&seen)))
        return 1;
    D3D12_DESCRIPTOR_HEAP_DESC d = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 8};
    D3D12_DESCRIPTOR_HEAP_DESC visible = {.Type = d.Type, .NumDescriptors = SLOTS * FLIGHTS * 2,
                                          .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    D3D12_DESCRIPTOR_HEAP_DESC rt = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = COUNT + 4};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &d, &IID_ID3D12DescriptorHeap, (void **)&shelf)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &visible, &IID_ID3D12DescriptorHeap, (void **)&ring)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &rt, &IID_ID3D12DescriptorHeap, (void **)&outputs)))
        return 2;
    step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, d.Type);
    rtv_step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, rt.Type);
    ID3DBlob *blob;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){sample12_ps, sizeof(sample12_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)))
        return 4;
    D3D12_HEAP_DESC shared = {.SizeInBytes = 8 << 20, .Properties = {.Type = D3D12_HEAP_TYPE_DEFAULT},
                              .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    void *p;
    const D3D12_RESOURCE_FLAGS target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if (FAILED(ID3D12Device_CreateHeap(dev, &shared, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(upload_buffer(RING * FLIGHTS + T * T * 4, &memory)) || FAILED(ID3D12Resource_Map(memory, 0, NULL, &p)) ||
        FAILED(image(NULL, T, T, 0, D3D12_RESOURCE_STATE_COPY_DEST, &picture)) ||
        FAILED(image(heap, W, H, target, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, &scene)) ||
        FAILED(image(heap, W, H, target, D3D12_RESOURCE_STATE_RENDER_TARGET, &scratch)) ||
        FAILED(image(NULL, W, H, target, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, &history[0])) ||
        FAILED(image(NULL, W, H, target, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, &history[1])))
        return 5;
    mapped = p;
    memory_at = ID3D12Resource_GetGPUVirtualAddress(memory);
    ID3D12Resource *all[] = {scene, scratch, history[0], history[1]};
    ID3D12Device_CreateShaderResourceView(dev, picture, NULL, cpu(shelf, 0, step));
    for (UINT i = 0; i < 4; ++i) {
        ID3D12Device_CreateShaderResourceView(dev, all[i], NULL, cpu(shelf, i + 1, step));
        ID3D12Device_CreateRenderTargetView(dev, all[i], NULL, cpu(outputs, COUNT + i, rtv_step));
    }
    for (UINT i = 0; i < COUNT; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&targets[i])))
            return 6;
        ID3D12Device_CreateRenderTargetView(dev, targets[i], NULL, cpu(outputs, i, rtv_step));
    }
    for (UINT i = 0; i <= THREADS; ++i) {
        for (UINT k = 0; k < FLIGHTS; ++k)
            if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pools[i][k])))
                return 7;
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pools[i][0], NULL, &IID_ID3D12GraphicsCommandList,
                                                  (void **)&lists[i])))
            return 7;
    }
    for (UINT i = 0; i < T * T; ++i)
        ((UINT *)(mapped + RING * FLIGHTS))[i] = 0xff000000 | (i % T * 4) | (i / T * 4) << 8 | ((i ^ i / T) & 8 ? 0xc00000 : 0);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = memory, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {RING * FLIGHTS, {DXGI_FORMAT_R8G8B8A8_UNORM, T, T, 1, T * 4}}};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = picture};
    list = lists[THREADS];
    pool = pools[THREADS][0];
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    transition(list, picture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    const float black[4] = {0, 0, 0, 1};
    for (UINT i = 0; i < 2; ++i) {
        transition(list, history[i], D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, cpu(outputs, COUNT + 2 + i, rtv_step), black, 0, NULL);
        transition(list, history[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    if (!submit_frames(NULL, 0) || !reset(NULL) || FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    HANDLE passed = CreateEventA(NULL, FALSE, FALSE, NULL);
    for (UINT i = 0; i < THREADS; ++i) {
        ID3D12GraphicsCommandList_Close(lists[i]);
        go[i] = CreateEventA(NULL, FALSE, FALSE, NULL);
        done[i] = CreateEventA(NULL, FALSE, FALSE, NULL);
        CreateThread(NULL, 0, worker, (void *)(uintptr_t)i, 0, NULL);
    }
    UINT64 values[FLIGHTS] = {0};
    for (frame = 0; frame < FRAMES; ++frame) {
        UINT64 needed = values[frame % FLIGHTS];
        if (ID3D12Fence_GetCompletedValue(fence) < needed) {
            if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, needed, passed)))
                return 9;
            WaitForSingleObject(passed, INFINITE);
        }
        for (UINT i = 0; i < THREADS; ++i)
            SetEvent(go[i]);
        if (!open_list(THREADS))
            return 10;
        // The history that this frame reads and the one that it writes.
        UINT read = frame & 1, write = read ^ 1, n = IDXGISwapChain3_GetCurrentBackBufferIndex(swap);
        UINT slot = THREADS * DRAWS;
        transition(list, scene, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        transition(list, history[write], D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        prepare(list, COUNT + 2 + write);
        draw(list, slot++, 3 + read, 0.97f, 0.01f, 0.01f, 0.98f, 0.98f);
        draw(list, slot++, 1, 1, (float)(frame % 40) / 80, 0.25f, 0.5f, 0.5f);
        transition(list, history[write], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        transition(list, targets[n], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
        prepare(list, n);
        draw(list, slot++, 3 + write, 1, 0, 0, 1, 1);
        transition(list, targets[n], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
        // The other owner of the memory of the scene has its turn.
        D3D12_RESOURCE_BARRIER other = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {scene, scratch}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &other);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, cpu(outputs, COUNT + 1, rtv_step), black, 0, NULL);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 11;
        for (UINT i = 0; i < THREADS; ++i)
            WaitForSingleObject(done[i], INFINITE);
        ID3D12CommandList *batch[THREADS + 1];
        for (UINT i = 0; i <= THREADS; ++i)
            batch[i] = (ID3D12CommandList *)lists[i];
        ID3D12CommandQueue_ExecuteCommandLists(queue, 2, batch);
        ID3D12CommandQueue_ExecuteCommandLists(queue, THREADS - 1, batch + 2);
        values[frame % FLIGHTS] = ++serial;
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) || FAILED(IDXGISwapChain3_Present(swap, 0, 0)))
            return 12;
    }
    if (failed || FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)))
        return 13;
    return 0x12340000 | FRAMES;
}
