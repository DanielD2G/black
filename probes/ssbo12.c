#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_5.h>
#include "lab12.h"
#ifdef BLACK_SSBO_GROUP
#define cs_ssbo cs_shared66
#else
#define cs_ssbo cs_ssbo66
#endif
#elif !defined(BLACK_SSBO_COPY)
#include "ssbo12_dxil.h"
#endif

enum { THREADS = 256, RECORDS = 190, CHUNK = 8192, BYTES = CHUNK * 4, SLOTS = 5, TOTAL = SLOTS * BYTES };
enum { STATS, DATA, TABLE, EVENTS, COUNTER };
static const UINT start[SLOTS] = {64, 64, 192, 64, 1024};
static const UINT length[SLOTS] = {5, THREADS * 4 + 2, RECORDS * 24, THREADS * 2, 1};
static const UINT stride[4] = {0, 0, 96, 8};
static const UINT fill = 0xdeadbeef, seed = 1000;

static UINT initial(UINT index) {
#ifdef BLACK_SSBO_COPY
    return fill ^ (index * 0x9e3779b9u + seed);
#else
    if (index == COUNTER * CHUNK + start[COUNTER])
        return 0;
    switch (index - start[STATS]) {
        case 0: case 2: return 0;
        case 1: return UINT32_MAX;
        case 3: return 0x3f800000;
        case 4: return seed - 1;
        default: return fill;
    }
#endif
}

#if !defined(BLACK_SSBO_COPY) && !defined(BLACK_SSBO_STRUCT)
static UINT bits(float f) {
    union { float f; UINT u; } v = {.f = f};
    return v.u;
}
#endif

static UINT verify(const UINT *p) {
#ifdef BLACK_SSBO_COPY
    for (UINT i = 0; i < SLOTS * CHUNK; ++i)
        if (p[i] != initial(i))
            return 0xe1000000 | i;
    return 0xcb120000;
#elif defined(BLACK_SSBO_STRUCT)
    BYTE seen[RECORDS] = {0};
    const UINT base = TABLE * CHUNK + start[TABLE];
    for (UINT i = 0; i < SLOTS * CHUNK; ++i) {
        UINT j = i - base, expected = initial(i);
        if (j < RECORDS * 24 && j % 24 == 0) {
            UINT rank = p[i] - fill;
            if (rank >= RECORDS || seen[rank]++)
                return 0xe2000000 | i;
            continue;
        }
        if (j == 21) expected = fill + RECORDS;
        if (j == 22) expected = 123;
        if (j == 23) expected = 0xf0000000u + RECORDS - 1;
        if (p[i] != expected)
            return 0xe1000000 | i;
    }
    return 0xcb150000 | RECORDS;
#elif defined(BLACK_SSBO_GROUP)
    const UINT base = CHUNK + start[DATA];
    for (UINT i = 0; i < SLOTS * CHUNK; ++i) {
        UINT expected = initial(i);
        if (i >= base && i < base + 4 * THREADS) {
            UINT tid = (i - base) / 4;
            const UINT result[4] = {(tid ^ 63) + 1, bits((tid ^ 32) + 0.25f), 2 * (tid & ~63u) + 11, 0};
            expected = result[(i - base) % 4];
        }
        if (p[i] != expected)
            return 0xe1000000 | i;
    }
    return 0xcb130000 | THREADS;
#else
    const UINT *stats = p + start[STATS], *data = p + CHUNK + start[DATA];
    const UINT *table = p + 2 * CHUNK + start[TABLE], *events = p + 3 * CHUNK + start[EVENTS];
    BYTE tickets[THREADS] = {0}, seen[THREADS] = {0};
    if (stats[0] != THREADS || stats[1] != seed || stats[2] != (0x81000000 | (THREADS - 1)) ||
        stats[3] != bits(1.0f) || stats[4] != seed - 1)
        return 0xe2000000;
    if (p[4 * CHUNK + start[COUNTER]] != THREADS)
        return 0xe3000000;
    for (UINT i = 0; i < THREADS; ++i) {
        const UINT *d = data + 4 * i;
        if (d[0] != i || d[1] >= THREADS || tickets[d[1]]++ || d[2] != seed || d[3] != (seed ^ i))
            return 0xe4000000 | i;
        UINT j = events[2 * i];
        if (j >= THREADS || seen[j]++ || events[2 * i + 1] != data[4 * j + 1])
            return 0xe5000000 | i;
    }
    if (data[4 * THREADS] != 23 || data[4 * THREADS + 1] != 24)
        return 0xe6000000;
    for (UINT i = 0; i < RECORDS; ++i) {
        const UINT *row = table + 24 * i;
        if (row[0] != bits(i + 0.25f) || (row[1] != bits(-(float)i) && (i || row[1])) ||
            row[2] != bits(2.0f) || row[3] != (seed ^ i))
            return 0xe7000000 | i;
        for (UINT j = 4; j < 24; ++j)
            if (row[j] != fill)
                return 0xe8000000 | (24 * i + j);
    }
    for (UINT i = 0; i < SLOTS; ++i)
        for (UINT j = 0; j < CHUNK; ++j)
            if ((j < start[i] || j >= start[i] + length[i]) && p[i * CHUNK + j] != fill)
                return 0xe9000000 | (i * CHUNK + j);
    return 0xcb120000 | THREADS;
#endif
}

#include "compute12_submit.h"

static ID3D12Resource *outputs[SLOTS], *upload, *readback;

