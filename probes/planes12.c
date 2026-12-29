// Copies the depth and stencil planes of images from and to buffers. Every plane is a
// subresource of its own: writing one must keep the other, and so must a clear.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { MOST = 6 };

typedef struct {
    DXGI_FORMAT image, view;
    UINT width, height, layers, planes, bytes;
    uint32_t mask;
} Case;

static const Case cases[] = {
#ifdef BLACK_PLANES_D24
    {DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D24_UNORM_S8_UINT, 64, 64, 1, 2, 4, 0xffffff},
    {DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_D24_UNORM_S8_UINT, 77, 45, 3, 2, 4, 0xffffff},
#else
    {DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, 64, 64, 1, 2, 4, ~0u},
    {DXGI_FORMAT_R32G8X24_TYPELESS, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, 300, 45, 1, 2, 4, ~0u},
    {DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, 77, 45, 3, 2, 4, ~0u},
    {DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_D32_FLOAT, 77, 45, 1, 1, 4, ~0u},
    {DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_D32_FLOAT, 300, 45, 1, 1, 4, ~0u},
    {DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_D16_UNORM, 64, 64, 1, 1, 2, 0xffff},
    {DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_D16_UNORM, 77, 45, 3, 1, 2, 0xffff},
#endif
};

static ID3D12Device *dev;
static ID3D12GraphicsCommandList *list;

static void turn(ID3D12Resource *r, UINT before, UINT after) {
    D3D12_RESOURCE_BARRIER b = {.Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static ID3D12Resource *buffer(UINT type, UINT64 size, UINT state) {
    D3D12_HEAP_PROPERTIES props = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *r = NULL;
    ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)&r);
    return r;
}

// A depth between a quarter and one half, or any stencil.
static uint32_t texel(const Case *c, UINT round, UINT sub, UINT x, UINT y) {
    uint32_t n = (sub * 7 + round * 3 + 1) * 257 + y * 331 + x;
    if (sub >= c->layers)
        return n & 255;
    return c->bytes == 2 ? n & 0xffff : c->mask == 0xffffff ? 0x400000 + (n * 37 & 0x3fffff) : 0x3e800000 + (n * 37 & 0x7fffff);
}

static uint32_t load(const uint8_t *p, UINT bytes) {
    uint32_t v = 0;
    for (UINT i = 0; i < bytes; ++i)
        v |= (uint32_t)p[i] << 8 * i;
    return v;
}

