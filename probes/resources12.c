#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

static ID3D12Device *dev;
static ID3D12Heap *heap;
static D3D12_CPU_DESCRIPTOR_HANDLE srv, rtv, dsv;
static const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
static const D3D12_RESOURCE_DESC base = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 32, .Height = 32,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}};

static HRESULT create(const D3D12_RESOURCE_DESC *d, int placed, ID3D12Resource **out) {
    if (placed)
        return ID3D12Device_CreatePlacedResource(dev, heap, 4 << 20, d, 0, NULL,
                                                  &IID_ID3D12Resource, (void **)out);
    return ID3D12Device_CreateCommittedResource(dev, &local, 0, d, 0, NULL,
                                                 &IID_ID3D12Resource, (void **)out);
}

static int check(ID3D12Resource *r, const D3D12_RESOURCE_DESC *d, UINT levels) {
    D3D12_RESOURCE_DESC a = ID3D12Resource_GetDesc(r);
    return a.Width == d->Width && a.Height == d->Height && a.Format == d->Format &&
           a.Dimension == d->Dimension && a.DepthOrArraySize == d->DepthOrArraySize &&
           a.MipLevels == levels && a.SampleDesc.Count == d->SampleDesc.Count && a.Flags == d->Flags;
}

// Independent DXGI expectations. Zero entries are typed, except view-only and unmapped codes below.
static const BYTE typed[192] = {
    [1]=2, [5]=6, [9]=10, [15]=16, [19]=20, [23]=24, [27]=28, [33]=34,
    [39]=41, [44]=45, [48]=49, [53]=54, [60]=61, [70]=71, [73]=74,
    [76]=77, [79]=80, [82]=83, [90]=87, [92]=88, [94]=95, [97]=98};