static HRESULT buffer(ID3D12Resource **out, D3D12_HEAP_TYPE type) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = type == D3D12_HEAP_TYPE_DEFAULT ? BYTES : TOTAL,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = type == D3D12_HEAP_TYPE_DEFAULT ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : 0};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    ID3D12DescriptorHeap *heap;
    ID3D12PipelineState *pipeline = NULL;
    const D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 4, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 1;
#ifdef BLACK_REMOTE_BLIT
    if (!open_display())
        return 10;
#endif
    if (FAILED(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD)) || FAILED(buffer(&readback, D3D12_HEAP_TYPE_READBACK)))
        return 2;
    for (UINT i = 0; i < SLOTS; ++i)
        if (FAILED(buffer(&outputs[i], D3D12_HEAP_TYPE_DEFAULT)))
            return 3;
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    for (UINT i = 0; i < 4; ++i) {
        UINT words = stride[i] ? stride[i] / 4 : 1;
        D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {
            .Format = stride[i] ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_R32_TYPELESS,
            .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
            .Buffer = {.FirstElement = start[i] / words, .NumElements = length[i] / words,
                .StructureByteStride = stride[i], .Flags = stride[i] ? 0 : D3D12_BUFFER_UAV_FLAG_RAW}};
        ID3D12Resource *counter = NULL;
#ifndef BLACK_SSBO_MISSING_COUNTER
        if (i == EVENTS) {
            counter = outputs[COUNTER];
            uav.Buffer.CounterOffsetInBytes = 4 * start[COUNTER];
#ifdef BLACK_SSBO_BAD_COUNTER
            uav.Buffer.CounterOffsetInBytes += 4;
#endif
        }
#endif
#ifdef BLACK_SSBO_BAD_STRIDE
        if (i == TABLE)
            uav.Buffer.StructureByteStride = 64;
#endif
        ID3D12Device_CreateUnorderedAccessView(dev, outputs[i], counter, &uav, handle);
        handle.ptr += step;
    }
#ifndef BLACK_SSBO_COPY
    const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 4, 0, 0, 0};
    const D3D12_ROOT_PARAMETER param = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_ALL};
    const D3D12_ROOT_SIGNATURE_DESC sig = {.NumParameters = 1, .pParameters = &param};
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&sig, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 4;
    ID3D10Blob_Release(blob);
#ifdef BLACK_SSBO_FRAGMENT
    static D3D12_GRAPHICS_PIPELINE_STATE_DESC pso = {
        .VS = {vertex, sizeof(vertex)}, .PS = {pixel, sizeof(pixel)},
        .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE,
                            .DepthClipEnable = TRUE},
        .SampleMask = UINT_MAX, .SampleDesc = {1, 0},
        .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE};
    pso.pRootSignature = root;
    HRESULT hr = ID3D12Device_CreateGraphicsPipelineState(dev, &pso, &IID_ID3D12PipelineState, (void **)&pipeline);
#else
    const D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {.pRootSignature = root, .CS = {cs_ssbo, sizeof(cs_ssbo)}};
    pipeline = (ID3D12PipelineState *)(uintptr_t)1;
    HRESULT hr = ID3D12Device_CreateComputePipelineState(dev, &pso, &IID_ID3D12PipelineState, (void **)&pipeline);
#endif
    if (hr == E_INVALIDARG && !pipeline)
        return (UINT)hr;
    if (FAILED(hr) || (uintptr_t)pipeline <= 1)
        return 5;
#endif
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, pipeline, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)))
        return 6;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 7;
    for (UINT i = 0; i < SLOTS * CHUNK; ++i)
        ((UINT *)mapped)[i] = initial(i);
    ID3D12Resource_Unmap(upload, 0, NULL);
    for (UINT i = 0; i < SLOTS; ++i) {
        ID3D12GraphicsCommandList_CopyBufferRegion(list, outputs[i], 0, upload, i * BYTES, BYTES);
#ifdef BLACK_SSBO_BAD_STATE
        if (i == COUNTER)
            continue;
#endif
        transition(outputs[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
#ifndef BLACK_SSBO_COPY
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
#ifdef BLACK_SSBO_FRAGMENT
    const D3D12_VIEWPORT vp = {0, 0, 16, 16, 0, 1};
    const D3D12_RECT rect = {0, 0, 16, 16};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, gpu);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 0, NULL, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
#else
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, gpu);
    ID3D12GraphicsCommandList_Dispatch(list, THREADS / 64, 1, 1);
#endif
#endif
    const D3D12_RESOURCE_BARRIER sync = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {NULL}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &sync);
    for (UINT i = 0; i < SLOTS; ++i) {
        D3D12_RESOURCE_STATES before = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
#ifdef BLACK_SSBO_BAD_STATE
        if (i == COUNTER)
            before = D3D12_RESOURCE_STATE_COPY_DEST;
#endif
        transition(outputs[i], before, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, i * BYTES, outputs[i], 0, BYTES);
    }
#ifdef BLACK_SSBO_MIXED
    ID3D12Resource *target;
    if (FAILED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D12Resource, (void **)&target)))
        return 12;
    transition(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    transition(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (!submit(1) || FAILED(ID3D12Resource_Map(readback, 0, NULL, &mapped)))
        return 9;
    UINT result = verify(mapped);
    ID3D12Resource_Unmap(readback, 0, NULL);
#ifdef BLACK_REMOTE_BLIT
    if (!present())
        return 11;
#endif
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
#ifndef BLACK_SSBO_COPY
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
#endif
    ID3D12DescriptorHeap_Release(heap);
    for (UINT i = 0; i < SLOTS; ++i)
        ID3D12Resource_Release(outputs[i]);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
