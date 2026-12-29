// Clears of images whose views may have several formats. The bits have to be those of the view,
// whatever format the image was created with. Drivers also have short codes for zeros and ones, and
// the code of another format gives other numbers. Each image is only cleared and copied, so that
// no pass takes the clear over.
#define COBJMACROS
#define INITGUID
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

#define CHECK(call) if (FAILED(call)) return 0xbad0000 + __LINE__
#define FMT(x) DXGI_FORMAT_##x
enum { W = 48, H = 20, PITCH = 768, IMAGE = PITCH * H, VALUES = 10, WAYS = 6, IMAGES = VALUES * WAYS };
// A target, one that is also an unordered view and is cleared as either of them, only an unordered
// view, the second slice of a target, and the second mip of an unordered view.
enum { TARGET, BOTH, WRITTEN, STORED, SLICE, MIP };
enum { FLOAT32, FLOAT16, UNORM16, UNORM8, UNORM10, WORD32, WORD16, WORD8, WORD10 };

static const struct shape { BYTE image, view, kind, channels; } shapes[] = {
    {FMT(R32_TYPELESS), FMT(R32_FLOAT), FLOAT32, 1},
    {FMT(R32_FLOAT), FMT(R32_FLOAT), FLOAT32, 1},
    {FMT(R32G32_TYPELESS), FMT(R32G32_FLOAT), FLOAT32, 2},
    {FMT(R32G32B32A32_TYPELESS), FMT(R32G32B32A32_FLOAT), FLOAT32, 4},
    {FMT(R16_TYPELESS), FMT(R16_FLOAT), FLOAT16, 1},
    {FMT(R16_TYPELESS), FMT(R16_UNORM), UNORM16, 1},
    {FMT(R16G16_TYPELESS), FMT(R16G16_FLOAT), FLOAT16, 2},
    {FMT(R16G16_TYPELESS), FMT(R16G16_UNORM), UNORM16, 2},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_FLOAT), FLOAT16, 4},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_UNORM), UNORM16, 4},
    {FMT(R8_TYPELESS), FMT(R8_UNORM), UNORM8, 1},
    {FMT(R8G8_TYPELESS), FMT(R8G8_UNORM), UNORM8, 2},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_UNORM), UNORM8, 4},
    {FMT(R10G10B10A2_TYPELESS), FMT(R10G10B10A2_UNORM), UNORM10, 4},
    {FMT(R32_TYPELESS), FMT(R32_UINT), WORD32, 1},
    {FMT(R32_UINT), FMT(R32_UINT), WORD32, 1},
    {FMT(R32G32_TYPELESS), FMT(R32G32_UINT), WORD32, 2},
    {FMT(R32G32B32A32_TYPELESS), FMT(R32G32B32A32_UINT), WORD32, 4},
    {FMT(R16_TYPELESS), FMT(R16_UINT), WORD16, 1},
    {FMT(R16G16_TYPELESS), FMT(R16G16_UINT), WORD16, 2},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_UINT), WORD16, 4},
    {FMT(R8_TYPELESS), FMT(R8_UINT), WORD8, 1},
    {FMT(R8G8_TYPELESS), FMT(R8G8_UINT), WORD8, 2},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_UINT), WORD8, 4},
    {FMT(R10G10B10A2_TYPELESS), FMT(R10G10B10A2_UINT), WORD10, 4},
};
static const float values[VALUES][4] = {{1, 1, 1, 1}, {0, 0, 0, 0}, {1, 0, 0, 0}, {0, 1, 1, 0},
                                        {0, 0, 0, 1}, {1, 1, 1, 0}, {1, 1, 0, 1}, {0.5f, 0.5f, 0.5f, 0.5f},
                                        {0.5f, 1, 1, 1}, {1, 1, 1, 0.5f}};