static UINT formats(UINT *accepted) {
    for (UINT i = 1; i < sizeof(typed); ++i) {
        if (i == 21 || i == 22 || i == 46 || i == 47 || i == 66 || i == 89 ||
            i == 106 || (i >= 110 && i != 115 && i != 130 && i != 191))
            continue;
        D3D12_RESOURCE_DESC d = base;
        d.Format = i;
        DXGI_FORMAT view = typed[i] ? typed[i] : i;
        if (view == 20 || view == 40 || view == 45 || view == 55)
            d.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        D3D12_RESOURCE_ALLOCATION_INFO alloc = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &d);
        if (alloc.Alignment != 65536 || alloc.SizeInBytes < 65536)
            return 0x100 + i;
        HRESULT expected = create(&d, 0, NULL);
        if (expected != create(&d, 1, NULL))
            return 0x200 + i;
        for (int placed = 0; placed < 2; ++placed) {
            ID3D12Resource *image = (void *)(uintptr_t)1;
            HRESULT hr = create(&d, placed, &image);
            if (expected == DXGI_ERROR_UNSUPPORTED && hr == expected && !image) {
                // RGB32, BC, packed, depth/stencil and YCbCr are adapter-dependent.
                if (i <= 65 && !(i >= 5 && i <= 8) && i != 44 && i != 45)
                    return 0x300 + i;
                continue;
            }
            if (expected != S_FALSE || hr != S_OK || !image || !check(image, &d, 1))
                return 0x400 + i;
            if (d.Flags) {
                D3D12_DEPTH_STENCIL_VIEW_DESC v = {.Format = view, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
                ID3D12Device_CreateDepthStencilView(dev, image, &v, dsv);
                if (i == 19 || i == 44) {
                    D3D12_SHADER_RESOURCE_VIEW_DESC plane = {.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
                        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
                    for (UINT p = 0; p < 2; ++p) {
                        plane.Format = i + 2 + p;
                        plane.Texture2D.PlaneSlice = p;
                        ID3D12Device_CreateShaderResourceView(dev, image, &plane, srv);
                    }
                }
            } else if ((i >= 103 && i <= 105) || i == 130) {
                D3D12_SHADER_RESOURCE_VIEW_DESC plane = {.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
                    .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
                plane.Format = i == 103 || i == 130 ? DXGI_FORMAT_R8_UNORM : DXGI_FORMAT_R16_UNORM;
                ID3D12Device_CreateShaderResourceView(dev, image, &plane, srv);
                plane.Texture2D.PlaneSlice = 1;
                plane.Format = i == 103 || i == 130 ? DXGI_FORMAT_R8G8_UNORM : DXGI_FORMAT_R16G16_UNORM;
                ID3D12Device_CreateShaderResourceView(dev, image, &plane, srv);
            } else if (i != 68 && i != 69 && (i < 103 || i == 115 || i == 191)) {
                D3D12_SHADER_RESOURCE_VIEW_DESC v = {.Format = view, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
                    .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
                ID3D12Device_CreateShaderResourceView(dev, image, &v, srv);
            }
            if (ID3D12Resource_Release(image))
                return 0x500 + i;
            *accepted += placed;
        }
    }
    return 0;
}

static int views(int placed) {
    ID3D12Resource *image;
    D3D12_RESOURCE_DESC d = base;
    d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE1D;
    d.Format = DXGI_FORMAT_R16_TYPELESS;
    d.Height = 1;
    d.DepthOrArraySize = 4;
    d.MipLevels = 0;
    d.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if (create(&d, placed, &image) || !check(image, &d, 6)) return 1;
    D3D12_SHADER_RESOURCE_VIEW_DESC s = {.Format = DXGI_FORMAT_R16_UNORM,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1DARRAY, .Shader4ComponentMapping = 5768,
        .Texture1DArray = {1, 3, 1, 2, 0}};
    D3D12_RENDER_TARGET_VIEW_DESC r = {.Format = DXGI_FORMAT_R16_FLOAT,
        .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1DARRAY, .Texture1DArray = {1, 2, 1}};
    D3D12_UNORDERED_ACCESS_VIEW_DESC u = {.Format = DXGI_FORMAT_R16_UINT,
        .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE1DARRAY, .Texture1DArray = {2, 0, 4}};
    ID3D12Device_CreateShaderResourceView(dev, image, &s, srv);
    ID3D12Device_CreateRenderTargetView(dev, image, &r, rtv);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &u, srv);
    ID3D12Resource_Release(image);
    d = base;
    d.DepthOrArraySize = 12;
    d.Format = DXGI_FORMAT_R8G8B8A8_TYPELESS;
    d.MipLevels = 4;
    d.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if (create(&d, placed, &image) || !check(image, &d, 4)) return 2;
    s.Format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    s.ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBE;
    s.TextureCube = (D3D12_TEXCUBE_SRV){0, 4, 0};
    ID3D12Device_CreateShaderResourceView(dev, image, &s, srv);
    s.ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBEARRAY;
    s.TextureCubeArray = (D3D12_TEXCUBE_ARRAY_SRV){1, 3, 6, 1, 0};
    ID3D12Device_CreateShaderResourceView(dev, image, &s, srv);
    r.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    r.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY;
    r.Texture2DArray = (D3D12_TEX2D_ARRAY_RTV){2, 3, 1, 0};
    ID3D12Device_CreateRenderTargetView(dev, image, &r, rtv);
    u.Format = DXGI_FORMAT_R8G8B8A8_UINT;
    u.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
    u.Texture2DArray = (D3D12_TEX2D_ARRAY_UAV){2, 4, 8, 0};
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &u, srv);
    ID3D12Resource_Release(image);
    d = base;
    d.DepthOrArraySize = 2;
    d.Format = DXGI_FORMAT_R32_TYPELESS;
    d.SampleDesc.Count = 4;
    d.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    if (create(&d, placed, &image) || !check(image, &d, 1)) return 3;
    D3D12_DEPTH_STENCIL_VIEW_DESC z = {.Format = DXGI_FORMAT_D32_FLOAT,
        .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY, .Texture2DMSArray = {1, 1}};
    ID3D12Device_CreateDepthStencilView(dev, image, &z, dsv);
    s.Format = DXGI_FORMAT_R32_FLOAT;
    s.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY;
    s.Texture2DMSArray = (D3D12_TEX2DMS_ARRAY_SRV){0, 2};
    ID3D12Device_CreateShaderResourceView(dev, image, &s, srv);
    ID3D12Resource_Release(image);
    return 0;
}

// Upload and read back a nonzero mip with two Z slices. Check every texel, skipping row padding.
static int volume(int placed) {
    D3D12_RESOURCE_DESC d = base;
    d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    d.DepthOrArraySize = 8;
    d.MipLevels = 0;
    d.Format = DXGI_FORMAT_R32_UINT;
    d.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    ID3D12Resource *image, *upload, *read;
    if (create(&d, placed, &image) || !check(image, &d, 6)) return 1;
    D3D12_UNORDERED_ACCESS_VIEW_DESC u = {.Format = d.Format,
        .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D, .Texture3D = {2, 0, 2}};
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &u, srv);
    D3D12_TEXTURE_COPY_LOCATION gpu = {.pResource = image, .SubresourceIndex = 2};
    D3D12_TEXTURE_COPY_LOCATION cpu = {.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT};
    UINT64 bytes;
    ID3D12Device_GetCopyableFootprints(dev, &d, 2, 1, 0, &cpu.PlacedFootprint, NULL, NULL, &bytes);
    if (bytes != 15 * 256 + 32 || cpu.PlacedFootprint.Footprint.Depth != 2) return 2;
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_HEAP_PROPERTIES src = {.Type = D3D12_HEAP_TYPE_UPLOAD}, dst = {.Type = D3D12_HEAP_TYPE_READBACK};
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    D3D12_COMMAND_QUEUE_DESC direct = {0};
    if (ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue) ||
        ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool) ||
        ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list) ||
        ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence) ||
        ID3D12Device_CreateCommittedResource(dev, &src, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
            &IID_ID3D12Resource, (void **)&upload) ||
        ID3D12Device_CreateCommittedResource(dev, &dst, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, NULL,
            &IID_ID3D12Resource, (void **)&read)) return 3;
    UINT *data;
    if (ID3D12Resource_Map(upload, 0, NULL, (void **)&data)) return 4;
    for (UINT y = 0; y < 16; ++y)
        for (UINT x = 0; x < 8; ++x)
            data[y * 64 + x] = 0xcafe0000u | (y << 8) | x;
    ID3D12Resource_Unmap(upload, 0, NULL);
    cpu.pResource = upload;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &gpu, 0, 0, 0, &cpu, NULL);
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, UINT32_MAX, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
    cpu.pResource = read;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &cpu, 0, 0, 0, &gpu, NULL);
    if (ID3D12GraphicsCommandList_Close(list)) return 5;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (ID3D12CommandQueue_Signal(queue, fence, 1) || ID3D12Fence_SetEventOnCompletion(fence, 1, NULL) ||
        ID3D12Resource_Map(read, 0, NULL, (void **)&data)) return 6;
    for (UINT y = 0; y < 16; ++y)
        for (UINT x = 0; x < 8; ++x)
            if (data[y * 64 + x] != (0xcafe0000u | (y << 8) | x)) return 7;
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(image);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    return 0;
}

