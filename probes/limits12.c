#include "small12.h"

// Sizes that Direct3D 12 does not limit: an upload buffer over 64 MiB, constants
// near its end and a list of more than 65536 commands. The clocks of a queue
// follow the performance counter, and a bad immediate write fails its list.
enum { MIB = 1 << 20, BYTES = 80 * MIB, AT = 72 * MIB, COMMANDS = 70000 };

uint64_t entry(void) {
    const D3D12_ROOT_PARAMETER all[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, 2}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {1, 0}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV}};
    const D3D12_ROOT_SIGNATURE_DESC what = {4, all, 0, NULL, 0};
    ID3D12Resource *input, *output, *read;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3DBlob *blob;
    UINT *data;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, BYTES, &input)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &output)) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &read)) ||
        FAILED(ID3D12Resource_Map(input, 0, NULL, (void **)&data)) ||
        FAILED(D3D12SerializeRootSignature(&what, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 1;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = root, .CS = {total_cs, sizeof(total_cs)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    data[AT / 4] = 5000000;
    data[AT / 4 + 64] = 300000;
    const D3D12_GPU_VIRTUAL_ADDRESS at = ID3D12Resource_GetGPUVirtualAddress(input) + AT;
    UINT64 ticks, before, after, gpu, cpu;
    if (FAILED(ID3D12CommandQueue_GetTimestampFrequency(queue, &ticks)) || !ticks ||
        FAILED(ID3D12CommandQueue_GetClockCalibration(queue, &gpu, &before)) ||
        FAILED(ID3D12CommandQueue_GetClockCalibration(queue, &cpu, &after)) || cpu < gpu || after < before || !gpu || !before)
        return 3;
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 0, at);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 2, at + 256);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 3, ID3D12Resource_GetGPUVirtualAddress(output));
    for (UINT i = 1; i <= COMMANDS; ++i) {
        const UINT values[] = {i, 0};
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 1, 2, values, 0);
    }
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, output, 0, 4);
    const UINT *results = finish(read);
    if (!results)
        return 4;
    if (results[0] != 5300000 + COMMANDS)
        return UINT64_C(0xbad) << 48 | results[0];
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList2 *bad;
    const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER write = {ID3D12Resource_GetGPUVirtualAddress(output), 1};
    const D3D12_WRITEBUFFERIMMEDIATE_MODE mode = 3;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList2, (void **)&bad)))
        return 5;
    ID3D12GraphicsCommandList2_WriteBufferImmediate(bad, 1, &write, &mode);
    return SUCCEEDED(ID3D12GraphicsCommandList2_Close(bad)) ? 6 : 0x51201019;
}
