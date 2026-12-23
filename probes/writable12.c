// Targets that allow unordered access. Some never get such a view, some get it
// before anything uses them, and some between two command lists, while the device
// may still read them. All keep what they hold, wherever their memory is.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "cs_main.h"

enum { ROUNDS = 60, IMAGES = 24, SIDE = 16, HALF = SIDE / 2, PITCH = 256, SLICE = PITCH * SIDE, READS = 3 * IMAGES,
       MIPS = IMAGES, WRITES = 2 * IMAGES, OUTPUTS = 3 * IMAGES, TABLE = OUTPUTS + READS, VIEWS = TABLE + 1,
       STEPS = 4 * IMAGES, WORDS = 48, ROOM = (STEPS * WORDS + 511) / 512 * 512 };
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define READ D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
#define WRITE D3D12_RESOURCE_STATE_UNORDERED_ACCESS

static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence;
static HANDLE done;
static UINT64 serial, place;
static UINT step, target_step, seed = 7;
static ID3D12DescriptorHeap *views, *targets;
static ID3D12Heap *memory;
static ID3D12Resource *images[IMAGES], *outputs[READS], *upload, *readback;
static BYTE *input;
static UINT colors[IMAGES], small[IMAGES];
static struct {
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
} work[2];

// When the view comes: never, before the first use or after it.
static UINT when(UINT i) { return i % 3; }
static UINT levels(UINT i) { return i / 3 % 2 ? 3 : 1; }
static int placed(UINT i) { return i / 6 % 2; }

static UINT color(void) {
    return seed = seed * 1664525u + 1013904223u;
}

static UINT swapped(UINT c) {
    return (c & 0xff00ff00) | (c >> 16 & 255) | (c & 255) << 16;
}

static D3D12_CPU_DESCRIPTOR_HANDLE view(UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    h.ptr += (SIZE_T)index * step;
    return h;
}

static D3D12_CPU_DESCRIPTOR_HANDLE target(UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(targets);
    h.ptr += (SIZE_T)index * target_step;
    return h;
}

static HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static D3D12_RESOURCE_DESC describe(UINT mips, D3D12_RESOURCE_FLAGS flags) {
    return (D3D12_RESOURCE_DESC){.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = (UINT16)mips, .Format = RGBA, .SampleDesc = {1, 0},
        .Flags = flags | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *res, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static int make(UINT i) {
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = describe(levels(i), D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    const HRESULT made = placed(i) ?
        ID3D12Device_CreatePlacedResource(device, memory, i * place, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                          &IID_ID3D12Resource, (void **)&images[i]) :
        ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                             &IID_ID3D12Resource, (void **)&images[i]);
    if (FAILED(made))
        return 0;
    ID3D12Device_CreateRenderTargetView(device, images[i], NULL, target(i));
    ID3D12Device_CreateShaderResourceView(device, images[i], NULL, view(i));
    const D3D12_SHADER_RESOURCE_VIEW_DESC second = {.Format = RGBA, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Texture2D = {.MostDetailedMip = levels(i) - 1 ? 1 : 0, .MipLevels = 1}};
    ID3D12Device_CreateShaderResourceView(device, images[i], &second, view(MIPS + i));
    if (when(i) == 1)
        ID3D12Device_CreateUnorderedAccessView(device, images[i], NULL, NULL, view(WRITES + i));
    colors[i] = color();
    small[i] = color();
    return 1;
}

static void dispatch(ID3D12GraphicsCommandList *list, UINT *at, UINT from, UINT to, UINT groups) {
    UINT *words = (UINT *)(input + *at * WORDS);
    words[1] = from;
    words[9] = to;
    // Black resolves the indices of an aligned table itself. The shader has to do it here.
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, *at * WORDS + 2, 0);
    ID3D12GraphicsCommandList_Dispatch(list, groups, groups, 1);
    ++*at;
}

static int begin(UINT which, ID3D12PipelineState *pso, ID3D12RootSignature *root) {
    ID3D12GraphicsCommandList *list = work[which].list;
    if (FAILED(ID3D12CommandAllocator_Reset(work[which].pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, work[which].pool, pso)))
        return 0;
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
    table.ptr += (UINT64)TABLE * step;
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
    return 1;
}

static int run(UINT which) {
    if (FAILED(ID3D12GraphicsCommandList_Close(work[which].list)))
        return 0;
    ID3D12CommandList *list = (ID3D12CommandList *)work[which].list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &list);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, ++serial));
}

static int check(void) {
    void *mapped;
    if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, done)) ||
        WaitForSingleObject(done, 10000) != WAIT_OBJECT_0 || FAILED(ID3D12Resource_Map(readback, 0, NULL, &mapped)))
        return 0;
    int good = 1;
    for (UINT i = 0; i < READS; ++i) {
        const UINT image = i % IMAGES, mip = i / IMAGES == 2 && levels(image) > 1, side = mip ? HALF : SIDE;
        for (UINT p = 0; p < side * side; ++p) {
            const UINT x = p % side, y = p / side;
            UINT want = swapped(mip ? small[image] : colors[image]);
            // The second list wrote a quarter of these from the image before.
            if (i / IMAGES && !mip && when(image) && x < HALF && y < HALF)
                want = colors[image / 3 * 3];
            good &= *(const UINT *)((const BYTE *)mapped + i * SLICE + y * PITCH + x * 4) == want;
        }
    }
    ID3D12Resource_Unmap(readback, 0, NULL);
    return good;
}

