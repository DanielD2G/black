#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_LAB
#include <dxgi1_5.h>
#endif

#if defined(BLACK_CLEAR_MISMATCH) || defined(BLACK_CLEAR_PARTIAL) || defined(BLACK_CLEAR_INVALID)
#define BLACK_COMPUTE_CLEAR
#endif
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define WRITE_STATE D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define READ_STATE D3D12_RESOURCE_STATE_COPY_SOURCE
#ifdef BLACK_COMPUTE_QUEUE
#define KIND D3D12_COMMAND_LIST_TYPE_COMPUTE
#else
#define KIND D3D12_COMMAND_LIST_TYPE_DIRECT
#endif

#ifdef BLACK_EMBEDDED
enum { LEVELS = 4, CASES = 4 };
static struct {
    uint64_t offset;
    UINT size, dim, width, height, depth, batch, levels;
    WCHAR path[512];
} job;
_Static_assert(sizeof(job) == 1064, "compute.bin layout");
static BYTE code[1 << 20], expected[32 * 16 * 4];
static HANDLE file;

static int read_exact(HANDLE h, void *dst, DWORD size) {
    DWORD count;
    return ReadFile(h, dst, size, &count, NULL) && count == size;
}

static int read_program(void) {
    file = CreateFileW(L"compute.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE || !read_exact(file, &job, sizeof(job)) ||
        job.dim != 2 || job.depth != 1 || !job.batch || job.batch > 256 ||
        !job.width || job.width > 32 || !job.height || job.height > 16 ||
        (job.width | job.height) % 8 || !job.levels || job.levels > LEVELS ||
        job.path[511] || !job.size || job.size > sizeof(code))
        return 0;
    HANDLE dll = CreateFileW(job.path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (dll == INVALID_HANDLE_VALUE)
        return 0;
    LARGE_INTEGER pos = {.QuadPart = job.offset};
    int ok = SetFilePointerEx(dll, pos, NULL, FILE_BEGIN) && read_exact(dll, code, job.size);
    CloseHandle(dll);
    return ok;
}
#else
#include "shaders12.h"
#define code tile_cs
#ifndef BLACK_BENCH
#define BATCH 3
#else
_Static_assert(BLACK_BENCH > 0 && BLACK_BENCH <= 32760, "invalid dispatch count");
#define BATCH BLACK_BENCH
#endif
#ifdef BLACK_COMPUTE_CLEAR
enum { LEVELS = 1, CASES = 2 };
#else
enum { LEVELS = 1, CASES = 1 };
#endif
static const struct { UINT size, width, height, batch; } job = {sizeof(code), 64, 64, BATCH};
#endif

enum { PITCH = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT };
static const D3D12_DESCRIPTOR_RANGE ranges[] = {
    {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, LEVELS, 0, 0, 0},
#ifdef BLACK_EMBEDDED
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND},
#endif
};
static const D3D12_ROOT_PARAMETER params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {sizeof(ranges) / sizeof(ranges[0]), ranges}},
#ifdef BLACK_EMBEDDED
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, 8}},
#endif
};
#ifdef BLACK_EMBEDDED
static const D3D12_STATIC_SAMPLER_DESC linear = {
    .Filter = D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT, .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxAnisotropy = 1, .MaxLOD = 16};
#endif
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    .NumParameters = sizeof(params) / sizeof(params[0]), .pParameters = params,
#ifdef BLACK_EMBEDDED
    .NumStaticSamplers = 1, .pStaticSamplers = &linear,
#endif
};
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12PipelineState *pipeline;
static ID3D12DescriptorHeap *heap;
static D3D12_GPU_DESCRIPTOR_HANDLE table;
static D3D12_CPU_DESCRIPTOR_HANDLE handle;
static ID3D12Resource *outputs[LEVELS], *readback;
static UINT offsets[LEVELS];
static D3D12_RESOURCE_BARRIER barriers[LEVELS];
static UINT64 serial;

static HRESULT texture(ID3D12Resource **res, UINT w, UINT h, UINT flags, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = w, .Height = h, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = RGBA, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc, state, NULL,
                                                &IID_ID3D12Resource, (void **)res);
}

static HRESULT buffer(ID3D12Resource **res, UINT bytes, int upload) {
    D3D12_HEAP_PROPERTIES props = {.Type = upload ? D3D12_HEAP_TYPE_UPLOAD : D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = bytes, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        upload ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)res);
}

static void transition(ID3D12Resource *res, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

#ifdef BLACK_LAB
static IDXGISwapChain1 *chain;

static int open_display(void) {
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = RGBA, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)))
        return 0;
    HRESULT hr = IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                      &desc, NULL, NULL, &chain);
    IDXGIFactory2_Release(factory);
    return SUCCEEDED(hr);
}
#endif

