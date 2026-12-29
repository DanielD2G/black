#include "small12.h"

// Root buffers that start four, sixteen or twelve bytes after the offsets that
// Vulkan devices ask for, next to a dispatch where all of them are aligned.
enum { VERTICES = 10, VERTEX = 6, WORDS = 1024 };

static UINT float_bits(float v) {
    union { float f; UINT u; } pun = {v};
    return pun.u;
}

uint64_t entry(void) {
    ID3D12Resource *upload, *input_buffer, *output, *read;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3DBlob *blob;
    void *mapped;
    // In words: vertices, bones and results of each dispatch.
    static const UINT places[2][3] = {{0, 256, 0}, {512 + 1, 768 + 4, 512 + 3}};
    static const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor.ShaderRegister = 1},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV},
    };
    static const D3D12_ROOT_SIGNATURE_DESC four = {4, params, 0, NULL, 0};
    (void)desc;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 8192, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, WORDS * 4, &input_buffer)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, WORDS * 4, &output)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, WORDS * 4, &read)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 1;
    if (FAILED(D3D12SerializeRootSignature(&four, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC info = {.pRootSignature = root, .CS = {skin_cs, sizeof(skin_cs)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &info, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 3;
    volatile UINT *words = mapped;
    for (UINT i = 0; i < WORDS; ++i)
        words[i] = 0x40e00000; // Seven, wherever nothing else goes.
    for (UINT d = 0; d < 2; ++d) {
        for (UINT i = 0; i < VERTICES; ++i)
            for (UINT j = 0; j < VERTEX; ++j)
                words[places[d][0] + i * VERTEX + j] = float_bits((float)(100 * d + 10 * i + j));
        for (UINT i = 0; i < 4; ++i) {
            const float bone[] = {(float)i, 1, 2, (float)(i + 1)};
            for (UINT j = 0; j < 4; ++j)
                words[places[d][1] + i * 4 + j] = float_bits(bone[j]);
        }
    }
    words[WORDS] = VERTICES;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, input_buffer, 0, upload, 0, WORDS * 4);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, output, 0, upload, WORDS * 2, 4);
    transition(list, input_buffer, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    transition(list, output, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    const UINT64 from = ID3D12Resource_GetGPUVirtualAddress(input_buffer), to = ID3D12Resource_GetGPUVirtualAddress(output);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 0, ID3D12Resource_GetGPUVirtualAddress(upload) + WORDS * 4);
    for (UINT d = 0; d < 2; ++d) {
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 1, from + places[d][0] * 4);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 2, from + places[d][1] * 4);
        ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 3, to + places[d][2] * 4);
        ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    }
    transition(list, output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, read, 0, output, 0, WORDS * 4);
    const UINT *results = finish(read);
    if (!results)
        return 4;
    static UINT wanted[WORDS];
    wanted[0] = 0x40e00000;
    for (UINT d = 0; d < 2; ++d)
        for (UINT i = 0; i < VERTICES; ++i)
            for (UINT j = 0; j < VERTEX; ++j) {
                const float value = (float)(100 * d + 10 * i + j), bone = (float)(i & 3);
                wanted[places[d][2] + i * VERTEX + j] =
                    float_bits(j == 0 ? value * 2 + bone : j == 1 ? value * (bone + 1) + 1 : value);
            }
    for (UINT i = 0; i < WORDS; ++i)
        if (results[i] != wanted[i])
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | results[i];
    return 0x51201009;
}
