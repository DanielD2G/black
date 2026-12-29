#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { W = 16, H = 12, Pitch = 256, Base = 512, Size = 8192 };
static ID3D12Device *device;
static ID3D12GraphicsCommandList *list;
static int resource(ID3D12Resource **out, D3D12_HEAP_TYPE kind, int image) {
    D3D12_HEAP_PROPERTIES heap = {.Type = kind};
    D3D12_RESOURCE_DESC info = {
        .Dimension = image ? D3D12_RESOURCE_DIMENSION_TEXTURE2D : D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = image ? W : Size, .Height = image ? H : 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = image ? DXGI_FORMAT_R8G8B8A8_UNORM : DXGI_FORMAT_UNKNOWN, .SampleDesc = {1, 0},
        .Layout = image ? D3D12_TEXTURE_LAYOUT_UNKNOWN : D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_RESOURCE_STATES state = kind == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ :
                                                                      D3D12_RESOURCE_STATE_COPY_DEST;
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(device, &heap, 0, &info, state, NULL,
                                                          &IID_ID3D12Resource, (void **)out));
}
static void source(ID3D12Resource *r) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {r, UINT_MAX, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}
static UINT color(UINT x, UINT y) { return 0xff120000 | (y << 8) | x; }

uint64_t entry(void) {
    ID3D12CommandQueue *q;
    ID3D12CommandAllocator *a;
    ID3D12Fence *f;
    D3D12_COMMAND_QUEUE_DESC desc = {0};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &desc, &IID_ID3D12CommandQueue, (void **)&q)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&a)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, a, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&f)))
        return 1;
    ID3D12Resource *up, *down, *gpu, *i0, *i1, *i2;
    if (!resource(&up, D3D12_HEAP_TYPE_UPLOAD, 0) || !resource(&down, D3D12_HEAP_TYPE_READBACK, 0) ||
        !resource(&gpu, D3D12_HEAP_TYPE_DEFAULT, 0) || !resource(&i0, D3D12_HEAP_TYPE_DEFAULT, 1) ||
        !resource(&i1, D3D12_HEAP_TYPE_DEFAULT, 1) || !resource(&i2, D3D12_HEAP_TYPE_DEFAULT, 1))
        return 2;
    UINT *data;
    if (FAILED(ID3D12Resource_Map(up, 0, NULL, (void **)&data)))
        return 3;
    for (UINT y = 0; y < H; ++y)
        for (UINT x = 0; x < W; ++x)
            data[(Base + y * Pitch) / 4 + x] = color(x, y);
    ID3D12Resource_Unmap(up, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = up, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {Base, {DXGI_FORMAT_R8G8B8A8_UNORM, W, H, 1, Pitch}}};
    D3D12_TEXTURE_COPY_LOCATION tmp = src, dst = src;
    tmp.pResource = gpu;
    dst.pResource = down;
    dst.PlacedFootprint.Footprint.RowPitch = 512;
    D3D12_TEXTURE_COPY_LOCATION first = {.pResource = i0}, second = {.pResource = i1}, third = {.pResource = i2};
    D3D12_BOX box = {3, 2, 0, 11, 8, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &tmp, 1, 3, 0, &src, &box);
    source(gpu);
    box = (D3D12_BOX){1, 3, 0, 9, 9, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &first, 5, 4, 0, &tmp, &box);
    source(i0);
    box = (D3D12_BOX){5, 4, 0, 13, 10, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &second, 2, 1, 0, &first, &box);
    source(i1);
    ID3D12GraphicsCommandList_CopyResource(list, i2, i1);
    source(i2);
    box = (D3D12_BOX){2, 1, 0, 10, 7, 1};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 4, 5, 0, &third, &box);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 4;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(q, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(q, f, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(f, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(down, 0, NULL, (void **)&data)))
        return 5;
    for (UINT y = 0; y < H; ++y)
        for (UINT x = 0; x < W; ++x) {
            UINT expected = x >= 4 && x < 12 && y >= 5 && y < 11 ? color(x - 1, y - 3) : 0;
            if (data[(Base + y * 512) / 4 + x] != expected)
                return 0xee000000 | (y * W + x);
        }
    return 0xc0f12030;
}