// As a float some are too small, infinite, not a number or a zero with a sign.
static const UINT words[VALUES][4] = {{~0u, ~0u, ~0u, ~0u}, {1, 1, 1, 1}, {0x7fffffff, 0x80000000, 0xffff, 0x8000},
                                      {0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000}, {0x7c017c01, 0xfc, 0xff, 2},
                                      {0x3c00, 0x3c00, 0x3c00, 0x3c00}, {0, 0, 0, ~0u}, {0x7fa00001, 0x3ff, 0x8001, 3},
                                      {0x80000000, 0x80000000, 0x80000000, 0x80000000}, {0x8000, 0x8000, 0x8000, 0x8000}};

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12DescriptorHeap *targets, *hidden, *shown;
static ID3D12Resource *readback, *images[IMAGES];
static UINT target_size, view_size;

static D3D12_CPU_DESCRIPTOR_HANDLE host(ID3D12DescriptorHeap *heap, UINT size, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += (SIZE_T)i * size;
    return at;
}

static HRESULT descriptors(ID3D12DescriptorHeap **out, D3D12_DESCRIPTOR_HEAP_TYPE type, int visible) {
    const D3D12_DESCRIPTOR_HEAP_DESC info = {.Type = type, .NumDescriptors = IMAGES, .Flags = visible};
    return ID3D12Device_CreateDescriptorHeap(dev, &info, &IID_ID3D12DescriptorHeap, (void **)out);
}

static UINT channel_bits(const struct shape *s) {
    static const BYTE bits[] = {32, 16, 16, 8, 10, 32, 16, 8, 10};
    return bits[s->kind];
}

static UINT texel_bytes(const struct shape *s) {
    return channel_bits(s) == 10 ? 4 : s->channels * channel_bits(s) / 8;
}

static uint32_t channel(const struct shape *s, UINT value, UINT i, int target) {
    // One and a half. Every other value of the table is zero.
    static const uint32_t codes[][2] = {{0x3f800000, 0x3f000000}, {0x3c00, 0x3800}, {65535, 32768}, {255, 128}, {1023, 512}};
    const UINT bits = i == 3 && channel_bits(s) == 10 ? 2 : channel_bits(s);
    const float v = values[value][i];
    if (s->kind >= WORD32 && target)
        return (uint32_t)v; // The color of a target becomes an integer.
    if (s->kind >= WORD32)
        return bits == 32 ? words[value][i] : words[value][i] & ((1u << bits) - 1);
    return !v ? 0 : codes[s->kind][v != 1] >> (channel_bits(s) - bits);
}

static int right(const struct shape *s, UINT value, const BYTE *at, int target) {
    for (UINT i = 0; i < s->channels; ++i) {
        const UINT bits = channel_bits(s), first = i * bits;
        uint32_t got = bits == 8 ? at[i] : bits == 16 ? ((const uint16_t *)at)[i] : ((const uint32_t *)at)[first / 32];
        if (bits == 10)
            got = got >> first & (i == 3 ? 3 : 1023);
        const uint32_t want = channel(s, value, i, target);
        // A half lies between two codes of these formats, and either of them is right.
        const int half = s->kind != FLOAT32 && s->kind != FLOAT16 && s->kind < WORD32 && values[value][i] == 0.5f;
        if (got != want && (!half || got + 1 != want))
            return 0;
    }
    return 1;
}

static int is_target(UINT way) { return way == TARGET || way == BOTH || way == SLICE; }

static int supported(const struct shape *s, UINT way) {
    D3D12_FEATURE_DATA_FORMAT_SUPPORT info = {.Format = s->view};
    // Not every driver says this of the integer formats.
    if (s->kind >= WORD32)
        return 1;
    if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &info, sizeof(info))))
        return 0;
    const int target = way != STORED && way != MIP, stored = way != TARGET && way != SLICE;
    return (!target || info.Support1 & D3D12_FORMAT_SUPPORT1_RENDER_TARGET) &&
           (!stored || info.Support1 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW);
}

