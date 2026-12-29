#include "small12.h"

// Root arguments that programs leave behind, forget or point nowhere. Each dispatch
// adds a root constant, a constant buffer and a buffer of a descriptor table.
#define VIEWS D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV
enum { COUNT = 6 };

static ID3D12RootSignature *rooted(UINT constants) {
    static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
    const D3D12_ROOT_PARAMETER all[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, constants}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {1, 0}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV}};
    const D3D12_ROOT_SIGNATURE_DESC what = {4, all, 0, NULL, 0};
    ID3D12RootSignature *root;
    ID3DBlob *blob;
    return FAILED(D3D12SerializeRootSignature(&what, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)) ? NULL : root;
}

static void run(UINT i) {
    const UINT values[] = {i + 1, 4 * i};
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 1, 2, values, 0);
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
}

uint64_t entry(void) {
    static const UINT wanted[COUNT] = {211, 202, 203, 214, 2015, 1016};
    ID3D12DescriptorHeap *heaps[2];
    ID3D12Resource *input, *output, *read;
    ID3D12RootSignature *root = NULL, *wide = NULL;
    ID3D12PipelineState *pipeline;
    UINT *data;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 65536, &input)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &output)) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &read)) ||
        FAILED(ID3D12Resource_Map(input, 0, NULL, (void **)&data)) || !(root = rooted(2)) || !(wide = rooted(4)))
        return 1;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = root, .CS = {total_cs, sizeof(total_cs)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    data[0] = 10;
    for (UINT h = 0; h < 2; ++h) {
        if (FAILED(heap_of(VIEWS, 3, TRUE, &heaps[h])))
            return 3;
        for (UINT i = 0; i < 3; ++i) {
            const UINT at = 64 * (1 + 3 * h + i);
            const D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_TYPELESS,
                .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
                .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                .Buffer = {at, 4, 0, D3D12_BUFFER_SRV_FLAG_RAW}};
            data[at] = (i + 1) * (h ? 1000 : 100);
            ID3D12Device_CreateShaderResourceView(dev, input, &view, slot_of(heaps[h], VIEWS, i));
        }
    }
    const D3D12_GPU_VIRTUAL_ADDRESS constants = ID3D12Resource_GetGPUVirtualAddress(input);
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[0]);
    table.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, VIEWS);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heaps[0]);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, wide);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, constants);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 3, ID3D12Resource_GetGPUVirtualAddress(output));
    // The arguments stay under a signature with the same parameters.
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    run(0);
    // Constants at no address, and at one that no buffer has, are zeros.
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, 0);
    run(1);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, constants + (UINT64_C(1) << 40));
    run(2);
    // A handle that cannot be one leaves the table, and constants start at 256 bytes.
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, constants + 4);
    table.ptr = UINT64_MAX;
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
    run(3);
    // The table keeps its place in the next heap, and starts with it when it was never set.
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heaps[1]);
    run(4);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, NULL);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, constants);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 3, ID3D12Resource_GetGPUVirtualAddress(output));
    run(5);
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, output, 0, 4 * COUNT);
    const UINT *results = finish(read);
    if (!results)
        return 4;
    for (UINT i = 0; i < COUNT; ++i)
        if (results[i] != wanted[i])
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i];
    return 0x5120100e;
}
