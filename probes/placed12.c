#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(offsetof(ID3D12Device1Vtbl, SetResidencyPriority) == 46 * 8 &&
               sizeof(D3D12_RESIDENCY_PRIORITY) == 4, "D3D12 residency ABI");

enum { SIDE = 64, PITCH = 4 * SIDE, BYTES = SIDE * PITCH, PAGE = 65536 };
static const D3D12_RESOURCE_DESC target = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
    .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
    .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 2 * BYTES, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static const D3D12_CLEAR_VALUE colors[] = {
    {.Format = DXGI_FORMAT_R8G8B8A8_UNORM, .Color = {1, 0, 0, 1}},
    {.Format = DXGI_FORMAT_R8G8B8A8_UNORM, .Color = {0, 1, 1, 1}}};

static HRESULT place(ID3D12Device *dev, ID3D12Heap *heap, UINT64 off,
                     const D3D12_RESOURCE_DESC *desc, ID3D12Resource **out) {
    BOOL rt = !!(desc->Flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    return ID3D12Device_CreatePlacedResource(dev, heap, off, desc,
        rt ? D3D12_RESOURCE_STATE_RENDER_TARGET : D3D12_RESOURCE_STATE_COMMON,
        rt ? &colors[off == PAGE] : NULL, &IID_ID3D12Resource, (void **)out);
}

static int storage_target(ID3D12Device *dev, DXGI_FORMAT format, UINT width, UINT height, UINT pages) {
    D3D12_RESOURCE_DESC texture = target;
    texture.Width = width;
    texture.Height = height;
    texture.Format = format;
    texture.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (info.SizeInBytes < pages * PAGE || info.Alignment != PAGE)
        return 0;
    D3D12_HEAP_DESC desc = {.SizeInBytes = info.SizeInBytes, .Alignment = info.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    ID3D12Resource *image;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap) != S_OK ||
        ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                         NULL, &IID_ID3D12Resource, (void **)&image) != S_OK || !image)
        return 0;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    return actual.Width == width && actual.Height == height && actual.Format == format &&
           actual.Flags == texture.Flags && ID3D12Resource_Release(image) == 0 && ID3D12Heap_Release(heap) == 0;
}

static int full_size(ID3D12Device *dev, DXGI_FORMAT format, UINT width, UINT height, UINT pages, BOOL storage) {
    D3D12_RESOURCE_DESC texture = target;
    texture.Width = width;
    texture.Height = height;
    texture.Format = format;
    D3D12_CLEAR_VALUE clear = {.Format = format, .Color = {0, 0, 0, 1}};
    if (storage)
        texture.Flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (info.SizeInBytes < pages * PAGE || info.Alignment != PAGE)
        return 0;
    D3D12_HEAP_DESC desc = {.SizeInBytes = info.SizeInBytes, .Alignment = info.Alignment,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    ID3D12Resource *image;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap) != S_OK)
        return 0;
    ID3D12Device1 *device1;
    ID3D12Pageable *object = (ID3D12Pageable *)heap;
    D3D12_RESIDENCY_PRIORITY priority = D3D12_RESIDENCY_PRIORITY_LOW;
    if (FAILED(ID3D12Device_QueryInterface(dev, &IID_ID3D12Device1, (void **)&device1)) ||
        ID3D12Device1_SetResidencyPriority(device1, 1, &object, &priority) != S_OK ||
        ID3D12Device_CreatePlacedResource(dev, heap, 0, &texture, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                         &clear, &IID_ID3D12Resource, (void **)&image) != S_OK || !image)
        return 0;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    priority = D3D12_RESIDENCY_PRIORITY_HIGH + 65535;
    if (ID3D12Device1_SetResidencyPriority(device1, 1, &object, &priority) != S_OK)
        return 0;
    ID3D12Device1_Release(device1);
    return actual.Width == texture.Width && actual.Height == texture.Height &&
           actual.Flags == texture.Flags && actual.Format == texture.Format &&
           ID3D12Resource_Release(image) == 0 && ID3D12Heap_Release(heap) == 0;
}

