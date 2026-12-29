// Shaders write an image and a pass clears part of it, with only the transition
// between both. Whoever comes last wins, texel by texel.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "cs_main.h"

enum { FORMATS = 4, SIZES = 4, IMAGES = FORMATS * SIZES, ROUNDS = 12, SOURCE_W = 1920, SOURCE_H = 1080, WORDS = 48,
       STEPS = ROUNDS * IMAGES, TABLE = 0, SOURCE = 1, WRITES = 2, VIEWS = WRITES + IMAGES };
#define NOISE DXGI_FORMAT_R8G8B8A8_UNORM
static const DXGI_FORMAT formats[FORMATS] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_UNORM,
                                             DXGI_FORMAT_R16G16_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT};
static const UINT bytes[FORMATS] = {4, 8, 4, 16};

static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence;
static HANDLE done;
static UINT64 serial;
static ID3D12DescriptorHeap *views, *targets;
static ID3D12Resource *images[IMAGES], *source, *upload, *readback;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12RootSignature *root;
static ID3D12PipelineState *pso;
static BYTE *input;
static const UINT64 PIXELS = (STEPS * WORDS + 511) / 512 * 512;
static const UINT PITCH = (SOURCE_W * 4 + 255) / 256 * 256;

static UINT noise(UINT x, UINT y) {
    UINT v = x * 374761393u + y * 668265263u;
    v = (v ^ v >> 13) * 1274126177u;
    return v ^ v >> 16;
}

static D3D12_CPU_DESCRIPTOR_HANDLE handle(ID3D12DescriptorHeap *heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    h.ptr += (SIZE_T)index * ID3D12Device_GetDescriptorHandleIncrementSize(device, type);
    return h;
}
#define VIEW(i) handle(views, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, i)
#define TARGET(i) handle(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, i)

static HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT image(DXGI_FORMAT format, UINT w, UINT h, UINT levels, D3D12_RESOURCE_FLAGS flags,
                     D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = w, .Height = h,
        .DepthOrArraySize = 1, .MipLevels = (UINT16)levels, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(device, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static void transition(ID3D12Resource *res, UINT level, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, level, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static int begin(void) {
    return SUCCEEDED(ID3D12CommandAllocator_Reset(pool)) && SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, pool, pso));
}

static int run(void) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *one = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &one);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, ++serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, done)) &&
           WaitForSingleObject(done, 10000) == WAIT_OBJECT_0;
}

static UINT open(void) {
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
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC compute = {.pRootSignature = root, .CS = {cs_main66, sizeof(cs_main66)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(device, &compute, &IID_ID3D12PipelineState, (void **)&pso)))
        return 3;
    const D3D12_DESCRIPTOR_HEAP_DESC visible = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = VIEWS,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    const D3D12_DESCRIPTOR_HEAP_DESC drawn = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = IMAGES};
    const D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &visible, &IID_ID3D12DescriptorHeap, (void **)&views)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &drawn, &IID_ID3D12DescriptorHeap, (void **)&targets)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, PIXELS + (UINT64)PITCH * SOURCE_H, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 40 << 20, D3D12_RESOURCE_STATE_COPY_DEST, &readback)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &none, (void **)&input)))
        return 4;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(image(NOISE, SOURCE_W, SOURCE_H, 1, 0, D3D12_RESOURCE_STATE_COPY_DEST, &source)))
        return 5;
    const D3D12_SHADER_RESOURCE_VIEW_DESC table = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.NumElements = STEPS * WORDS / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    ID3D12Device_CreateShaderResourceView(device, upload, &table, VIEW(TABLE));
    ID3D12Device_CreateShaderResourceView(device, source, NULL, VIEW(SOURCE));
    for (UINT i = 0; i < IMAGES; ++i) {
        const UINT m = i % SIZES;
        if (FAILED(image(formats[i / SIZES], SOURCE_W >> m, SOURCE_H >> m, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET |
                         D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, &images[i])))
            return 6;
        ID3D12Device_CreateUnorderedAccessView(device, images[i], NULL, NULL, VIEW(WRITES + i));
        ID3D12Device_CreateRenderTargetView(device, images[i], NULL, TARGET(i));
    }
    for (UINT y = 0; y < SOURCE_H; ++y)
        for (UINT x = 0; x < SOURCE_W; ++x)
            *(UINT *)(input + PIXELS + (UINT64)y * PITCH + x * 4) = noise(x, y);
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {PIXELS, {NOISE, SOURCE_W, SOURCE_H, 1, PITCH}}};
    const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = source};
    if (!begin())
        return 7;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    transition(source, 0, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    return run() ? 0 : 8;
}

// How many texels are not what the last one to write them left.
static UINT wrong(UINT f, UINT w, UINT h, UINT pitch, const D3D12_RECT *r) {
    BYTE *mapped;
    if (FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&mapped)))
        return 1;
    UINT count = 0;
    for (UINT y = 0; y < h; ++y)
        for (UINT x = 0; x < w; ++x) {
            const int drawn = (LONG)x >= r->left && (LONG)x < r->right && (LONG)y >= r->top && (LONG)y < r->bottom;
            const UINT c = drawn ? 0xff00ff00 : noise(x, y);
            const BYTE *at = mapped + (UINT64)y * pitch + x * bytes[f];
            for (UINT k = 0; k < (f == 2 ? 2 : 4); ++k) {
                const UINT want = c >> 8 * (drawn || k == 3 ? k : 2 - k) & 255; // The shader swaps red and blue.
                const float value = f == 3 ? ((const float *)at)[k] * 255 - want : 0;
                if (f == 3 ? value > .01f || value < -.01f : f ? ((const USHORT *)at)[k] != want * 257 : at[k] != want) {
                    ++count;
                    break;
                }
            }
        }
    ID3D12Resource_Unmap(readback, 0, NULL);
    return count;
}

uint64_t entry(void) {
    const UINT failed = open();
    if (failed)
        return failed;
    const D3D12_RESOURCE_STATES write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS, draw = D3D12_RESOURCE_STATE_RENDER_TARGET,
                                read = D3D12_RESOURCE_STATE_COPY_SOURCE;
    UINT bad = 0;
    for (UINT at = 0; at < STEPS; ++at) {
        const UINT n = at / IMAGES, i = at % IMAGES, f = i / SIZES, w = SOURCE_W >> i % SIZES, h = SOURCE_H >> i % SIZES,
                   pitch = (w * bytes[f] + 255) / 256 * 256;
        const D3D12_RECT part = {w / 5 + n, h / 6 + n, w * 7 / 10, h * 2 / 3};
        const FLOAT green[4] = {0, 1, 0, 1};
        UINT *words = (UINT *)(input + at * WORDS);
        words[1] = SOURCE;
        words[9] = WRITES + i;
        if (!begin())
            return 0xbad10000;
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
        ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0,
            ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views));
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, at * WORDS + 2, 0);
        ID3D12GraphicsCommandList_Dispatch(list, (w + 7) / 8, (h + 7) / 8, 1);
        transition(images[i], 0, write, draw);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, TARGET(i), green, 1, &part);
        transition(images[i], 0, draw, read);
        const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = images[i]};
        const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {0, {formats[f], w, h, 1, pitch}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        transition(images[i], 0, read, write);
        if (!run())
            return 0xbad20000;
        const UINT lost = wrong(f, w, h, pitch, &part);
#ifdef BLACK_NAMES
        if (lost)
            return 0xbad40000 | i << 12 | n;
#endif
        bad += lost;
    }
    return bad ? 0xbad30000 | (bad < 0xffff ? bad : 0xffff) : 0x5d0a1200;
}
