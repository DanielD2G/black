// Several threads create pipelines, as an engine does behind the next area,
// while the first one draws each frame with what they already made. A thread
// reuses everything that it passed as soon as a creation returns.
#include "pipeline12.h"
#include "cs_empty.h"

#ifdef BLACK_TIMES
enum { EACH = 300, PADDING = 24 << 10 };
#else
enum { EACH = 40, PADDING = 512 };
#endif
enum { THREADS = 4, SIDE = 64, LARGEST = 32 << 10, MISMATCH = (int)0x887e0002, PIXEL = (int)0xffffbfdf };

typedef struct {
    D3D12_PIPELINE_STATE_SUBOBJECT_TYPE type;
    ID3D12RootSignature *root;
    D3D12_PIPELINE_STATE_SUBOBJECT_TYPE code;
    D3D12_SHADER_BYTECODE cs;
} __attribute__((aligned(8))) Stream;

static const float triangle[3][8] = {{-1, 1, 0, 1, 1, 1, 1, 1}, {3, 1, 0, 1, 1, 1, 1, 1}, {-1, -3, 0, 1, 1, 1, 1, 1}};
static ID3D12Device *device;
static ID3D12RootSignature *shared;
static ID3DBlob *signature;
static ID3D12PipelineState *volatile newest;
static BYTE keys[THREADS][EACH][32];
static volatile LONG failed, made, running = THREADS;
static UINT64 creating[THREADS];

static UINT64 now(void) {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return (UINT64)t.QuadPart;
}

static UINT64 micros(UINT64 ticks) {
    LARGE_INTEGER f;
    QueryPerformanceFrequency(&f);
    return ticks * 1000000 / (UINT64)f.QuadPart;
}

static void copy(void *to, const void *from, SIZE_T size) {
    for (SIZE_T i = 0; i < size; ++i)
        ((volatile BYTE *)to)[i] = ((const BYTE *)from)[i];
}

static void spoil(void *at, SIZE_T size) {
    for (SIZE_T i = 0; i < size; ++i)
        ((volatile BYTE *)at)[i] = 0xcc;
}

// The shader with one more part, which tells it apart and gives it a usual size.
static UINT padded(BYTE *out, const BYTE *code, UINT size, BYTE seed) {
    UINT count = *(const UINT *)(code + 28), total = size + 4 + 8 + PADDING;
    copy(out, code, 32);
    for (UINT i = 0; i < count; ++i)
        *(UINT *)(out + 32 + 4 * i) = *(const UINT *)(code + 32 + 4 * i) + 4;
    *(UINT *)(out + 32 + 4 * count) = size + 4;
    copy(out + 36 + 4 * count, code + 32 + 4 * count, size - 32 - 4 * count);
    copy(out + size + 4, "PRIV", 4);
    *(UINT *)(out + size + 8) = PADDING;
    for (UINT i = 0; i < PADDING; ++i)
        out[size + 12 + i] = (BYTE)(seed + i * 7);
    *(UINT *)(out + 24) = total;
    *(UINT *)(out + 28) = count + 1;
    return total;
}

typedef struct {
    D3D12_GRAPHICS_PIPELINE_STATE_DESC desc;
    D3D12_COMPUTE_PIPELINE_STATE_DESC compute;
    D3D12_INPUT_ELEMENT_DESC layout[2];
    char names[2][16];
    Stream stream;
    BYTE vs[LARGEST], ps[LARGEST], cs[LARGEST];
} Arguments;

// One of 384 states. None of them changes a white pixel over black.
static void vary(D3D12_GRAPHICS_PIPELINE_STATE_DESC *d, UINT i) {
    static const BYTE alpha[] = {D3D12_BLEND_ZERO, D3D12_BLEND_ONE, D3D12_BLEND_SRC_ALPHA, D3D12_BLEND_INV_SRC_ALPHA,
                                 D3D12_BLEND_DEST_ALPHA, D3D12_BLEND_INV_DEST_ALPHA};
    D3D12_RENDER_TARGET_BLEND_DESC *b = &d->BlendState.RenderTarget[0];
    b->BlendEnable = TRUE;
    b->DestBlend = (D3D12_BLEND)(D3D12_BLEND_ZERO + i % 8);
    b->DestBlendAlpha = (D3D12_BLEND)alpha[i / 8 % 6];
    b->BlendOp = i / 48 % 2 ? D3D12_BLEND_OP_SUBTRACT : D3D12_BLEND_OP_ADD;
    d->RasterizerState.FrontCounterClockwise = i / 96 % 2;
    d->RasterizerState.DepthClipEnable = i / 192 % 2;
}

