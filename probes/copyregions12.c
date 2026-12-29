#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

// Copies that need more than whole images of one format: both planes of a
// depth image, the last block of a small compressed mip, a compressed block
// written as an integer texel, multisampled images and an empty box.
enum { SIDE = 16, PITCH = 256, SLOT = SIDE * PITCH, DEPTH = 0, STENCIL, TAIL, BLOCK, SAMPLES, NOTHING, SLOTS };
#define IMAGE(resource, sub) \
    (D3D12_TEXTURE_COPY_LOCATION){resource, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = sub}}
#define TEXELS(resource, slot, format, w, h) \
    (D3D12_TEXTURE_COPY_LOCATION){resource, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, \
                                  {.PlacedFootprint = {(slot) * SLOT, {format, w, h, 1, PITCH}}}}

static ID3D12Device *dev;

static HRESULT resource(D3D12_HEAP_TYPE type, D3D12_RESOURCE_DESC what, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *image, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static UINT word(UINT slot, UINT x, UINT y) {
    if (slot == DEPTH) { // Halves, quarters and eighths survive any depth format.
        const union {
            float f;
            UINT u;
        } v = {.f = (float)((x + 2 * y) & 7) / 8};
        return v.u;
    }
    return 0x01020304u * (slot + 1) + x * 0x00050301u + y * 0x03070b11u;
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtvs;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC colors = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &colors, &IID_ID3D12DescriptorHeap, (void **)&rtvs)))
        return 1;
    ID3D12Resource *depth, *mips, *samples[2], *flat, *upload, *read;
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R32G8X24_TYPELESS, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = SLOTS * SLOT,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_RESOURCE_STATES in = D3D12_RESOURCE_STATE_COPY_DEST, out = D3D12_RESOURCE_STATE_COPY_SOURCE,
                                rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, in, &depth)))
        return 2;
    image.Format = DXGI_FORMAT_BC1_UNORM;
    image.Flags = 0;
    image.MipLevels = 5;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, in, &mips)))
        return 3;
    image.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    image.MipLevels = 1;
    image.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, D3D12_RESOURCE_STATE_RESOLVE_DEST, &flat)))
        return 4;
    image.SampleDesc.Count = 4;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &samples[0])) ||
        FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &samples[1])))
        return 5;
    if (FAILED(resource(D3D12_HEAP_TYPE_UPLOAD, buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(resource(D3D12_HEAP_TYPE_READBACK, buffer, in, &read)))
        return 6;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 7;
    for (UINT slot = 0; slot < SLOTS; ++slot)
        for (UINT y = 0; y < SIDE; ++y)
            for (UINT x = 0; x < SIDE; ++x)
                ((volatile UINT *)mapped)[(slot * SLOT + y * PITCH) / 4 + x] = word(slot, x, y);
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 8;
    const DXGI_FORMAT r32 = DXGI_FORMAT_R32_TYPELESS, r8 = DXGI_FORMAT_R8_TYPELESS, bc1 = DXGI_FORMAT_BC1_UNORM,
                      wide = DXGI_FORMAT_R32G32_UINT, rgba = DXGI_FORMAT_R8G8B8A8_UNORM;
    D3D12_TEXTURE_COPY_LOCATION to, from;
    for (UINT plane = 0; plane < 2; ++plane) {
        to = IMAGE(depth, plane), from = TEXELS(upload, plane, plane ? r8 : r32, SIDE, SIDE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    transition(list, depth, in, out);
    for (UINT plane = 0; plane < 2; ++plane) {
        to = TEXELS(read, plane, plane ? r8 : r32, SIDE, SIDE), from = IMAGE(depth, plane);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    // Mip 3 measures two texels, and its footprint one block.
    const D3D12_BOX one = {0, 0, 0, 4, 4, 1}, none = {4, 4, 0, 4, 8, 1}, texel = {1, 2, 0, 2, 3, 1}, part = {4, 0, 0, 12, 8, 1};
    to = IMAGE(mips, 3), from = TEXELS(upload, TAIL, bc1, 4, 4);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, &one);
    to = IMAGE(mips, 0), from = TEXELS(upload, BLOCK, wide, 4, 4);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 8, 4, 0, &from, &texel);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, &none);
    transition(list, mips, in, out);
    to = TEXELS(read, TAIL, bc1, 4, 4), from = IMAGE(mips, 3);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    to = TEXELS(read, BLOCK, bc1, SIDE, SIDE), from = IMAGE(mips, 0);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);

    static const float paint[2][4] = {{1, 0, 0, 1}, {0, 0, 1, 1}};
    const D3D12_CPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs);
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_CPU_DESCRIPTOR_HANDLE rtv = {first.ptr + i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, colors.Type)};
        ID3D12Device_CreateRenderTargetView(dev, samples[i], NULL, rtv);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, paint[i], 0, NULL);
        transition(list, samples[i], rt, i ? in : out);
    }
    to = IMAGE(samples[1], 0), from = IMAGE(samples[0], 0);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 8, 0, &from, &part);
    transition(list, samples[1], in, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    ID3D12GraphicsCommandList_ResolveSubresource(list, flat, 0, samples[1], 0, rgba);
    transition(list, flat, D3D12_RESOURCE_STATE_RESOLVE_DEST, out);
    to = TEXELS(read, SAMPLES, rgba, SIDE, SIDE), from = IMAGE(flat, 0);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 9;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
        return 10;
    const UINT *result = mapped;
#define CHECK(slot, x, y, wanted) \
    if (result[((slot) * SLOT + (y) * PITCH) / 4 + (x)] != (wanted)) \
        return UINT64_C(0xbad) << 48 | (UINT64)(slot) << 40 | (y) << 4 | (x)
    for (UINT y = 0; y < SIDE; ++y)
        for (UINT x = 0; x < SIDE; ++x) {
            CHECK(DEPTH, x, y, word(DEPTH, x, y));
            if (x < SIDE / 4)
                CHECK(STENCIL, x, y, word(STENCIL, x, y));
            CHECK(SAMPLES, x, y, x < 8 && y >= 8 ? 0xff0000ff : 0xffff0000);
        }
    for (UINT x = 0; x < 2; ++x) {
        CHECK(TAIL, x, 0, word(TAIL, x, 0));
        // The block at 8, 4 is the third of the second row.
        CHECK(BLOCK, 4 + x, 1, word(BLOCK, 2 + x, 2));
    }
    return 0x51201003;
}