static int round12(ID3D12PipelineState *pso, ID3D12RootSignature *root) {
    UINT at = 0;
    ID3D12GraphicsCommandList *list = work[0].list;
    if (!begin(0, pso, root))
        return 0;
    for (UINT i = 0; i < IMAGES; ++i) {
        if (!make(i))
            return 0;
        FLOAT c[4];
        for (UINT k = 0; k < 4; ++k)
            c[k] = (colors[i] >> 8 * k & 255) / 255.0f;
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, target(i), c, 0, NULL);
        if (levels(i) > 1) {
            BYTE *to = input + ROOM + i * SLICE;
            for (UINT p = 0; p < HALF * HALF; ++p)
                *(UINT *)(to + p / HALF * PITCH + p % HALF * 4) = small[i];
            const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {(UINT64)(to - input), {RGBA, HALF, HALF, 1, PITCH}}};
            const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = images[i], .SubresourceIndex = 1};
            transition(list, images[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST);
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
            transition(list, images[i], D3D12_RESOURCE_STATE_COPY_DEST, READ);
        } else {
            transition(list, images[i], D3D12_RESOURCE_STATE_RENDER_TARGET, READ);
        }
    }
    for (UINT i = 0; i < IMAGES; ++i)
        dispatch(list, &at, i, OUTPUTS + i, 2);
    if (!run(0))
        return 0;
    // Nobody waited for the first list, which reads these images.
    for (UINT i = 0; i < IMAGES; ++i)
        if (when(i) == 2)
            ID3D12Device_CreateUnorderedAccessView(device, images[i], NULL, NULL, view(WRITES + i));
    list = work[1].list;
    if (!begin(1, pso, root))
        return 0;
    for (UINT i = 0; i < IMAGES; ++i) {
        if (!when(i))
            continue;
        transition(list, images[i], READ, WRITE);
        dispatch(list, &at, i / 3 * 3, WRITES + i, 1);
        transition(list, images[i], WRITE, READ);
    }
    for (UINT i = 0; i < IMAGES; ++i) {
        dispatch(list, &at, i, OUTPUTS + IMAGES + i, 2);
        dispatch(list, &at, MIPS + i, OUTPUTS + 2 * IMAGES + i, levels(i) > 1 ? 1 : 2);
    }
    for (UINT i = 0; i < READS; ++i) {
        const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = outputs[i]};
        const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {i * SLICE, {RGBA, SIDE, SIDE, 1, PITCH}}};
        transition(list, outputs[i], WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        transition(list, outputs[i], D3D12_RESOURCE_STATE_COPY_SOURCE, WRITE);
    }
    const int good = run(1) && check();
    for (UINT i = 0; i < IMAGES; ++i)
        ID3D12Resource_Release(images[i]);
    return good;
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
    const D3D12_DESCRIPTOR_HEAP_DESC visible = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = VIEWS,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    const D3D12_DESCRIPTOR_HEAP_DESC drawn = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = IMAGES};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &visible, &IID_ID3D12DescriptorHeap, (void **)&views)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &drawn, &IID_ID3D12DescriptorHeap, (void **)&targets)))
        return 4;
    step = ID3D12Device_GetDescriptorHandleIncrementSize(device, visible.Type);
    target_step = ID3D12Device_GetDescriptorHandleIncrementSize(device, drawn.Type);
    const D3D12_RESOURCE_DESC largest = describe(3, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    place = ID3D12Device_GetResourceAllocationInfo(device, 0, 1, &largest).SizeInBytes;
    const D3D12_HEAP_DESC room = {.SizeInBytes = IMAGES * place, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    const D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Device_CreateHeap(device, &room, &IID_ID3D12Heap, (void **)&memory)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, ROOM + IMAGES * SLICE, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, READS * SLICE, D3D12_RESOURCE_STATE_COPY_DEST, &readback)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &none, (void **)&input)))
        return 5;
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator, (void **)&work[i].pool)) ||
            FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, work[i].pool, NULL,
                &IID_ID3D12GraphicsCommandList, (void **)&work[i].list)) ||
            FAILED(ID3D12GraphicsCommandList_Close(work[i].list)))
            return 6;
    for (UINT i = 0; i < READS; ++i) {
        const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
        const D3D12_RESOURCE_DESC desc = describe(1, 0);
        if (FAILED(ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, WRITE, NULL, &IID_ID3D12Resource,
                                                        (void **)&outputs[i])))
            return 7;
        ID3D12Device_CreateUnorderedAccessView(device, outputs[i], NULL, NULL, view(OUTPUTS + i));
    }
    const D3D12_SHADER_RESOURCE_VIEW_DESC table = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.NumElements = STEPS * WORDS / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    ID3D12Device_CreateShaderResourceView(device, upload, &table, view(TABLE));
    return 0;
}

uint64_t entry(void) {
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    const UINT failed = open(&root, &pso);
    if (failed)
        return failed;
    for (UINT r = 0; r < ROUNDS; ++r)
        if (!round12(pso, root))
            return 0xbad00000 | r;
    return 0x3817ab00 | ROUNDS;
}
