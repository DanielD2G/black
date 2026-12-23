// An engine that copies its views to a new part of the heap in every frame.
// Images come and go meanwhile, and a new one can take the place of an old one.
// Every frame reads some of them and checks which image each index selected.
// Odd images stay in the common state and get other colors after shaders have read
// them. Only the copy tells then that they have to be made readable again.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "cs_main.h"

#ifndef HEAP
#define HEAP 200000
#endif
enum { FRAMES = 2, ROUNDS = 240, IMAGES = 48, CELLS = 24, SIDE = 8, PARTS = 11, EXTRA = 700, PITCH = 256,
       IMAGE_BYTES = PITCH * SIDE, PART = 2 * CELLS + 1 + EXTRA, STEADY = HEAP - 3 * IMAGES,
       TABLE_BYTES = CELLS * 48, TABLE_ROOM = (TABLE_BYTES + 511) / 512 * 512, RAW_BYTES = 1 << 20 };
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM

static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence;
static HANDLE done;
static UINT64 serial;
static UINT step, seed = 1;
static ID3D12DescriptorHeap *visible, *stage;
static ID3D12Resource *images[IMAGES], *outputs[FRAMES][CELLS], *raw;
static UINT colors[IMAGES], pending[IMAGES];
static struct {
    ID3D12CommandAllocator *pool, *early_pool;
    ID3D12GraphicsCommandList *list, *early;
    ID3D12Resource *upload, *readback;
    BYTE *input;
    UINT expected[CELLS], used;
    UINT64 serial;
} frames[FRAMES];

static UINT dice(UINT n) {
    seed = seed * 1664525u + 1013904223u;
    return (seed >> 8) % n;
}

static UINT swapped(UINT c) {
    return (c & 0xff00ff00) | (c >> 16 & 255) | (c & 255) << 16;
}

static D3D12_CPU_DESCRIPTOR_HANDLE at(ID3D12DescriptorHeap *heap, UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    h.ptr += (SIZE_T)index * step;
    return h;
}

static void copy(UINT to, UINT from, UINT n) {
    ID3D12Device_CopyDescriptorsSimple(device, n, at(visible, to), at(stage, from), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
}

static int wait(UINT64 value) {
    return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, done)) &&
           WaitForSingleObject(done, 10000) == WAIT_OBJECT_0;
}

static HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT image(int output, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = RGBA, .SampleDesc = {1, 0},
        .Flags = output ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : 0};
    return ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                (void **)out);
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *res, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void paint(UINT i) {
    colors[i] = seed = seed * 1664525u + 1013904223u;
    pending[i] = 1;
}

// The new image exists before the old one goes, or it can take its place.
static int replace(UINT i, int first) {
    ID3D12Resource *old = images[i];
    if (!first && old)
        ID3D12Resource_Release(old);
    if (FAILED(image(0, i % 2 ? D3D12_RESOURCE_STATE_COMMON : D3D12_RESOURCE_STATE_COPY_DEST, &images[i])))
        return 0;
    if (first && old)
        ID3D12Resource_Release(old);
    paint(i);
    ID3D12Device_CreateShaderResourceView(device, images[i], NULL, at(stage, i));
    // Three indices named the old image, and the program uses only two again.
    copy(STEADY + i, i, 1);
    copy(STEADY + IMAGES + i, i, 1);
    return 1;
}

static int check(UINT f) {
    void *mapped;
    if (!frames[f].used)
        return 1;
    if (!wait(frames[f].serial) || FAILED(ID3D12Resource_Map(frames[f].readback, 0, NULL, &mapped)))
        return 0;
    int good = 1;
    for (UINT i = 0; i < CELLS; ++i)
        for (UINT p = 0; p < SIDE * SIDE; ++p)
            good &= *(const UINT *)((const BYTE *)mapped + i * IMAGE_BYTES + p / SIDE * PITCH + p % SIDE * 4) ==
                    swapped(frames[f].expected[i]);
    ID3D12Resource_Unmap(frames[f].readback, 0, NULL);
    return good;
}