static void copy(ID3D12Resource *image, ID3D12Resource *from, UINT sub, D3D12_PLACED_SUBRESOURCE_FOOTPRINT place,
                 UINT64 offset, int write) {
    place.Offset += offset;
    D3D12_TEXTURE_COPY_LOCATION texture = {.pResource = image, .SubresourceIndex = sub};
    D3D12_TEXTURE_COPY_LOCATION linear = {.pResource = from, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                          .PlacedFootprint = place};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, write ? &texture : &linear, 0, 0, 0,
                                                write ? &linear : &texture, NULL);
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *dsv;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&dsv)))
        return 1;
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(dsv);
    const D3D12_RESOURCE_STATES DEST = D3D12_RESOURCE_STATE_COPY_DEST, SOURCE = D3D12_RESOURCE_STATE_COPY_SOURCE,
                                WRITE = D3D12_RESOURCE_STATE_DEPTH_WRITE;
    for (UINT n = 0; n < sizeof(cases) / sizeof(*cases); ++n) {
        const Case *c = &cases[n];
        const UINT subs = c->layers * c->planes;
        D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = c->width,
            .Height = c->height, .DepthOrArraySize = c->layers, .MipLevels = 1, .Format = c->image,
            .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT place[MOST];
        UINT64 size;
        ID3D12Device_GetCopyableFootprints(dev, &desc, 0, subs, 0, place, NULL, NULL, &size);
        size = (size + 511) & ~511ull;
        D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
        D3D12_CLEAR_VALUE clear = {.Format = c->view, .DepthStencil = {1.f, 0}};
        ID3D12Resource *a, *b, *up = buffer(D3D12_HEAP_TYPE_UPLOAD, size * 2, D3D12_RESOURCE_STATE_GENERIC_READ),
                       *mid = buffer(D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_COPY_DEST),
                       *back = buffer(D3D12_HEAP_TYPE_READBACK, size * 3, D3D12_RESOURCE_STATE_COPY_DEST);
        uint8_t *in, *out;
        if (!up || !mid || !back || FAILED(ID3D12Resource_Map(up, 0, NULL, (void **)&in)) ||
            FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &desc, DEST, &clear, &IID_ID3D12Resource, (void **)&a)) ||
            FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &desc, DEST, &clear, &IID_ID3D12Resource, (void **)&b)))
            return 0x100 + n;
        for (UINT round = 0; round < 2; ++round)
            for (UINT s = 0; s < subs; ++s) {
                const UINT bytes = s >= c->layers ? 1 : c->bytes;
                for (UINT y = 0; y < c->height; ++y)
                    for (UINT x = 0; x < c->width; ++x) {
                        uint8_t *p = in + round * size + place[s].Offset + y * place[s].Footprint.RowPitch + x * bytes;
                        uint32_t v = texel(c, round, s, x, y);
                        for (UINT i = 0; i < bytes; ++i)
                            p[i] = v >> 8 * i;
                    }
            }
        // The planes arrive in turns, the last first, so each one finds others already written.
        for (UINT s = subs; s--;)
            copy(a, up, s, place[s], 0, 1);
        turn(a, DEST, SOURCE);
        ID3D12GraphicsCommandList_CopyResource(list, b, a);
        turn(b, DEST, SOURCE);
        for (UINT s = 0; s < subs; ++s)
            copy(b, back, s, place[s], 0, 0);
        // A clear of the first slice changes its stencil, or its depth if it has none.
        turn(a, SOURCE, WRITE);
        D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = c->view, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
        if (c->layers > 1) {
            view.ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DARRAY;
            view.Texture2DArray.ArraySize = 1;
        }
        ID3D12Device_CreateDepthStencilView(dev, a, &view, handle);
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, handle, c->planes > 1 ? D3D12_CLEAR_FLAG_STENCIL
                                                        : D3D12_CLEAR_FLAG_DEPTH, 1.f, 0xa5, 0, NULL);
        turn(a, WRITE, SOURCE);
        for (UINT s = 0; s < subs; ++s)
            copy(a, back, s, place[s], size, 0);
        // New depths, through a buffer of the GPU, leave every stencil as it was.
        turn(a, SOURCE, DEST);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, mid, 0, up, size, size);
        turn(mid, DEST, SOURCE);
        for (UINT s = 0; s < c->layers; ++s)
            copy(a, mid, s, place[s], 0, 1);
        turn(a, DEST, SOURCE);
        turn(mid, SOURCE, DEST);
        for (UINT s = 0; s < subs; ++s)
            copy(a, mid, s, place[s], 0, 0);
        turn(mid, DEST, SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(list, back, size * 2, mid, 0, size);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 0x200 + n;
        ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, n + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, n + 1, NULL)) ||
            FAILED(ID3D12Resource_Map(back, 0, NULL, (void **)&out)))
            return 0x300 + n;
        const UINT cleared = c->planes > 1 ? c->layers : 0;
        for (UINT step = 0; step < 3; ++step)
            for (UINT s = 0; s < subs; ++s) {
                const UINT bytes = s >= c->layers ? 1 : c->bytes;
                const uint32_t mask = s >= c->layers ? 255 : c->mask;
                for (UINT y = 0; y < c->height; ++y)
                    for (UINT x = 0; x < c->width; ++x) {
                        uint32_t got = load(out + step * size + place[s].Offset + y * place[s].Footprint.RowPitch + x * bytes, bytes);
                        uint32_t want = texel(c, step == 2 && s < c->layers, s, x, y);
                        if (step && s == cleared && (step == 1 || cleared))
                            want = cleared ? 0xa5 : c->bytes == 2 ? 0xffff : c->mask == 0xffffff ? 0xffffff : 0x3f800000;
                        if ((got ^ want) & mask)
                            return 0xeull << 60 | (uint64_t)n << 56 | (uint64_t)step << 52 | (uint64_t)s << 48 |
                                   (uint64_t)y << 40 | (uint64_t)x << 32 | got;
                    }
            }
        ID3D12Resource_Unmap(back, 0, NULL);
        ID3D12Resource_Release(a);
        ID3D12Resource_Release(b);
        ID3D12Resource_Release(up);
        ID3D12Resource_Release(mid);
        ID3D12Resource_Release(back);
        if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
            return 0x400 + n;
    }
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(dsv);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Device_Release(dev))
        return 2;
    return 0x504c3132;
}