static int setup(void) {
    D3D12_COMMAND_QUEUE_DESC queue_desc = {.Type = KIND};
    ID3DBlob *blob;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &queue_desc, &IID_ID3D12CommandQueue,
                                               (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, KIND, &IID_ID3D12CommandAllocator,
                                                   (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
#ifdef BLACK_LAB
    if (!open_display())
        return 13;
#endif
    D3D12_COMPUTE_PIPELINE_STATE_DESC state = {.pRootSignature = root, .CS = {code, job.size}};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = LEVELS + 1, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &state, &IID_ID3D12PipelineState,
                                                       (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, KIND, pool, pipeline,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap,
                                                 (void **)&heap)))
        return 3;
    handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    UINT size = 0;
    for (UINT i = 0; i < LEVELS; ++i) {
        UINT w = job.width >> i, h = job.height >> i;
#ifdef BLACK_COMPUTE_STATE
        UINT initial = READ_STATE;
#else
        UINT initial = WRITE_STATE;
#endif
        if (FAILED(texture(&outputs[i], w, h, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, initial)))
            return 4;
        ID3D12Device_CreateUnorderedAccessView(dev, outputs[i], NULL, NULL, handle);
        handle.ptr += stride;
        barriers[i] = (D3D12_RESOURCE_BARRIER){.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV,
                                               .UAV.pResource = outputs[i]};
        offsets[i] = size;
        size += (h * PITCH + 511) & ~511u;
    }
    return FAILED(buffer(&readback, size, 0)) ? 5 : 0;
}

static int submit(void) {
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, cmd);
    ++serial;
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL));
}

static int restart(void) {
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 0;
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    return 1;
}

#ifdef BLACK_LAB
static int present(void) {
    D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    ID3D12DescriptorHeap *rtvs;
    ID3D12Resource *target;
    if (!restart() || FAILED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D12Resource, (void **)&target)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap, (void **)&rtvs)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    const FLOAT color[] = {0, 0.25f, 0.5f, 1};
    transition(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    transition(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    UINT frames;
    int ok = SUCCEEDED(ID3D12GraphicsCommandList_Close(list)) && submit() &&
             SUCCEEDED(IDXGISwapChain1_Present(chain, 1, 0)) &&
             SUCCEEDED(IDXGISwapChain1_GetLastPresentCount(chain, &frames)) && frames == 1;
    ID3D12Resource_Release(target);
    ID3D12DescriptorHeap_Release(rtvs);
    IDXGISwapChain1_Release(chain);
    return ok;
}
#endif

static void bind_resources(UINT mask) {
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
#ifdef BLACK_EMBEDDED
    struct {
        float texel_size[3];
        UINT mip, levels, parity, pad[2];
    } constants = {{1.0f / job.width, 1.0f / job.height, 1.0f}, 0, job.levels, mask, {0}};
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 1, 8, &constants, 0);
#else
    (void)mask;
#endif
}

#if defined(BLACK_COMPUTE_CLEAR) || defined(BLACK_BENCH_CLEAR)
static ID3D12DescriptorHeap *cpu;
static D3D12_CPU_DESCRIPTOR_HANDLE slot;

static int setup_clear(void) {
    D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap, (void **)&cpu)))
        return 0;
    slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(cpu);
    ID3D12Device_CreateUnorderedAccessView(dev, outputs[0], NULL, NULL, slot);
    return 1;
}
#endif

#ifdef BLACK_BENCH_CLEAR
static void measure_clear(UINT pass) {
    const FLOAT colors[][4] = {{0, 0, 1, 1}, {1, 0, 0, 1}, {0, 1, 0, 1}};
    D3D12_RECT rect = {3, 5, 62, 61};
    if (BLACK_BENCH_CLEAR == 2) {
        if (pass & 1)
            rect.right = 32;
        else
            rect.left = 32;
    }
    const UINT index = pass ? 1 + (pass & 1) : 0;
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0],
                                                           colors[index], BLACK_BENCH_CLEAR != 0, &rect);
}
#endif

#ifdef BLACK_COMPUTE_CLEAR
static int clear_image(UINT frame) {
    if (!setup_clear())
        return 0;
    const FLOAT colors[2][4] = {{1, 0.5f, 0.25f, 0.75f}, {0, 1, 0.5f, 1}};
#ifdef BLACK_CLEAR_PARTIAL
    const FLOAT blue[4] = {0, 0, 1, 1};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0], blue, 0, NULL);
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
    const D3D12_RECT rects[] = {{3, 5, 47, 37}, {39, 25, 72, 51}, {-2, 55, 18, 64}, {13, 44, 13, 52}};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0],
                                                           colors[frame], 4, rects);
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
    const D3D12_RECT empty[] = {{7, 8, 18, 8}, {71, 0, 90, 60}};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0], blue, 2, empty);