static int round12(UINT r, ID3D12PipelineState *pso, ID3D12RootSignature *root) {
    const UINT f = r % FRAMES, base = r % PARTS * (PART + 1031) % (STEADY - PART);
    ID3D12GraphicsCommandList *list = frames[f].list, *early = frames[f].early;
    if (!check(f))
        return 0;
    if (r % 3 == 0) {
        if (serial && !wait(serial))
            return 0;
        for (UINT i = 0; i < 1 + r % 5; ++i)
            if (!replace(dice(IMAGES), r % 2))
                return 0;
    }
    for (UINT i = 0; i < r % 4; ++i)
        paint(dice(IMAGES) | 1);
    if (FAILED(ID3D12CommandAllocator_Reset(frames[f].pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, frames[f].pool, pso)) ||
        FAILED(ID3D12CommandAllocator_Reset(frames[f].early_pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(early, frames[f].early_pool, NULL)))
        return 0;
    for (UINT i = 0; i < IMAGES; ++i) {
        if (!pending[i])
            continue;
        pending[i] = 0;
        BYTE *to = frames[f].input + TABLE_ROOM + i * IMAGE_BYTES;
        for (UINT p = 0; p < SIDE * SIDE; ++p)
            *(UINT *)(to + p / SIDE * PITCH + p % SIDE * 4) = colors[i];
        const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = frames[f].upload,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {(UINT64)(to - frames[f].input), {RGBA, SIDE, SIDE, 1, PITCH}}};
        const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = images[i]};
        ID3D12GraphicsCommandList_CopyTextureRegion(i % 2 ? early : list, &dst, 0, 0, 0, &src, NULL);
        if (i % 2 == 0)
            transition(list, images[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    }
    // Views that no other frame has, which push the ones of old frames out.
    for (UINT i = 0; i < EXTRA; ++i) {
        const D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_TYPELESS,
            .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {.FirstElement = dice(RAW_BYTES / 32) * 4, .NumElements = 4 + dice(1000) * 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
        ID3D12Device_CreateShaderResourceView(device, raw, &view, at(visible, base + 2 * CELLS + 1 + i));
    }
    copy(base, IMAGES + FRAMES * CELLS + f, 1);
    for (UINT i = 0; i < CELLS; ++i) {
        const UINT pick = dice(IMAGES), way = dice(4);
        UINT *words = (UINT *)(frames[f].input + i * 48);
        copy(base + 1 + CELLS + i, IMAGES + f * CELLS + i, 1);
        copy(base + 1 + i, pick, 1);
        frames[f].expected[i] = colors[pick];
        words[1] = way < 2 ? base + 1 + i : STEADY + (way - 2) * IMAGES + pick;
        words[9] = base + 1 + CELLS + i;
    }
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
    table.ptr += (UINT64)base * step;
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
    for (UINT i = 0; i < CELLS; ++i) {
        // Black resolves the indices of an aligned table itself. The shader has to do it here.
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, i * 48 + 2, 0);
        ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    }
    for (UINT i = 0; i < CELLS; ++i) {
        const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = outputs[f][i]};
        const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = frames[f].readback,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {i * IMAGE_BYTES, {RGBA, SIDE, SIDE, 1, PITCH}}};
        transition(list, outputs[f][i], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        transition(list, outputs[f][i], D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
    if (FAILED(ID3D12GraphicsCommandList_Close(early)) || FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    // The images decay to the common state between the two calls.
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)early, (ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists + 1);
    frames[f].used = 1;
    frames[f].serial = ++serial;
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, serial));
}

static UINT open(ID3D12RootSignature **root, ID3D12PipelineState **pso) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        !(done = CreateEventW(NULL, FALSE, FALSE, NULL)))
        return 1;
    const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
    const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 1}}};
    const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 2, .pParameters = params,
        .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED};
    ID3DBlob *blob;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)root)))
        return 2;
    ID3D10Blob_Release(blob);
    const D3D12_COMPUTE_PIPELINE_STATE_DESC compute = {.pRootSignature = *root, .CS = {cs_main66, sizeof(cs_main66)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(device, &compute, &IID_ID3D12PipelineState, (void **)pso)))
        return 3;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = HEAP,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &heap, &IID_ID3D12DescriptorHeap, (void **)&visible)))
        return 4;
    heap.NumDescriptors = IMAGES + FRAMES * CELLS + FRAMES;
    heap.Flags = 0;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &heap, &IID_ID3D12DescriptorHeap, (void **)&stage)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, RAW_BYTES, D3D12_RESOURCE_STATE_COMMON, &raw)))
        return 5;
    step = ID3D12Device_GetDescriptorHandleIncrementSize(device, heap.Type);
    for (UINT f = 0; f < FRAMES; ++f) {
        const D3D12_RANGE none = {0, 0};
        if (FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator, (void **)&frames[f].pool)) ||
            FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, frames[f].pool, NULL,
                &IID_ID3D12GraphicsCommandList, (void **)&frames[f].list)) ||
            FAILED(ID3D12GraphicsCommandList_Close(frames[f].list)) ||
            FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator,
                (void **)&frames[f].early_pool)) ||
            FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, frames[f].early_pool, NULL,
                &IID_ID3D12GraphicsCommandList, (void **)&frames[f].early)) ||
            FAILED(ID3D12GraphicsCommandList_Close(frames[f].early)) ||
            FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, TABLE_ROOM + IMAGES * IMAGE_BYTES,
                          D3D12_RESOURCE_STATE_GENERIC_READ, &frames[f].upload)) ||
            FAILED(buffer(D3D12_HEAP_TYPE_READBACK, CELLS * IMAGE_BYTES, D3D12_RESOURCE_STATE_COPY_DEST, &frames[f].readback)) ||
            FAILED(ID3D12Resource_Map(frames[f].upload, 0, &none, (void **)&frames[f].input)))
            return 6;
        for (UINT i = 0; i < CELLS; ++i) {
            if (FAILED(image(1, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &outputs[f][i])))
                return 7;
            ID3D12Device_CreateUnorderedAccessView(device, outputs[f][i], NULL, NULL, at(stage, IMAGES + f * CELLS + i));
        }
        const D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_TYPELESS,
            .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {.NumElements = TABLE_BYTES / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
        ID3D12Device_CreateShaderResourceView(device, frames[f].upload, &view, at(stage, IMAGES + FRAMES * CELLS + f));
    }
    for (UINT i = 0; i < IMAGES; ++i) {
        if (!replace(i, 0))
            return 8;
        copy(STEADY + 2 * IMAGES + i, i, 1);
    }
    return 0;
}

uint64_t entry(void) {
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    const UINT failed = open(&root, &pso);
    if (failed)
        return failed;
    for (UINT r = 0; r < ROUNDS; ++r)
        if (!round12(r, pso, root))
            return 0xbad00000 | r;
    for (UINT f = 0; f < FRAMES; ++f)
        if (!check(f))
            return 0xbad10000 | f;
    return 0xc0b1e500 | ROUNDS;
}