static uint64_t check(UINT index, UINT64 *frame) {
    const struct shape *s = &shapes[index];
    CHECK(ID3D12CommandAllocator_Reset(pool));
    CHECK(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &shown);
    for (UINT i = 0; i < IMAGES; ++i) {
        const UINT way = i % WAYS, value = i / WAYS;
        const int target = is_target(way), mip = way == MIP;
        images[i] = NULL;
        if (!supported(s, way))
            continue;
        const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
        const D3D12_RESOURCE_DESC info = {
            .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W << mip, .Height = H << mip,
            .DepthOrArraySize = way == SLICE ? 2 : 1, .MipLevels = 1 + mip, .Format = s->image, .SampleDesc = {1, 0},
            .Flags = (target || way == WRITTEN ? D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET : 0) |
                     (way == TARGET || way == SLICE ? 0 : D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)};
        const D3D12_RESOURCE_STATES state = target ? D3D12_RESOURCE_STATE_RENDER_TARGET
                                                   : D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, state, NULL, &IID_ID3D12Resource,
                                                        (void **)&images[i]))) {
            if (s->kind < WORD32 || s->view == FMT(R32_UINT))
                return 0xbad0000 + __LINE__;
            images[i] = NULL;
            continue;
        }
        if (target) {
            D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = s->view, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
            if (way == SLICE) {
                view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY;
                view.Texture2DArray = (D3D12_TEX2D_ARRAY_RTV){.FirstArraySlice = 1, .ArraySize = 1};
            }
            ID3D12Device_CreateRenderTargetView(dev, images[i], &view, host(targets, target_size, i));
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, host(targets, target_size, i), values[value], 0, NULL);
        } else {
            const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = s->view, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D,
                                                           .Texture2D = {.MipSlice = mip}};
            const D3D12_CPU_DESCRIPTOR_HANDLE at = host(hidden, view_size, i);
            D3D12_GPU_DESCRIPTOR_HANDLE also = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(shown);
            also.ptr += (UINT64)i * view_size;
            ID3D12Device_CreateUnorderedAccessView(dev, images[i], NULL, &view, at);
            ID3D12Device_CreateUnorderedAccessView(dev, images[i], NULL, &view, host(shown, view_size, i));
            if (s->kind >= WORD32)
                ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, also, at, images[i], words[value], 0, NULL);
            else
                ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, also, at, images[i], values[value], 0, NULL);
        }
        const D3D12_RESOURCE_BARRIER barrier = {
            .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            .Transition = {images[i], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, state, D3D12_RESOURCE_STATE_COPY_SOURCE}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = images[i], .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                                  .SubresourceIndex = way == SLICE || mip},
            to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                  .PlacedFootprint = {(UINT64)i * IMAGE, {s->view, W, H, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    CHECK(ID3D12GraphicsCommandList_Close(list));
    ID3D12CommandList *run[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, run);
    CHECK(ID3D12CommandQueue_Signal(queue, fence, ++*frame));
    while (ID3D12Fence_GetCompletedValue(fence) < *frame)
        Sleep(0);
    const BYTE *data;
    CHECK(ID3D12Resource_Map(readback, 0, NULL, (void **)&data));
    uint64_t error = 0;
    for (UINT i = 0; i < IMAGES; ++i) {
        if (!images[i])
            continue;
        for (UINT at = 0; at < W * H && !error; ++at)
            if (!right(s, i / WAYS, data + i * IMAGE + at / W * PITCH + at % W * texel_bytes(s), is_target(i % WAYS)))
                error = 0xbad00000u | index << 12 | i % WAYS << 8 | i / WAYS;
        ID3D12Resource_Release(images[i]);
    }
    ID3D12Resource_Unmap(readback, 0, NULL);
    return error;
}

uint64_t entry(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_READBACK};
    const D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = IMAGES * IMAGE, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    CHECK(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev));
    CHECK(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue));
    CHECK(ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&pool));
    CHECK(ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list));
    CHECK(ID3D12GraphicsCommandList_Close(list));
    CHECK(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence));
    CHECK(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, D3D12_RESOURCE_STATE_COPY_DEST, NULL, &IID_ID3D12Resource, (void **)&readback));
    CHECK(descriptors(&targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0));
    CHECK(descriptors(&hidden, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 0));
    CHECK(descriptors(&shown, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1));
    target_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    view_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    UINT64 frame = 0;
    for (UINT i = 0; i < sizeof(shapes) / sizeof(*shapes); ++i) {
        const uint64_t error = check(i, &frame);
        if (error)
            return error;
    }
    return 0x12000111;
}
