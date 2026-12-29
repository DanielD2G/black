#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_5.h>
#endif
#if defined(BLACK_REMOTE_BLIT) || defined(BLACK_SSBO_SUITE)
#include "lab12.h"
#else
#include "cs_views.h"
#endif
#include "compute12_submit.h"

enum { SOURCE, RECORDS, TILES, LABELS, INDICES, COLORS, RESULTS, SLOTS };
enum { THREADS = 64, WORDS = 8192, BYTES = 4 * WORDS, TOTAL = SLOTS * BYTES };
static const UINT width[SLOTS] = {49, 29, 20, 1, 1, 29, 20};
// Direct3D 12 starts a structured view at any element, a raw one at any 16
// bytes and a root one at any word. No device alignment is part of the API.
#ifdef BLACK_SSBO_SKEW
static const UINT first[SLOTS] = {1, 3, 1, 5, BLACK_SSBO_SKEW, 2, 3};
#else
static const UINT first[SLOTS] = {64, 64, 64, 64, 64, 64, 64};
#endif
// The resource of a root constant buffer may end inside the block that the
// shader declares. What lies past the end reads as zero.
#ifdef BLACK_SSBO_SHORT
static const UINT config[4] = {0x12003400, 19, 0, 0};
#else
static const UINT config[4] = {0x12003400, 19, 29, 43};
#endif
static const UINT keys[4] = {0x13579bdf, 0x2468ace0, 0xabcd, 0x76543210};
static ID3D12Resource *buffers[SLOTS], *upload, *readback;

static UINT source_index(UINT i) {
    return (17 * i + 5) & (THREADS - 1);
}

static UINT input(UINT slot, UINT row, UINT col) {
    if (slot == INDICES)
        return source_index(row);
    UINT value = 1 + 1024 * slot + 64 * row + col;
    if (slot == SOURCE && col >= 44 && col <= 46)
        return 0x3f800000 | value;
    return value * 0x9e3779b9u;
}

static UINT initial(UINT slot, UINT word) {
    UINT w = width[slot], row = word / w;
    if (slot < COLORS && row >= first[slot] && row < first[slot] + THREADS)
        return input(slot, row - first[slot], word % w);
    return 0xdead0000u ^ (slot * WORDS + word);
}

static UINT expected(UINT slot, UINT word) {
    UINT w = width[slot], i = word / w - first[slot], col = word % w;
    if (i < THREADS) {
        UINT j = source_index(i);
        if (slot == COLORS) {
            if (col < 3)
                return input(SOURCE, j, 44 + col);
            if (col == 3)
                return input(RECORDS, j, 3) ^ input(SOURCE, j, 47) ^ config[0];
            if (col == 28)
                return input(RECORDS, i, 28) + input(SOURCE, j, 48) + config[1];
        }
        if (slot == RESULTS && col >= 16) {
            UINT k = col - 16;
            UINT add = k < 2 ? input(LABELS, k == 0 ? i : j, 0) : config[k];
            return (input(TILES, j, col) ^ keys[k]) + add;
        }
    }
    return initial(slot, word);
}

static UINT verify(const UINT *p) {
    for (UINT i = 0; i < SLOTS; ++i)
        for (UINT k = 0; k < WORDS; ++k)
            if (p[i * WORDS + k] != expected(i, k))
                return 0xe1000000u | (i * WORDS + k);
    return 0xcb140000 | THREADS;
}

static HRESULT buffer(ID3D12Resource **out, D3D12_HEAP_TYPE type, D3D12_RESOURCE_FLAGS flags) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = type == D3D12_HEAP_TYPE_DEFAULT ? BYTES : TOTAL,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)out);
}

static D3D12_RESOURCE_STATES state(UINT i) {
#ifdef BLACK_SSBO_BAD_STATE
    if (i == RECORDS)
        return D3D12_RESOURCE_STATE_COPY_DEST;
#endif
    return i < COLORS ? D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE : D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
}

static void view(UINT i, D3D12_CPU_DESCRIPTOR_HANDLE handle) {
    if (i < COLORS) {
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {
            .Format = i == INDICES ? DXGI_FORMAT_R32_TYPELESS : DXGI_FORMAT_UNKNOWN,
            .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {.FirstElement = first[i], .NumElements = THREADS,
                .StructureByteStride = i == INDICES ? 0 : width[i] * 4,
                .Flags = i == INDICES ? D3D12_BUFFER_SRV_FLAG_RAW : 0}};
#ifdef BLACK_SSBO_BAD_STRIDE
        if (i == RECORDS)
            srv.Buffer.StructureByteStride = 112;
#endif
        ID3D12Device_CreateShaderResourceView(dev, buffers[i], &srv, handle);
    } else {
        const D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {
            .Format = DXGI_FORMAT_UNKNOWN, .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
            .Buffer = {.FirstElement = first[i], .NumElements = THREADS, .StructureByteStride = width[i] * 4}};
        ID3D12Device_CreateUnorderedAccessView(dev, buffers[i], NULL, &uav, handle);
    }
}