static void describe(Arguments *a, UINT me, UINT i, ID3D12RootSignature *root) {
    // Threads ask for the same pipelines in pairs.
    const BYTE seed = (BYTE)(me / 2);
    copy(&a->desc, &desc, sizeof(desc));
    a->desc.pRootSignature = root;
    a->desc.VS = (D3D12_SHADER_BYTECODE){a->vs, padded(a->vs, vs12, sizeof(vs12), seed)};
    a->desc.PS = (D3D12_SHADER_BYTECODE){a->ps, padded(a->ps, ps12, sizeof(ps12), seed)};
    copy(a->layout, input, sizeof(input));
    copy(a->names[0], "POSITION", 9);
    copy(a->names[1], "COLOR", 6);
    a->layout[0].SemanticName = a->names[0];
    a->layout[1].SemanticName = a->names[1];
    a->desc.InputLayout.pInputElementDescs = a->layout;
    a->desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    vary(&a->desc, i);
    a->compute = (D3D12_COMPUTE_PIPELINE_STATE_DESC){.pRootSignature = root,
        .CS = {a->cs, padded(a->cs, cs_empty66, sizeof(cs_empty66), (BYTE)(seed * 16 + i % 8))}};
    a->stream = (Stream){D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root,
                         D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CS, a->compute.CS};
}

static HRESULT create(Arguments *a, UINT kind, ID3D12PipelineState **out) {
    if (kind == 1)
        return ID3D12Device_CreateComputePipelineState(device, &a->compute, &IID_ID3D12PipelineState, (void **)out);
    if (kind == 2) {
        ID3D12Device2 *second;
        D3D12_PIPELINE_STATE_STREAM_DESC stream = {sizeof(a->stream), &a->stream};
        if (FAILED(ID3D12Device_QueryInterface(device, &IID_ID3D12Device2, (void **)&second)))
            return E_NOINTERFACE;
        HRESULT hr = ID3D12Device2_CreatePipelineState(second, &stream, &IID_ID3D12PipelineState, (void **)out);
        ID3D12Device2_Release(second);
        return hr;
    }
    return ID3D12Device_CreateGraphicsPipelineState(device, &a->desc, &IID_ID3D12PipelineState, (void **)out);
}

#ifndef BLACK_TIMES
// A restored library has keys but no live pipelines. A miss and a wrong
// descriptor must leave the calling thread free to load the matching one.
static HRESULT reload(Arguments *a, ID3D12PipelineState **state) {
    ID3D12Device1 *d;
    ID3D12PipelineLibrary *lib;
    BYTE archive[256];
    if (FAILED(ID3D12Device_QueryInterface(device, &IID_ID3D12Device1, (void **)&d)) ||
        FAILED(ID3D12Device1_CreatePipelineLibrary(d, NULL, 0, &IID_ID3D12PipelineLibrary, (void **)&lib)) ||
        FAILED(ID3D12PipelineLibrary_StorePipeline(lib, L"draw", *state)))
        return E_FAIL;
    SIZE_T len = ID3D12PipelineLibrary_GetSerializedSize(lib);
    if (!len || len > sizeof(archive) || FAILED(ID3D12PipelineLibrary_Serialize(lib, archive, len)))
        return E_FAIL;
    ID3D12PipelineLibrary_Release(lib);
    ID3D12PipelineState_Release(*state);
    *state = (void *)1;
    if (FAILED(ID3D12Device1_CreatePipelineLibrary(d, archive, len, &IID_ID3D12PipelineLibrary, (void **)&lib)))
        return E_FAIL;
    REFIID id = &IID_ID3D12PipelineState;
    void **out = (void **)state;
    if (ID3D12PipelineLibrary_LoadGraphicsPipeline(lib, L"missing", &a->desc, id, out) != E_INVALIDARG || *state)
        return E_FAIL;
    a->desc.SampleMask ^= 1;
    if (ID3D12PipelineLibrary_LoadGraphicsPipeline(lib, L"draw", &a->desc, id, out) != E_INVALIDARG || *state)
        return E_FAIL;
    a->desc.SampleMask ^= 1;
    HRESULT hr = ID3D12PipelineLibrary_LoadGraphicsPipeline(lib, L"draw", &a->desc, id, out);
    ID3D12PipelineLibrary_Release(lib);
    ID3D12Device1_Release(d);
    return hr;
}

