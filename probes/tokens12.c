#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

// Shader Model 5.1 bytecode with register spaces, which only the general
// converter accepts:
//     cbuffer Offsets : register(b5, space1) { uint4 rows[2]; };
//     RWByteAddressBuffer output : register(u3, space2);
//     [numthreads(16, 1, 1)] void main(uint x : SV_DispatchThreadID) {
//         output.Store(x * 4, x * rows[x & 1].y + rows[1].z);
//     }
enum { THREADS = 16, BYTES = THREADS * 4, PLACE = 256 };
#define CHUNK(a, b, c, d) ((UINT)(a) | (UINT)(b) << 8 | (UINT)(c) << 16 | (UINT)(d) << 24)
static const UINT tokens[] = {
    0x00050051, 0,                                              // cs_5_1, length
    0x0100086a,                                                 // dcl_globalFlags refactoringAllowed
    0x07000859, 0x00308e46, 0, 5, 5, 2, 1,                      // dcl_constantbuffer CB0[5:5][2], dynamicIndexed, space=1
    0x0600009d, 0x0031ee46, 0, 3, 3, 2,                         // dcl_uav_raw U0[3:3], space=2
    0x0200005f, 0x00020012,                                     // dcl_input vThreadID.x
    0x02000068, 1,                                              // dcl_temps 1
    0x0400009b, THREADS, 1, 1,                                  // dcl_thread_group
    0x06000001, 0x00100012, 0, 0x0002000a, 0x00004001, 1,       // and r0.x, vThreadID.x, 1
    0x0d000023, 0x00100012, 0, 0x0002000a, 0x2030801a, 0, 5, 0x0010000a, 0, 0x0030802a, 0, 5, 1,
                                                                // imad r0.x, vThreadID.x, CB0[5][r0.x].y, CB0[5][1].z
    0x06000029, 0x00100022, 0, 0x0002000a, 0x00004001, 2,       // ishl r0.y, vThreadID.x, 2
    0x080000a6, 0x0021e012, 0, 3, 0x0010001a, 0, 0x0010000a, 0, // store_raw U0[3].x, r0.y, r0.x
    0x0100003e,                                                 // ret
};
enum { WORDS = sizeof(tokens) / 4, HEAD = 11, EMPTY = 4, TOTAL = HEAD + 2 * EMPTY + 2 + WORDS };
static const UINT rows[2][4] = {{90, 7, 91, 92}, {93, 11, 1000, 94}};

static void container(UINT *out) {
    const UINT head[HEAD] = {CHUNK('D', 'X', 'B', 'C'), 0, 0, 0, 0, 1, TOTAL * 4, 3,
                             HEAD * 4, (HEAD + EMPTY) * 4, (HEAD + 2 * EMPTY) * 4};
    const UINT parts[] = {CHUNK('I', 'S', 'G', 'N'), 8, 0, 8, CHUNK('O', 'S', 'G', 'N'), 8, 0, 8,
                          CHUNK('S', 'H', 'E', 'X'), sizeof(tokens)};
    for (UINT i = 0; i < HEAD; ++i)
        out[i] = head[i];
    for (UINT i = 0; i < sizeof(parts) / 4; ++i)
        out[HEAD + i] = parts[i];
    for (UINT i = 0; i < WORDS; ++i)
        out[HEAD + sizeof(parts) / 4 + i] = tokens[i];
    out[HEAD + sizeof(parts) / 4 + 1] = WORDS;
}

static HRESULT buffer(ID3D12Device *dev, D3D12_HEAP_TYPE type, UINT flags, D3D12_RESOURCE_STATES state,
                      ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 65536, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    static UINT shader[TOTAL];
    container(shader);
    ID3D12Device *dev;
    ID3D12Resource *constants, *output, *readback;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(buffer(dev, D3D12_HEAP_TYPE_UPLOAD, 0, D3D12_RESOURCE_STATE_GENERIC_READ, &constants)) ||
        FAILED(buffer(dev, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                      D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &output)) ||
        FAILED(buffer(dev, D3D12_HEAP_TYPE_READBACK, 0, D3D12_RESOURCE_STATE_COPY_DEST, &readback)))
        return 1;
    UINT *words;
    if (FAILED(ID3D12Resource_Map(constants, 0, NULL, (void **)&words)))
        return 2;
    for (UINT i = 0; i < 8; ++i)
        words[PLACE / 4 + i] = rows[i / 4][i % 4];
    ID3D12Resource_Unmap(constants, 0, NULL);

    const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {5, 1}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV, .Descriptor = {3, 2}}};
    const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 2, .pParameters = params};
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC desc = {.pRootSignature = root, .CS = {shader, sizeof(shader)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 4;

    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, pipeline, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 5;
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 0, ID3D12Resource_GetGPUVirtualAddress(constants) + PLACE);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 1, ID3D12Resource_GetGPUVirtualAddress(output));
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    const D3D12_RESOURCE_BARRIER copy = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {output, 0, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &copy);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 0, output, 0, BYTES);
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 6;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&words)))
        return 7;
    UINT good = 0;
    for (UINT x = 0; x < THREADS; ++x)
        good += words[x] == x * rows[x & 1][1] + rows[1][2];
    return 0x51120000u | good;
}
