#include "resourcecases12.h"
#include "cs_main.h"

// Images reached only through indices into the descriptor heap. Nothing names
// them when a shader runs, so the state that the barriers announced and who owns
// a piece of a shared heap decide what the shader finds.
enum { WIDTH = 64, HEIGHT = 32, PIXELS = WIDTH * HEIGHT, BYTES = PIXELS * 4, RUNS = 8, RAW = 7, SLOTS = 8 };
#define WRITE D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define READ D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM

static ID3D12DescriptorHeap *heap;
static ID3D12Resource *upload, *read;
static UINT64 step;
static UINT runs, *words;

static D3D12_CPU_DESCRIPTOR_HANDLE slot(UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += (SIZE_T)index *
        ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    return at;
}

// Every image has two descriptors: an even one to read and an odd one to write.
static ID3D12Resource *sized(ID3D12Heap *memory, UINT index, UINT height, UINT mips, D3D12_RESOURCE_STATES state, int write) {
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = WIDTH, .Height = height,
        .DepthOrArraySize = 1, .MipLevels = mips, .Format = RGBA, .SampleDesc = {1, 0},
        .Flags = write ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : 0};
    ID3D12Resource *r;
    if (FAILED(memory ? ID3D12Device_CreatePlacedResource(device, memory, 0, &desc, state, NULL,
                                                         &IID_ID3D12Resource, (void **)&r)
                      : ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL,
                                                            &IID_ID3D12Resource, (void **)&r)))
        return NULL;
    ID3D12Device_CreateShaderResourceView(device, r, NULL, slot(2 * index));
    if (write)
        ID3D12Device_CreateUnorderedAccessView(device, r, NULL, NULL, slot(2 * index + 1));
    return r;
}

static ID3D12Resource *image(ID3D12Heap *memory, UINT index, UINT mips, D3D12_RESOURCE_STATES state, int write) {
    return sized(memory, index, HEIGHT, mips, state, write);
}

static UINT pattern(UINT which, UINT i) { return (i * 0x01030507u) ^ (which * 0x11224488u) ^ 0x80402010u; }

static UINT swapped(UINT v) { return (v & 0xff00ff00) | (v >> 16 & 255) | (v & 255) << 16; }

static void fill(ID3D12Resource *r, UINT mip, UINT which) {
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {PAGE + which * BYTES, {RGBA, WIDTH >> mip, HEIGHT >> mip, 1, WIDTH * 4}}};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = r, .SubresourceIndex = mip};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
}

static void keep(ID3D12Resource *r, UINT at) {
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = r};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {at * BYTES, {RGBA, WIDTH, HEIGHT, 1, WIDTH * 4}}};
    transition(r, WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    transition(r, D3D12_RESOURCE_STATE_COPY_SOURCE, WRITE);
}

// Copies one image to another with red and blue exchanged.
static void run(UINT from, UINT to) {
    UINT at = 16 * runs++;
    words[at + 1] = 2 * from;
    words[at + 9] = 2 * to + 1;
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, at * 4, 0);
    ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8, HEIGHT / 8, 1);
}

static void hand(ID3D12Resource *a, ID3D12Resource *b) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING, .Aliasing = {a, b}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void written(ID3D12Resource *r) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV.pResource = r};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static int check(UINT at, UINT which, int swap) {
    UINT *p, bad = 0;
    if (FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&p)))
        return 0;
    for (UINT i = 0; i < PIXELS; i++) {
        UINT want = pattern(which, i);
        bad += p[at * PIXELS + i] != (swap ? swapped(want) : want);
    }
    ID3D12Resource_Unmap(read, 0, NULL);
    return !bad;
}

static ID3D12RootSignature *root;
static ID3D12PipelineState *pipeline;

static void setup(void) {
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    table.ptr += 2 * RAW *
        ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
}

