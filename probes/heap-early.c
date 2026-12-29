// A program fills its shader visible heap while the device still runs earlier
// frames, changes its mind about some of the descriptors, and only then submits.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "cs_scalar.h"

enum { WIDTH = 64, HEIGHT = 32, SOURCES = 8, ITEMS = 8, FRAMES = 48, FLIGHT = 3, REGION = 256, ROW = 256, LINE = 512,
       INDEX_WORDS = 32, TABLE = FLIGHT * REGION };
#define FAIL(code) return 0xbad00000u + (code)

static ID3D12Device *dev;
static ID3D12Resource *src[SOURCES], *dst[ITEMS], *upload, *readback;

static HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 bytes, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT texture(int input, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = WIDTH,
        .Height = HEIGHT, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = input ? DXGI_FORMAT_R8G8B8A8_UNORM : DXGI_FORMAT_R32_FLOAT, .SampleDesc = {1, 0},
        .Flags = input ? 0 : D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        input ? D3D12_RESOURCE_STATE_COPY_DEST : D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        NULL, &IID_ID3D12Resource, (void **)out);
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *r, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static UINT level(UINT image) { return 11 + 31 * image; }
// The image that an item reads: half of them get another one before the submission.
static UINT choice(UINT frame, UINT item, int late) {
    return (frame * 3 + item * 5 + (late && item % 2 ? 1 + frame % 3 : 0)) % SOURCES;
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pools[FLIGHT];
    ID3D12GraphicsCommandList *list;
    ID3D12DescriptorHeap *visible, *staging;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3D12Fence *fence;
    ID3DBlob *blob;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        FAIL(1);
    for (UINT i = 0; i < FLIGHT; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)&pools[i])))
            FAIL(2);
    const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {1, 1}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 1}}};
    const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 2, .pParameters = params,
        .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED};
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        FAIL(3);
    const D3D12_COMPUTE_PIPELINE_STATE_DESC state = {.pRootSignature = root, .CS = {cs_scalar66, sizeof(cs_scalar66)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &state, &IID_ID3D12PipelineState, (void **)&pipeline)))
        FAIL(4);
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = TABLE,
                                       .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&visible)))
        FAIL(5);
    heap.NumDescriptors = SOURCES + ITEMS;
    heap.Flags = 0;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&staging)))
        FAIL(6);
    const UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
    const D3D12_CPU_DESCRIPTOR_HANDLE to = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(visible);
    const D3D12_CPU_DESCRIPTOR_HANDLE from = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(staging);
    const UINT64 texels = FLIGHT * INDEX_WORDS * ITEMS * 4;
    if (FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 65536 + SOURCES * ROW * HEIGHT, &upload)) || texels > 65536 ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, FLIGHT * ITEMS * LINE, &readback)))
        FAIL(7);
    BYTE *input, *output;
    const D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, (void **)&input)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&output)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[0], pipeline,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        FAIL(8);
    for (UINT i = 0; i < SOURCES; ++i) {
        if (FAILED(texture(1, &src[i])))
            FAIL(9);
        for (UINT n = 0; n < ROW * HEIGHT / 4; ++n)
            ((UINT *)(input + 65536 + i * ROW * HEIGHT))[n] = level(i);
        const D3D12_TEXTURE_COPY_LOCATION a = {.pResource = src[i], .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX},
            b = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                 .PlacedFootprint = {65536 + i * ROW * HEIGHT, {DXGI_FORMAT_R8G8B8A8_UNORM, WIDTH, HEIGHT, 1, ROW}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &a, 0, 0, 0, &b, NULL);
        transition(list, src[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        ID3D12Device_CreateShaderResourceView(dev, src[i], NULL, (D3D12_CPU_DESCRIPTOR_HANDLE){from.ptr + i * stride});
    }
    for (UINT i = 0; i < ITEMS; ++i) {
        if (FAILED(texture(0, &dst[i])))
            FAIL(10);
        ID3D12Device_CreateUnorderedAccessView(dev, dst[i], NULL, NULL,
            (D3D12_CPU_DESCRIPTOR_HANDLE){from.ptr + (SOURCES + i) * stride});
    }
    UINT verified = 0;
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    for (UINT frame = 0; frame < FRAMES + FLIGHT; ++frame) {
        const UINT slot = frame % FLIGHT;
        if (frame >= FLIGHT) {
            const UINT done = frame - FLIGHT;
            if (ID3D12Fence_GetCompletedValue(fence) < done + 1 &&
                (FAILED(ID3D12Fence_SetEventOnCompletion(fence, done + 1, event)) ||
                 WaitForSingleObject(event, 5000) != WAIT_OBJECT_0))
                FAIL(11);
            for (UINT i = 0; i < ITEMS; ++i) {
                const float want = level(choice(done, i, 1)) / 255.0f * 4 - 2;
                const float *row = (const float *)(output + (slot * ITEMS + i) * LINE);
                for (UINT x = 0; x < WIDTH; ++x, ++verified)
                    if (row[x] - want > 0.001f || want - row[x] > 0.001f)
                        return 0xbad10000u | done << 8 | i;
            }
        }
        if (frame >= FRAMES)
            continue;
        if (frame && (FAILED(ID3D12CommandAllocator_Reset(pools[slot])) ||
                      FAILED(ID3D12GraphicsCommandList_Reset(list, pools[slot], pipeline))))
            FAIL(12);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
        ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 0,
            ID3D12Resource_GetGPUVirtualAddress(upload) + slot * INDEX_WORDS * ITEMS * 4);
        UINT *indices = (UINT *)input + slot * INDEX_WORDS * ITEMS;
        for (int late = 0; late < 2; ++late) {
            for (UINT i = 0; i < ITEMS; ++i) {
                const UINT at = slot * REGION + 2 * i;
                D3D12_CPU_DESCRIPTOR_HANDLE a = {to.ptr + at * stride}, b = {from.ptr + choice(frame, i, late) * stride};
                ID3D12Device_CopyDescriptorsSimple(dev, 1, a, b, heap.Type);
                if (late)
                    continue;
                a.ptr += stride;
                b.ptr = from.ptr + (SOURCES + i) * stride;
                ID3D12Device_CopyDescriptorsSimple(dev, 1, a, b, heap.Type);
                indices[INDEX_WORDS * i + 1] = at;
                indices[INDEX_WORDS * i + 9] = at + 1;
                ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, INDEX_WORDS * 4 * i, 0);
                ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8, HEIGHT / 8, 1);
            }
            // Time enough for someone who looks at the heap before it is final.
            Sleep(2);
        }
        for (UINT i = 0; i < ITEMS; ++i) {
            const D3D12_TEXTURE_COPY_LOCATION a = {.pResource = readback,
                    .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    .PlacedFootprint = {(UINT64)(slot * ITEMS + i) * LINE, {DXGI_FORMAT_R32_FLOAT, WIDTH, 1, 1, ROW}}},
                b = {.pResource = dst[i], .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
            const D3D12_BOX box = {0, i, 0, WIDTH, i + 1, 1};
            transition(list, dst[i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &a, 0, 0, 0, &b, &box);
            transition(list, dst[i], D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        }
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            FAIL(13);
        ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)))
            FAIL(14);
    }
    return 0x4ea70000u | verified;
}