#else
    D3D12_RECT rect = {0, 0, job.width, job.height};
#ifdef BLACK_CLEAR_INVALID
    rect.left = rect.right + 1;
#endif
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0],
                                                           colors[frame], 1 - frame, &rect);
#endif
#ifdef BLACK_CLEAR_MISMATCH
    D3D12_GPU_DESCRIPTOR_HANDLE second = table;
    second.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12Device_CreateUnorderedAccessView(dev, outputs[0], NULL, NULL, handle);
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, second, slot, outputs[0], colors[frame], 0, NULL);
    ID3D12Resource *other;
    if (FAILED(texture(&other, job.width, job.height, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, WRITE_STATE)))
        return 0;
    slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateUnorderedAccessView(dev, other, NULL, NULL, slot);
#endif
    ID3D12DescriptorHeap_Release(cpu);
    D3D12_RESOURCE_BARRIER all = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &all);
    return 1;
}
#endif

#ifdef BLACK_EMBEDDED
static ID3D12Resource *src, *upload;

static int prepare(UINT mask) {
    UINT w = job.width * 2 + (mask & 1), h = job.height * 2 + (mask >> 1);
    UINT pitch = (w * 4 + PITCH - 1) & ~(PITCH - 1);
    void *mapped;
    if (FAILED(texture(&src, w, h, 0, D3D12_RESOURCE_STATE_COPY_DEST)) ||
        FAILED(buffer(&upload, pitch * h, 1)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 0;
    for (UINT y = 0; y < h; ++y)
        if (!read_exact(file, (BYTE *)mapped + y * pitch, w * 4))
            return 0;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {RGBA, w, h, 1, pitch}}};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = src};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    transition(src, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    ID3D12Device_CreateShaderResourceView(dev, src, NULL, handle);
    return 1;
}

static uint64_t compare(const BYTE *data, UINT mask) {
    for (UINT level = 0; level < LEVELS; ++level) {
        UINT w = job.width >> level, h = job.height >> level;
        if (!read_exact(file, expected, w * h * 4))
            return 12;
        UINT i = 0;
        for (UINT y = 0; y < h; ++y) {
            const BYTE *row = data + offsets[level] + y * PITCH;
            for (UINT k = 0; k < w * 4; ++k, ++i) {
                UINT want = level < job.levels ? expected[i] : 0;
                int delta = (int)row[k] - (int)want;
                if (level < job.levels ? (delta < -1 || delta > 1) : delta != 0)
                    return (0xeeull << 56) | ((uint64_t)mask << 48) | ((uint64_t)level << 40) |
                           ((uint64_t)i << 16) | (want << 8) | row[k];
            }
        }
    }
    return 0;
}
#else
static uint64_t compare(const UINT *data, UINT mask) {
    (void)mask;
    for (UINT y = 0; y < job.height; ++y) {
        for (UINT x = 0; x < job.width; ++x) {
#ifdef BLACK_BENCH_CLEAR
            UINT color = job.batch & 1 ? 0xff00ff00 : 0xff0000ff;
            if (BLACK_BENCH_CLEAR == 2)
                color = x < 32 ? 0xff00ff00 : (job.batch > 1 ? 0xff0000ff : 0xffff0000);
            if (BLACK_BENCH_CLEAR && (x < 3 || x >= 62 || y < 5 || y >= 61))
                color = 0xffff0000;
#else
            UINT color = 0xff000000 | ((x & 1) ? 0 : 255) | ((x & 2) ? 0xff00 : 0) |
                         ((y & 1) ? 0xff0000 : 0);
#ifdef BLACK_COMPUTE_CLEAR
            if (x >= job.width / 2 || y >= job.height / 2) {
                color = mask ? 0xff80ff00 : 0xbf4080ff;
#ifdef BLACK_CLEAR_PARTIAL
                if (!((x >= 3 && y >= 5 && x < 47 && y < 37) || (x >= 39 && y >= 25 && y < 51) ||
                      (y >= 55 && x < 18)))
                    color = 0xffff0000;
#endif
            }
#endif
#endif
            if (data[y * (PITCH / 4) + x] != color)
                return 0xee000000 | (y * job.width + x);
        }
    }
    return 0;
}
#endif

