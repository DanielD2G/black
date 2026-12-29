#include "small12.h"

// Threads of a DXBC shader that hand numbers to each other through group shared
// memory, with a barrier between the writes and the reads.
#ifdef BLACK_EMBEDDED
#define CODE rooted_cs // The pipeline takes the root signature that the shader has inside.
#else
#define CODE shared_cs
#endif
enum { GROUPS = 4, WORDS = 16 * GROUPS };

uint64_t entry(void) {
    ID3D12Resource *output, *read;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, WORDS * 4, &output)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, WORDS * 4, &read)))
        return 1;
#ifdef BLACK_EMBEDDED
    if (FAILED(ID3D12Device_CreateRootSignature(dev, 0, CODE, sizeof(CODE), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.CS = {CODE, sizeof(CODE)}};
#else
    ID3DBlob *blob;
    static const D3D12_ROOT_PARAMETER uav = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV};
    static const D3D12_ROOT_SIGNATURE_DESC one = {1, &uav, 0, NULL, 0};
    if (FAILED(D3D12SerializeRootSignature(&one, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = root, .CS = {CODE, sizeof(CODE)}};
#endif
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 3;
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 0, ID3D12Resource_GetGPUVirtualAddress(output));
    ID3D12GraphicsCommandList_Dispatch(list, GROUPS, 1, 1);
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, output, 0, WORDS * 4);
    const UINT *results = finish(read);
    if (!results)
        return 4;
    for (UINT i = 0; i < WORDS; ++i)
        if (results[i] != (i ^ 15))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i];
    return 0x5120100a;
}