uint64_t entry(void) {
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) return 1;
    D3D12_HEAP_DESC h = {.SizeInBytes = 8 << 20, .Alignment = 4 << 20, .Properties = local};
    if (ID3D12Device_CreateHeap(dev, &h, &IID_ID3D12Heap, (void **)&heap)) return 2;
    ID3D12DescriptorHeap *tables[3];
    for (UINT i = 0; i < 3; ++i) {
        D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = i ? i + 1 : 0, .NumDescriptors = 1};
        if (ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap, (void **)&tables[i])) return 3;
        D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(tables[i]);
        if (i == 0) srv = slot;
        if (i == 1) rtv = slot;
        if (i == 2) dsv = slot;
    }
    UINT accepted = 0, error = formats(&accepted);
    if (error) return error;
    for (int placed = 0; placed < 2; ++placed) {
        if ((error = views(placed))) return 0x600 + error;
        if ((error = volume(placed))) return 0x700 + error;
    }
    for (UINT i = 0; i < 3; ++i) ID3D12DescriptorHeap_Release(tables[i]);
    if (ID3D12Heap_Release(heap) || ID3D12Device_Release(dev)) return 4;
#ifdef BLACK_FORMAT_COUNT
    return 0xd3120000u | accepted;
#else
    // Adapter-specific optional formats do not change the number of verified texels.
    return accepted >= 59 ? 0xd3120100 : 5;
#endif
}