#ifdef BLACK_SIMULTANEOUS
static int simultaneous(ID3D12Device *dev) {
    D3D12_HEAP_DESC desc = {.SizeInBytes = 32 << 20, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = 1472, .Height = 960, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8_TYPELESS, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS};
    ID3D12Heap *heap;
    ID3D12Resource *image;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap) != S_OK ||
        ID3D12Device_CreatePlacedResource(dev, heap, 0x1d50000, &tex, D3D12_RESOURCE_STATE_COPY_DEST,
                                         NULL, &IID_ID3D12Resource, (void **)&image) != S_OK || !image)
        return 0;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    D3D12_HEAP_PROPERTIES props;
    D3D12_HEAP_FLAGS flags;
    return actual.Dimension == tex.Dimension && actual.Width == tex.Width && actual.Height == tex.Height &&
           actual.Flags == tex.Flags && actual.Format == tex.Format && actual.MipLevels == 1 &&
           actual.DepthOrArraySize == 1 && actual.SampleDesc.Count == 1 &&
           ID3D12Resource_GetHeapProperties(image, &props, &flags) == S_OK &&
           flags == desc.Flags && props.Type == desc.Properties.Type &&
           ID3D12Resource_Release(image) == 0 && ID3D12Heap_Release(heap) == 0;
}
#endif