// What fails, and what asks for no object, leaves the thread and the others as they were.
static int refused(Arguments *a, UINT me, UINT i) {
    ID3D12PipelineState *state = (void *)1;
    describe(a, me, i, shared);
    if (create(a, 0, NULL) != S_FALSE)
        return 0;
    a->desc.CachedPSO = (D3D12_CACHED_PIPELINE_STATE){keys[me][i], 32};
    if (create(a, 0, &state) != S_OK || !state)
        return 0;
    ID3D12PipelineState_Release(state);
    a->desc.CachedPSO.CachedBlobSizeInBytes = 31;
    state = (void *)1;
    if (create(a, 0, &state) != MISMATCH || state)
        return 0;
    a->desc.CachedPSO.CachedBlobSizeInBytes = 32;
    // The key is one of this driver, but of another pipeline.
    vary(&a->desc, i + 1);
    if (create(a, 0, &state) != E_INVALIDARG || state)
        return 0;
    a->desc.CachedPSO.CachedBlobSizeInBytes = 0;
    a->desc.VS.BytecodeLength = 0;
    state = (void *)1;
    return create(a, 0, &state) == E_INVALIDARG && !state;
}
#endif

static int store_key(ID3D12PipelineState *state, BYTE *key) {
    ID3DBlob *blob;
    if (FAILED(ID3D12PipelineState_GetCachedBlob(state, &blob)) || ID3D10Blob_GetBufferSize(blob) != 32)
        return 0;
    copy(key, ID3D10Blob_GetBufferPointer(blob), 32);
    ID3D10Blob_Release(blob);
    return 1;
}