uint64_t entry(void) {
#ifdef BLACK_EMBEDDED
    if (!read_program())
        return 1;
#endif
    int error = setup();
    if (error)
        return error;
#if defined(BLACK_BENCH) || defined(BLACK_EMBEDDED)
    LARGE_INTEGER freq, begin, end;
    uint64_t ticks = 0;
    if (!QueryPerformanceFrequency(&freq) || !freq.QuadPart)
        return 6;
#endif
#ifdef BLACK_BENCH
    LARGE_INTEGER recorded;
#endif
    for (UINT mask = 0; mask < CASES; ++mask) {
        if (mask) {
            if (!restart())
                return 7;
            for (UINT i = 0; i < LEVELS; ++i)
                transition(outputs[i], READ_STATE, WRITE_STATE);
        }
#if defined(BLACK_BENCH) || defined(BLACK_EMBEDDED)
#ifdef BLACK_EMBEDDED
        if (!prepare(mask))
            return 8;
        const int warm = !mask && job.batch > 1;
#else
        const int warm = 1;
#endif
        if (warm) {
            bind_resources(mask);
#ifdef BLACK_BENCH_CLEAR
            if (!setup_clear())
                return 12;
            const FLOAT blue[] = {0, 0, 1, 1};
            ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, table, slot, outputs[0], blue, 0, NULL);
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
            measure_clear(0);
#else
            // Warm one group so a missing measured dispatch cannot pass the full image check.
            ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
#endif
            ID3D12GraphicsCommandList_ResourceBarrier(list, LEVELS, barriers);
        }
#ifdef BLACK_LAB
        // Exercise transfers in the dispatch list for one pass and separate submissions for batches.
        if (job.batch > 1)
#endif
        {
            if (FAILED(ID3D12GraphicsCommandList_Close(list)) || !submit() || !restart())
                return 9;
        }
#endif
        bind_resources(mask);
#ifdef BLACK_COMPUTE_CLEAR
        if (!clear_image(mask))
            return 12;
        const UINT block = 16;
#elif !defined(BLACK_BENCH_CLEAR)
        const UINT block = 8;
#endif
#if defined(BLACK_BENCH) || defined(BLACK_EMBEDDED)
        if (!QueryPerformanceCounter(&begin))
            return 6;
#endif
        for (UINT pass = 0; pass < job.batch; ++pass) {
            if (pass)
                ID3D12GraphicsCommandList_ResourceBarrier(list, LEVELS, barriers);
#ifdef BLACK_BENCH_CLEAR
            measure_clear(pass + 1);
#else
            ID3D12GraphicsCommandList_Dispatch(list, job.width / block, job.height / block, 1);
#endif
        }
        for (UINT i = 0; i < LEVELS; ++i) {
            transition(outputs[i], WRITE_STATE, READ_STATE);
            D3D12_TEXTURE_COPY_LOCATION from = {.pResource = outputs[i]};
            D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback,
                .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {offsets[i], {RGBA, job.width >> i, job.height >> i, 1, PITCH}}};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        }
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 10;
#ifdef BLACK_COMPUTE_STALE
        ID3D12Resource_Release(outputs[0]);
        outputs[0] = NULL;
#endif
#ifdef BLACK_BENCH
        if (!QueryPerformanceCounter(&recorded))
            return 6;
#endif
        void *mapped;
        if (!submit() || FAILED(ID3D12Resource_Map(readback, 0, NULL, &mapped)))
            return 11;
#if defined(BLACK_BENCH) || defined(BLACK_EMBEDDED)
        if (!QueryPerformanceCounter(&end))
            return 6;
        ticks += end.QuadPart - begin.QuadPart;
#endif
        uint64_t result = compare(mapped, mask);
        ID3D12Resource_Unmap(readback, 0, NULL);
#ifdef BLACK_LAB
        if ((result || mask + 1 == CASES) && !present())
            return 14;
#endif
        if (result)
            return result;
#ifdef BLACK_EMBEDDED
        ID3D12Resource_Release(src);
        ID3D12Resource_Release(upload);
#endif
    }
    for (UINT i = 0; i < LEVELS; ++i)
        if (outputs[i])
            ID3D12Resource_Release(outputs[i]);
#ifdef BLACK_BENCH_CLEAR
    ID3D12DescriptorHeap_Release(cpu);
#endif
    ID3D12Resource_Release(readback);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
#ifdef BLACK_EMBEDDED
    CloseHandle(file);
    uint64_t verified = 0;
    for (UINT i = 0; i < LEVELS; ++i)
        verified += (job.width >> i) * (job.height >> i) * CASES;
    return (0xbbull << 56) | (verified << 32) | (UINT)(ticks * 1000000 / freq.QuadPart);
#elif defined(BLACK_BENCH)
    uint64_t elapsed = ticks * 1000000 / freq.QuadPart;
    uint64_t record = (uint64_t)(recorded.QuadPart - begin.QuadPart) * 1000000 / freq.QuadPart;
    if (record > elapsed || elapsed >= (1u << 24))
        return 6;
    return (0xd31cull << 48) | (record << 24) | elapsed;
#else
    return 0xc0000000 | (job.width * job.height * CASES);
#endif
}