static int next(void) {
    if (!submit(++step) || FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 0;
    runs = 0;
    setup();
    return 1;
}

uint64_t entry(void) {
    static const D3D12_DESCRIPTOR_RANGE raw = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
    static const D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &raw}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 1}},
    };
    static const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 2, .pParameters = params,
        .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED};
    const D3D12_DESCRIPTOR_HEAP_DESC views = {D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 2 * SLOTS,
        D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 0};
    const D3D12_HEAP_DESC hd = {.SizeInBytes = PAGE, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    ID3D12Heap *memory;
    if (!start() || !(root = root_signature(&signature)) || !staging(D3D12_HEAP_TYPE_UPLOAD, 2, &upload) ||
        !staging(D3D12_HEAP_TYPE_READBACK, 1, &read) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateHeap(device, &hd, &IID_ID3D12Heap, (void **)&memory)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&words)))
        return 1;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {.pRootSignature = root, .CS = {cs_main66, sizeof(cs_main66)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(device, &pso, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    for (UINT which = 0; which < RUNS; which++)
        for (UINT i = 0; i < PIXELS; i++)
            words[(PAGE + which * BYTES) / 4 + i] = pattern(which, i);
    const D3D12_SHADER_RESOURCE_VIEW_DESC bytes = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.NumElements = 1024, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    ID3D12Device_CreateShaderResourceView(device, upload, &bytes, slot(2 * RAW));

    ID3D12Resource *source = image(NULL, 0, 1, D3D12_RESOURCE_STATE_COPY_DEST, 0);
    ID3D12Resource *other = image(NULL, 1, 1, D3D12_RESOURCE_STATE_COPY_DEST, 0);
    ID3D12Resource *out = image(NULL, 2, 1, WRITE, 1);
    ID3D12Resource *b = image(memory, 3, 1, WRITE, 1);
    // Black keeps one image for equal textures, so this one is taller.
    ID3D12Resource *a = sized(memory, 4, 2 * HEIGHT, 1, WRITE, 1);
    if (!source || !other || !out || !a || !b)
        return 3;

    // An index that names no view selects the shader form that follows the whole
    // heap for the rest of this pipeline's life.
    setup();
    run(6, 2);
    written(out);

    // An image that gets its memory back is written before its layout is known.
    // Another image changing state must not make it start over.
    hand(NULL, b);
    fill(source, 0, 0);
    transition(source, D3D12_RESOURCE_STATE_COPY_DEST, READ);
    run(0, 3);
    hand(b, a);
    run(0, 4);
    hand(a, b);
    run(0, 3);
    written(b);
    fill(other, 0, 1);
    transition(other, D3D12_RESOURCE_STATE_COPY_DEST, READ);
    transition(b, WRITE, READ);
    run(3, 2);
    transition(b, READ, WRITE);
    keep(out, 0);
    if (!next() || !check(0, 0, 0))
        return 0xe1;

    // A new image on the same memory owns nothing until a barrier says so.
    run(1, 3);
    if (!next())
        return 4;
    ID3D12Resource_Release(a);
    if (!(a = sized(memory, 4, 2 * HEIGHT, 1, WRITE, 1)))
        return 5;
    transition(b, WRITE, READ);
    run(3, 2);
    transition(b, READ, WRITE);
    keep(out, 1);
    if (!next() || !check(1, 1, 0))
        return 0xe2;

    // Its first barrier names no image at all.
    hand(NULL, NULL);
    run(0, 4);
    transition(a, WRITE, READ);
    run(4, 2);
    transition(a, READ, WRITE);
    keep(out, 2);
    if (!next() || !check(2, 0, 0))
        return 0xe3;

    // The whole image leaves the shaders and each level comes back on its own.
    ID3D12Resource *levels = image(NULL, 5, 2, D3D12_RESOURCE_STATE_COPY_DEST, 0);
    if (!levels)
        return 6;
    fill(levels, 0, 2);
    fill(levels, 1, 2);
    transition(levels, D3D12_RESOURCE_STATE_COPY_DEST, READ);
    run(5, 2);
    transition(levels, READ, D3D12_RESOURCE_STATE_COPY_DEST);
    fill(levels, 0, 3);
    fill(levels, 1, 3);
    for (UINT mip = 0; mip < 2; mip++) {
        D3D12_RESOURCE_BARRIER one = {.Transition = {levels, mip, D3D12_RESOURCE_STATE_COPY_DEST, READ}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &one);
    }
    written(out);
    run(5, 2);
    keep(out, 3);
    if (!next() || !check(3, 3, 1))
        return 0xe4;

    // A write after a read through the heap waits for the reader.
    for (UINT i = 0; i < 8; i++) {
        run(1, 3);
        transition(b, WRITE, READ);
        run(3, 2);
        transition(b, READ, WRITE);
        run(0, 3);
        written(b);
        written(out);
    }
    keep(out, 4);
    if (!next() || !check(4, 1, 0))
        return 0xe5;

    ID3D12Resource *all[] = {source, other, out, a, b, levels, upload, read};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 7;
    for (UINT i = 0; i < sizeof(all) / sizeof(*all); i++)
        ID3D12Resource_Release(all[i]);
    ID3D12Heap_Release(memory);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    return finish(0x4e512a1b);
}