static DWORD WINAPI worker(void *arg) {
    const UINT me = (UINT)(uintptr_t)arg;
    Arguments *a = VirtualAlloc(NULL, sizeof(*a), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    for (UINT i = 0; a && i < EACH; ++i) {
        ID3D12PipelineState *state = NULL;
        ID3D12RootSignature *root = shared;
#ifdef BLACK_TIMES
        const UINT kind = 0;
#else
        const UINT kind = i % 5 < 3 ? i % 5 : 0;
#endif
        const int own = i % 4 == 3 && SUCCEEDED(ID3D12Device_CreateRootSignature(device, 0,
            ID3D10Blob_GetBufferPointer(signature), ID3D10Blob_GetBufferSize(signature), &IID_ID3D12RootSignature,
            (void **)&root));
        describe(a, me, i, root);
        const UINT64 start = now();
        HRESULT hr = create(a, kind, &state);
#ifndef BLACK_TIMES
        if (hr == S_OK && i % 5 == 3)
            hr = reload(a, &state);
#endif
        creating[me] += now() - start;
        spoil(a, sizeof(*a));
        if (own)
            ID3D12RootSignature_Release(root);
        if (hr != S_OK || !state || !store_key(state, keys[me][i])) {
            InterlockedIncrement(&failed);
            continue;
        }
        InterlockedIncrement(&made);
        if (!kind) // The first thread may draw with it until the end.
            newest = state;
        else
            ID3D12PipelineState_Release(state);
#ifndef BLACK_TIMES
        if (!kind && i % 10 == 5 && !refused(a, me, i))
            InterlockedIncrement(&failed);
#endif
    }
    InterlockedDecrement(&running);
    return a ? 0 : 1;
}

static HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 size, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC d = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(device, &heap, 0, &d, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static int same(const BYTE *a, const BYTE *b) {
    for (UINT i = 0; i < 32; ++i)
        if (a[i] != b[i])
            return 0;
    return 1;
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12Resource *target, *back, *corners;
    ID3D12DescriptorHeap *colors;
    const D3D12_COMMAND_QUEUE_DESC direct = {0};
    const D3D12_DESCRIPTOR_HEAP_DESC rt = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    HANDLE done = CreateEventW(NULL, FALSE, FALSE, NULL), threads[THREADS];
    void *mapped;
    if (!done || FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &rt, &IID_ID3D12DescriptorHeap, (void **)&colors)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &gpu, 0, &image, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                    &IID_ID3D12Resource, (void **)&target)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, SIDE * 256, D3D12_RESOURCE_STATE_COPY_DEST, &back)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(triangle), D3D12_RESOURCE_STATE_GENERIC_READ, &corners)) ||
        FAILED(ID3D12Resource_Map(corners, 0, NULL, &mapped)))
        return 1;
    copy(mapped, triangle, sizeof(triangle));
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &signature, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(signature),
            ID3D10Blob_GetBufferSize(signature), &IID_ID3D12RootSignature, (void **)&shared)))
        return 2;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(colors);
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);
    for (UINT i = 0; i < THREADS; ++i)
        if (!(threads[i] = CreateThread(NULL, 0, worker, (void *)(uintptr_t)i, 0, NULL)))
            return 3;

    const D3D12_VERTEX_BUFFER_VIEW view = {ID3D12Resource_GetGPUVirtualAddress(corners), sizeof(triangle), 32};
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT clip = {0, 0, SIDE, SIDE};
    const float black[4] = {0};
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = target}, to = {.pResource = back,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, 256}}};
    UINT64 frame = 0, longest = 0, waited = 0, calls = 0;
    for (int last = 0; !last;) {
        last = !running;
        // Each of these is a call to the dispatcher.
        for (UINT i = 0; i < 8; ++i) {
            ID3D12Fence *other;
            const UINT64 start = now();
            if (FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&other)))
                return 4;
            ID3D12Fence_Release(other);
            const UINT64 took = now() - start;
            longest = took > longest ? took : longest;
            waited += took;
            calls += 2;
        }
        ID3D12PipelineState *state = newest;
        if (!state) {
            Sleep(1);
            continue;
        }
        if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, state)))
            return 5;
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, shared);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &view);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
        transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 6;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, ++frame)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame, done)) ||
            WaitForSingleObject(done, 60000) != WAIT_OBJECT_0)
            return 7;
        if (FAILED(ID3D12Resource_Map(back, 0, NULL, &mapped)))
            return 8;
        for (UINT y = 0; y < SIDE; ++y)
            for (UINT x = 0; x < SIDE; ++x)
                if (((volatile int *)mapped)[y * 64 + x] != PIXEL)
                    return 0x9000000000 | (UINT64)y << 48 | ((volatile UINT *)mapped)[y * 64 + x];
        ID3D12Resource_Unmap(back, 0, NULL);
    }
    for (UINT i = 0; i < THREADS; ++i)
        if (WaitForSingleObject(threads[i], 60000) != WAIT_OBJECT_0)
            return 9;
    for (UINT i = 0; i < EACH; ++i)
        if (!same(keys[0][i], keys[1][i]) || !same(keys[2][i], keys[3][i]) || same(keys[0][i], keys[2][i]))
            return 10;
    if (failed)
        return 0xbad00000 | (UINT)failed;
#ifdef BLACK_TIMES
    // Microseconds of a creation and of the longest call, and nanoseconds of the mean call.
    UINT64 total = 0;
    for (UINT i = 0; i < THREADS; ++i)
        total += creating[i];
    return micros(total) / (THREADS * EACH) << 48 | micros(longest) << 24 | micros(waited * 1000) / calls;
#else
    (void)micros, (void)longest, (void)waited, (void)calls;
    return 0xc7ea0000 | (UINT)made;
#endif
}
