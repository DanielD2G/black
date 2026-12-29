#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "compute12_submit.h"
#include "partition_data.h"

static const D3D12_DESCRIPTOR_RANGE table = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
static const D3D12_ROOT_PARAMETER params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &table}},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 1}},
};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    .NumParameters = 2, .pParameters = params,
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
};

static HRESULT buffer(ID3D12Resource **res, D3D12_HEAP_TYPE kind, UINT bytes) {
    D3D12_HEAP_PROPERTIES props = {.Type = kind};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = bytes, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = kind == D3D12_HEAP_TYPE_DEFAULT ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : 0};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        kind == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)res);
}

uint64_t entry(void) {
    ID3D12RootSignature *root;
    ID3DBlob *blob;
    ID3D12PipelineState *pipeline;
    ID3D12DescriptorHeap *heaps[1];
    D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
    D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {.pRootSignature = root, .CS = {shader, sizeof(shader)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &pso, &IID_ID3D12PipelineState, (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, pipeline,
                                             &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 3;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 4, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&heaps[0])))
        return 4;
    ID3D12Resource *upload, *readback, *out[2];
    if (FAILED(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, sizeof(inputs))) ||
        FAILED(buffer(&readback, D3D12_HEAP_TYPE_READBACK, 2*OUT_BYTES)))
        return 5;
    UINT *data;
    D3D12_RANGE empty = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &empty, (void **)&data)))
        return 6;
    for (UINT i = 0; i < sizeof(inputs) / 4; ++i)
        data[i] = inputs[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[0]);
    for (UINT i = 0; i < 2; ++i) {
        if (FAILED(buffer(&out[i], D3D12_HEAP_TYPE_DEFAULT, OUT_BYTES)))
            return 8;
        ID3D12GraphicsCommandList_CopyBufferRegion(list, out[i], 0, upload, 1024, OUT_BYTES);
        transition(out[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        D3D12_UNORDERED_ACCESS_VIEW_DESC target = {.ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
            .Buffer = {.FirstElement = 64, .NumElements = GX * GY, .StructureByteStride = 4,
                       .CounterOffsetInBytes = 4096}};
        slot.ptr += step;
        ID3D12Device_CreateUnorderedAccessView(dev, out[i], out[i], &target, slot);
    }
    slot.ptr = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[0]).ptr + step * 3;
    D3D12_SHADER_RESOURCE_VIEW_DESC raw = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = 4, .NumElements = 192, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    ID3D12Device_CreateShaderResourceView(dev, upload, &raw, slot);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, heaps);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    D3D12_GPU_DESCRIPTOR_HANDLE addr = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[0]);
    addr.ptr += step * 3;
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, addr);
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, 32, 0);
    ID3D12GraphicsCommandList_Dispatch(list, GX, GY, GZ);
    for (UINT i = 0; i < 2; ++i) {
        transition(out[i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, OUT_BYTES * i, out[i], 0, OUT_BYTES);
    }
    if (!submit(1) || FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&data)))
        return 9;
    UINT result = 0xc7000000u | (GX * GY);
    BYTE seen[GX * GY] = {0};
    for (UINT i = 0; i < 2; i++) {
        UINT *p = data + i * OUT_BYTES / 4;
        UINT count = p[1024];
        if (count > GX * GY)
            return 0xee000000u | i;
        for (UINT j = 0; j < OUT_BYTES / 4; j++) {
            if (j >= 64 && j < 64 + count) {
                UINT x = (p[j] & 65535) - inputs[12], y = (p[j] >> 16) - inputs[13];
                if (x >= GX || y >= GY || seen[y * GX + x]++ || expected[y * GX + x] != i)
                    return 0xee010000u | j;
            } else if (j != 1024 && p[j] != inputs[256 + j])
                return 0xee020000u | j;
        }
    }
    for (UINT i = 0; i < GX * GY; i++)
        if (!seen[i])
            return 0xee030000u | i;
    ID3D12Resource_Unmap(readback, 0, &empty);
    for (UINT i = 0; i < 2; ++i)
        ID3D12Resource_Release(out[i]);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(upload);

    ID3D12DescriptorHeap_Release(heaps[0]);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