static int priorities(ID3D12Device *device, ID3D12DescriptorHeap *views, ID3D12Resource *committed,
                      ID3D12Resource *placed) {
    ID3D12Device1 *dev;
    if (FAILED(ID3D12Device_QueryInterface(device, &IID_ID3D12Device1, (void **)&dev)))
        return 0;
    ID3D12Pageable *objects[] = {(ID3D12Pageable *)committed, (ID3D12Pageable *)views};
    D3D12_RESIDENCY_PRIORITY values[] = {D3D12_RESIDENCY_PRIORITY_NORMAL + 3,
                                         D3D12_RESIDENCY_PRIORITY_HIGH + 65535};
    if (ID3D12Device1_SetResidencyPriority(dev, 0, NULL, NULL) != S_OK ||
        ID3D12Device1_SetResidencyPriority(dev, 2, objects, values) != S_OK ||
        ID3D12Device1_SetResidencyPriority(dev, 1, NULL, values) != E_INVALIDARG ||
        ID3D12Device1_SetResidencyPriority(dev, 1, objects, NULL) != E_INVALIDARG ||
        ID3D12Device1_SetResidencyPriority(dev, UINT32_MAX, objects, values) != E_INVALIDARG)
        return 0;
    objects[1] = NULL;
    if (ID3D12Device1_SetResidencyPriority(dev, 2, objects, values) != E_INVALIDARG)
        return 0;
    objects[1] = (ID3D12Pageable *)device;
    if (ID3D12Device1_SetResidencyPriority(dev, 2, objects, values) != E_INVALIDARG)
        return 0;
    objects[1] = (ID3D12Pageable *)placed;
    if (ID3D12Device1_SetResidencyPriority(dev, 2, objects, values) != E_INVALIDARG)
        return 0;
    ID3D12Device1_Release(dev);
    return 1;
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
#ifdef BLACK_SIMULTANEOUS
    if (!simultaneous(dev))
        return 17;
#endif
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &target);
    if (info.SizeInBytes < PAGE || info.Alignment != PAGE)
        return 2;
    if (!storage_target(dev, DXGI_FORMAT_R16_UNORM, 1024, 1024, 32) ||
        !storage_target(dev, DXGI_FORMAT_R8_UINT, 1920, 1080, 32) ||
        !full_size(dev, DXGI_FORMAT_R16G16B16A16_FLOAT, 1920, 1080, 254, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R32_FLOAT, 960, 540, 32, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R16G16B16A16_UNORM, 1920, 1080, 254, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R8G8B8A8_UNORM, 1920, 1080, 127, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R10G10B10A2_UNORM, 1280, 720, 57, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R11G11B10_FLOAT, 768, 768, 36, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R16_FLOAT, 512, 512, 8, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R8G8_UNORM, 2048, 2048, 128, FALSE) ||
        !full_size(dev, DXGI_FORMAT_R16G16_FLOAT, 1280, 720, 57, TRUE) ||
        !full_size(dev, DXGI_FORMAT_R8_UNORM, 384, 384, 3, TRUE))
        return 15;
    D3D12_HEAP_DESC desc = {.SizeInBytes = 4 << 20, .Alignment = 4 << 20,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    ID3D12Heap *sample, *heap;
    if (ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, NULL) != S_FALSE ||
        FAILED(ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&sample)))
        return 3;
    desc.SizeInBytes = 2 * info.SizeInBytes;
    desc.Alignment = PAGE;
    desc.Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED;
    if (FAILED(ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap)) ||
        ID3D12Heap_GetDesc(heap).Flags != desc.Flags)
        return 4;
    D3D12_RESOURCE_DESC plain = target;
    plain.Flags = 0;
    plain.Alignment = 4096;
    ID3D12Resource *bad = (ID3D12Resource *)(uintptr_t)1, *tmp, *images[2];
    if (place(dev, sample, 0, &buffer, &bad) != E_INVALIDARG || bad ||
        place(dev, sample, 0, &target, &bad) != E_INVALIDARG || bad ||
        place(dev, heap, 0, &plain, &bad) != E_INVALIDARG || bad ||
        place(dev, heap, 1, &target, &bad) != E_INVALIDARG || bad ||
        place(dev, heap, UINT64_MAX - (PAGE - 1), &target, &bad) != E_INVALIDARG || bad ||
        place(dev, heap, 2 * PAGE, &target, &bad) != E_INVALIDARG || bad)
        return 5;
    if (place(dev, sample, 4096, &plain, &tmp) != S_OK ||
        place(dev, sample, 0, &plain, &bad) != S_OK || ID3D12Resource_Release(bad) ||
        place(dev, sample, 8192, &plain, &bad) != S_OK || ID3D12Resource_Release(bad) ||
        ID3D12Resource_Release(tmp) != 0 || ID3D12Heap_Release(sample) != 0)
        return 6;
    if (place(dev, heap, 0, &target, NULL) != S_FALSE ||
        place(dev, heap, 0, &target, &tmp) != S_OK || ID3D12Resource_AddRef(tmp) != 2 ||
        ID3D12Resource_Release(tmp) != 1 || place(dev, heap, 0, &target, &bad) != S_OK || ID3D12Resource_Release(bad) ||
        ID3D12Resource_Release(tmp) != 0)
        return 7;
    for (UINT i = 0; i < 2; i++)
        if (place(dev, heap, PAGE * i, &target, &images[i]) != S_OK)
            return 8;
    if (ID3D12Heap_Release(heap) != 0)
        return 9;
    D3D12_HEAP_PROPERTIES props;
    D3D12_HEAP_FLAGS flags;
    if (FAILED(ID3D12Resource_GetHeapProperties(images[1], &props, &flags)) ||
        flags != desc.Flags || props.Type != D3D12_HEAP_TYPE_DEFAULT ||
        ID3D12Resource_GetDesc(images[0]).Format != target.Format ||
        ID3D12Resource_GetGPUVirtualAddress(images[0]) != 0)
        return 10;

    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtv;
    ID3D12Resource *read;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&rtv)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 11;
    if (!priorities(dev, rtv, read, images[0]))
        return 16;
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, views.Type);
    for (UINT i = 0; i < 2; i++, handle.ptr += stride) {
        ID3D12Device_CreateRenderTargetView(dev, images[i], NULL, handle);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &handle, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, handle, colors[i].Color, 0, NULL);
    }
    for (UINT i = 0; i < 2; i++) {
        D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            .Transition = {images[i], D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                           D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE}};
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = images[i]};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {i * BYTES, {target.Format, SIDE, SIDE, 1, PITCH}}};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    }
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 12;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    void *mapped;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
        return 13;
    for (UINT i = 0; i < 2 * SIDE * SIDE; i++)
        if (((const UINT *)mapped)[i] != (i < SIDE * SIDE ? 0xff0000ffu : 0xffffff00u))
            return 0xeeee0000u | i;
    D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(images[0]) != 0 || ID3D12Resource_Release(images[1]) != 0 ||
        ID3D12Device_Release(dev) != 0)
        return 14;
    return 0x12000000u | (2 * SIDE * SIDE);
}