uint64_t entry(void) {
    ID3D12DescriptorHeap *heap;
    ID3D12PipelineState *pipeline = NULL;
    const D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = SLOTS, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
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
    if (FAILED(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, 0)) || FAILED(buffer(&readback, D3D12_HEAP_TYPE_READBACK, 0)))
        return 2;
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    for (UINT i = 0; i < SLOTS; ++i) {
        D3D12_RESOURCE_FLAGS flags = i < COLORS ? 0 : D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        if (FAILED(buffer(&buffers[i], D3D12_HEAP_TYPE_DEFAULT, flags)))
            return 3;
        view(i, handle);
        handle.ptr += step;
    }
    const D3D12_DESCRIPTOR_RANGE ranges[] = {
#ifdef BLACK_SSBO_ROOT
        {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 3, 0, 0, SOURCE},
#else
        {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 4, 0, 0, SOURCE},
#endif
        {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, INDICES},
#ifdef BLACK_SSBO_ROOT
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 1, 0, RESULTS},
#else
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2, 0, 0, COLORS},
#endif
    };
    const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {3, ranges}},
#ifdef BLACK_SSBO_SHORT
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {14, 0}},
#else
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 4}},
#endif
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, 4}},
#ifdef BLACK_SSBO_ROOT
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {3, 0}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV, .Descriptor = {0, 0}},
#endif
    };
    const D3D12_ROOT_SIGNATURE_DESC sig = {.NumParameters = sizeof(params) / sizeof(*params), .pParameters = params};
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&sig, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 4;
    ID3D10Blob_Release(blob);
    const D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {.pRootSignature = root, .CS = {cs_views66, sizeof(cs_views66)}};
    pipeline = (ID3D12PipelineState *)(uintptr_t)1;
    HRESULT hr = ID3D12Device_CreateComputePipelineState(dev, &pso, &IID_ID3D12PipelineState, (void **)&pipeline);
    if (hr == E_INVALIDARG && !pipeline)
        return (UINT)hr;
    if (FAILED(hr) || (uintptr_t)pipeline <= 1)
        return 5;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, pipeline, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)))
        return 6;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 7;
    for (UINT i = 0; i < SLOTS; ++i)
        for (UINT k = 0; k < WORDS; ++k)
            ((UINT *)mapped)[i * WORDS + k] = initial(i, k);
    ID3D12Resource_Unmap(upload, 0, NULL);
    for (UINT i = 0; i < SLOTS; ++i) {
        ID3D12GraphicsCommandList_CopyBufferRegion(list, buffers[i], 0, upload, i * BYTES, BYTES);
        if (state(i) != D3D12_RESOURCE_STATE_COPY_DEST)
            transition(buffers[i], D3D12_RESOURCE_STATE_COPY_DEST, state(i));
    }
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, gpu);
#ifdef BLACK_SSBO_SHORT
    const D3D12_HEAP_PROPERTIES shared = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_DESC tail = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 256 + 8,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *constants;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &shared, 0, &tail, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&constants)) ||
        FAILED(ID3D12Resource_Map(constants, 0, NULL, &mapped)))
        return 8;
    ((UINT *)mapped)[64] = config[0];
    ((UINT *)mapped)[65] = config[1];
#ifdef BLACK_SSBO_LOCAL
    // The same in memory of the GPU.
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    ID3D12Resource *copy;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &tail, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&copy)))
        return 8;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, copy, 0, constants, 0, tail.Width);
    transition(copy, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER);
    constants = copy;
#endif
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 1,
        ID3D12Resource_GetGPUVirtualAddress(constants) + 256);
#else
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 1, 4, config, 0);
#endif
#ifdef BLACK_SSBO_ROOT
#ifdef BLACK_SSBO_UPLOAD
    const D3D12_GPU_VIRTUAL_ADDRESS labels = ID3D12Resource_GetGPUVirtualAddress(upload) + LABELS * BYTES;
#else
    const D3D12_GPU_VIRTUAL_ADDRESS labels = ID3D12Resource_GetGPUVirtualAddress(buffers[LABELS]);
#endif
    ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 3, labels + first[LABELS] * 4);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 4,
        ID3D12Resource_GetGPUVirtualAddress(buffers[COLORS]) + first[COLORS] * width[COLORS] * 4);
#endif
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 2, 4, keys, 0);
    ID3D12GraphicsCommandList_Dispatch(list, THREADS / 32, 1, 1);
    const D3D12_RESOURCE_BARRIER sync = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {NULL}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &sync);
    for (UINT i = 0; i < SLOTS; ++i) {
        transition(buffers[i], state(i), D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, i * BYTES, buffers[i], 0, BYTES);
    }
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
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    for (UINT i = 0; i < SLOTS; ++i)
        ID3D12Resource_Release(buffers[i]);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
