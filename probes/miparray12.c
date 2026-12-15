#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif

#if defined(BLACK_R32_TYPELESS_MIPS)
#define BLACK_R32_MIPS
#define BLACK_STORAGE_ARRAY DXGI_FORMAT_R32_TYPELESS
#define VIEW_FORMAT DXGI_FORMAT_R32_FLOAT
enum { SIDE = 480, HEIGHT = 270, LAYERS = 1, LEVELS = 9, ALIGNMENT = 65536,
       ALLOCATION_BYTES = 0xb0000, ROW_HEIGHT = 1, WORDS = 1 };
static const UINT subresources[] = {0, 2, 1, 3, 4, 6, 5, 8, 7};
#elif defined(BLACK_RG32_MIPS) || defined(BLACK_R32_MIPS)
#ifdef BLACK_RG32_MIPS
#define BLACK_STORAGE_ARRAY DXGI_FORMAT_R32G32_FLOAT
enum { WORDS = 2 };
#else
#define BLACK_STORAGE_ARRAY DXGI_FORMAT_R32_FLOAT
enum { WORDS = 1 };
#endif
enum { SIDE = 960, HEIGHT = 576, LAYERS = 1, LEVELS = 7, ALIGNMENT = 65536,
       ALLOCATION_BYTES = WORDS * 0x2d0000, ROW_HEIGHT = 1 };
static const UINT subresources[] = {0, 2, 1, 3, 4, 6, 5};
#elif defined(BLACK_RGBA16_MIPS)
#define BLACK_STORAGE_ARRAY DXGI_FORMAT_R16G16B16A16_FLOAT
enum { SIDE = 512, LAYERS = 1, LEVELS = 5, ALIGNMENT = 65536, ALLOCATION_BYTES = 0x2b0000, ROW_HEIGHT = 1, WORDS = 2 };
static const UINT subresources[] = {0, 1, 2, 4, 3};
#elif defined(BLACK_RGBA16_ARRAY)
#define BLACK_STORAGE_ARRAY DXGI_FORMAT_R16G16B16A16_FLOAT
enum { SIDE = 256, LAYERS = 6, LEVELS = 8, ALIGNMENT = 65536, ALLOCATION_BYTES = 0x400000, ROW_HEIGHT = 1, WORDS = 2 };
static const UINT subresources[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 47, 46};
#elif defined(BLACK_RGBA32_ARRAY)
#define BLACK_STORAGE_ARRAY BLACK_RGBA32_ARRAY
enum { SIDE = 64, LAYERS = 102, LEVELS = 6, ALIGNMENT = 65536, ALLOCATION_BYTES = 0x880000, ROW_HEIGHT = 1, WORDS = 4 };
static const UINT subresources[] = {0, 1, 2, 3, 4, 5, 6, LAYERS * LEVELS - 1, LAYERS * LEVELS - 2};
#else
enum { SIDE = 256, LAYERS = 102, LEVELS = 6, ALIGNMENT = 4096, ALLOCATION_BYTES = 0x880000, ROW_HEIGHT = 4, WORDS = 1 };
static const UINT subresources[] = {0, 1, 2, 3, 4, 5, 6, LAYERS * LEVELS - 1, LAYERS * LEVELS - 2};
#endif
#if !defined(BLACK_RG32_MIPS) && !defined(BLACK_R32_MIPS)
enum { HEIGHT = SIDE };
#endif
#ifndef VIEW_FORMAT
#define VIEW_FORMAT texture.Format
#endif
enum { COPIES = sizeof(subresources) / sizeof(subresources[0]) };
static const D3D12_RESOURCE_DESC texture = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    .Width = SIDE, .Height = HEIGHT, .DepthOrArraySize = LAYERS, .MipLevels = LEVELS,
#ifdef BLACK_STORAGE_ARRAY
    .Format = BLACK_STORAGE_ARRAY, .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
#else
    .Format = DXGI_FORMAT_BC6H_UF16, .Alignment = ALIGNMENT,
#endif
    .SampleDesc = {1, 0}};

static UINT pattern(UINT subresource, UINT row, UINT word) {
    if (subresource == LAYERS * LEVELS - 2)
        return 0;
    return 0xbc600000u ^ (subresource << 14) ^ (row << 8) ^ word;
}

static UINT64 footprints(ID3D12Device *dev, D3D12_PLACED_SUBRESOURCE_FOOTPRINT *layout) {
    UINT64 base = 0;
    for (UINT i = 0; i < COPIES; ++i) {
        UINT rows;
        UINT64 bytes, total = UINT64_MAX;
        ID3D12Device_GetCopyableFootprints(dev, &texture, subresources[i], 1, base, &layout[i], &rows, &bytes, &total);
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        UINT side = SIDE >> (subresources[i] % LEVELS);
        UINT height = HEIGHT >> (subresources[i] % LEVELS);
        // Four 32-bit words per four-texel BC6H block make each block row exactly side words.
        UINT row = side * WORDS * sizeof(UINT);
        UINT pitch = (row + 255) & ~255u;
        if (total == UINT64_MAX || layout[i].Offset != base || fp->Format != texture.Format || fp->Width != side ||
            fp->Height != height || fp->Depth != 1 || fp->RowPitch != pitch || rows != height / ROW_HEIGHT ||
            bytes != row || total != (rows - 1) * pitch + row)
            return 0;
        base += (total + 511) & ~511ull;
    }
    return base;
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &texture);
    if (info.SizeInBytes != ALLOCATION_BYTES || info.Alignment != ALIGNMENT)
        return 2;
    D3D12_HEAP_DESC memory = {.SizeInBytes = ALLOCATION_BYTES + 65536, .Alignment = 65536,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    ID3D12Heap *heap;
    ID3D12Resource *image, *upload, *read;
    if (FAILED(ID3D12Device_CreateHeap(dev, &memory, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, heap, ALIGNMENT, &texture, D3D12_RESOURCE_STATE_COPY_DEST,
                                                 NULL, &IID_ID3D12Resource, (void **)&image)) || !image)
        return 3;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    if (actual.Dimension != texture.Dimension || actual.Alignment != texture.Alignment ||
        actual.Width != SIDE || actual.Height != HEIGHT || actual.DepthOrArraySize != LAYERS ||
        actual.MipLevels != LEVELS || actual.Format != texture.Format || actual.Flags != texture.Flags ||
        actual.Layout != texture.Layout || actual.SampleDesc.Count != 1 || actual.SampleDesc.Quality)
        return 4;

    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout[COPIES];
    UINT64 size = footprints(dev, layout);
    if (!size)
        return 5;
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *views;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC table = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 4, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &table, &IID_ID3D12DescriptorHeap, (void **)&views)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 6;
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
#if defined(BLACK_RGBA16_MIPS) || defined(BLACK_RG32_MIPS) || defined(BLACK_R32_MIPS)
#ifndef BLACK_R32_TYPELESS_MIPS
    ID3D12Device_CreateShaderResourceView(dev, image, NULL, slot);
#endif
    const D3D12_SHADER_RESOURCE_VIEW_DESC mip_chain = {.Format = VIEW_FORMAT,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D, .Texture2D.MipLevels = LEVELS};
    slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
    ID3D12Device_CreateShaderResourceView(dev, image, &mip_chain, slot);
#else
    const D3D12_SHADER_RESOURCE_VIEW_DESC array = {.Format = texture.Format,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
        .Texture2DArray = {.MipLevels = LEVELS, .ArraySize = LAYERS}};
    const D3D12_SHADER_RESOURCE_VIEW_DESC cubes = {.Format = texture.Format,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,
        .TextureCubeArray = {.MipLevels = LEVELS, .NumCubes = LAYERS / 6}};
    ID3D12Device_CreateShaderResourceView(dev, image, &array, slot);
    slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
    ID3D12Device_CreateShaderResourceView(dev, image, &cubes, slot);
#endif
#ifdef BLACK_STORAGE_ARRAY
    slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
#ifndef BLACK_R32_TYPELESS_MIPS
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, NULL, slot);
#endif
    D3D12_UNORDERED_ACCESS_VIEW_DESC slice = {.Format = VIEW_FORMAT,
#if defined(BLACK_RGBA16_MIPS) || defined(BLACK_RG32_MIPS) || defined(BLACK_R32_MIPS)
        .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D, .Texture2D.MipSlice = LEVELS - 1};
#else
        .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
        .Texture2DArray = {.MipSlice = LEVELS - 1, .FirstArraySlice = LAYERS - 3, .ArraySize = 3}};
#endif
    slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
#ifdef BLACK_MIP_BAD_LEVEL
    slice.Texture2D.MipSlice = LEVELS;
#elif defined(BLACK_MIP_BAD_FORMAT)
    slice.Format = DXGI_FORMAT_R16G16_FLOAT;
#elif defined(BLACK_MIP_BAD_PLANE)
    slice.Texture2D.PlaneSlice = 1;
#endif
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &slice, slot);
#endif

#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    ID3D12Resource *back;
    ID3D12DescriptorHeap *rtv;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    const D3D12_DESCRIPTOR_HEAP_DESC color = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&back)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &color, &IID_ID3D12DescriptorHeap, (void **)&rtv)))
        return 10;
    D3D12_CPU_DESCRIPTOR_HANDLE target = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    ID3D12Device_CreateRenderTargetView(dev, back, NULL, target);
    D3D12_RESOURCE_BARRIER open = {.Transition = {back, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &open);
    const float pixel[4] = {1.f, 0.f, 1.f, 1.f};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target, pixel, 0, NULL);
#endif
    D3D12_RANGE none = {0, 0};
    void *data;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &data)) || !data)
        return 7;
    for (UINT i = 0; i < COPIES; ++i) {
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        for (UINT y = 0; y < fp->Height / ROW_HEIGHT; ++y) {
            UINT *row = (UINT *)((BYTE *)data + layout[i].Offset + y * fp->RowPitch);
            for (UINT x = 0; x < fp->Width * WORDS; ++x)
                row[x] = pattern(subresources[i], y, x);
        }
    }
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION sub = {.pResource = image};
    D3D12_TEXTURE_COPY_LOCATION placed = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT};
    // Reading an unwritten level must preserve the populated levels of the same image.
    for (UINT i = 0; i + 1 < COPIES; ++i) {
#ifdef BLACK_MIP_CLEAR
        if (i == 1)
            continue;
#endif
        sub.SubresourceIndex = subresources[i];
        placed.PlacedFootprint = layout[i];
#ifdef BLACK_COPY_BOX
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        const D3D12_BOX box = {0, 0, 0, fp->Width, fp->Height, 1};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &sub, 0, 0, 0, &placed, &box);
#else
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &sub, 0, 0, 0, &placed, NULL);
#endif
    }
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                       D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
#ifdef BLACK_STORAGE_ARRAY
    barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
#ifdef BLACK_MIP_CLEAR
    ID3D12DescriptorHeap *mirror;
    table.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_NONE;
    table.NumDescriptors = 1;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &table, &IID_ID3D12DescriptorHeap, (void **)&mirror)))
        return 16;
    D3D12_CPU_DESCRIPTOR_HANDLE cpu_uav = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(mirror);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu_uav = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
    gpu_uav.ptr += 3 * ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
#ifdef BLACK_MIP_STALE
    slice.Texture2D.MipSlice--;
#endif
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &slice, cpu_uav);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    const float changed[4] = {0.5f, -1.f, 0.f, 1.f};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, gpu_uav, cpu_uav, image, changed, 0, NULL);
    barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    sub.SubresourceIndex = subresources[1];
    placed.PlacedFootprint = layout[1];
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &sub, 0, 0, 0, &placed, NULL);
    barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
#endif
    barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
#endif
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
#ifdef BLACK_COPY_IMAGE
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC copy_desc = texture;
    copy_desc.Alignment = 0;
    ID3D12Resource *copy;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &copy_desc, D3D12_RESOURCE_STATE_COMMON,
                                                   NULL, &IID_ID3D12Resource, (void **)&copy)))
        return 11;
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = copy};
    for (UINT i = 0; i < COPIES; ++i) {
        sub.SubresourceIndex = subresources[i];
        dst.SubresourceIndex = (subresources[i] + LEVELS) % (LAYERS * LEVELS);
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        const D3D12_BOX box = {0, 0, 0, fp->Width, fp->Height, 1};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &sub, (i & 1) ? &box : NULL);
    }
    barrier.Transition.pResource = copy;
    barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    sub.pResource = copy;
#endif
    placed.pResource = read;
    for (UINT i = COPIES; i-- > 0;) {
        sub.SubresourceIndex = subresources[i];
        placed.PlacedFootprint = layout[i];
#ifdef BLACK_COPY_IMAGE
        sub.SubresourceIndex = (subresources[i] + LEVELS) % (LAYERS * LEVELS);
#endif
#ifdef BLACK_COPY_BOX
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        const D3D12_BOX box = {0, 0, 0, fp->Width, fp->Height, 1};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &placed, 0, 0, 0, &sub, &box);
#else
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &placed, 0, 0, 0, &sub, NULL);
#endif
    }
#ifdef BLACK_REMOTE_BLIT
    D3D12_RESOURCE_BARRIER close = {.Transition = {back, 0, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &close);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 12;
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12Resource_Release(back);
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &data)) || !data)
        return 9;
    UINT checked = 0;
    for (UINT i = 0; i < COPIES; ++i) {
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layout[i].Footprint;
        for (UINT y = 0; y < fp->Height / ROW_HEIGHT; ++y) {
            const UINT *row = (const UINT *)((const BYTE *)data + layout[i].Offset + y * fp->RowPitch);
            for (UINT x = 0; x < fp->Width * WORDS; ++x, ++checked) {
                UINT expected = pattern(subresources[i], y, x);
#ifdef BLACK_MIP_CLEAR
                if (subresources[i] == LEVELS - 1)
                    expected = (x % WORDS) ? 0xbf800000u : 0x3f000000u;
#endif
                if (row[x] != expected)
                    return 0xee000000u | checked;
            }
        }
    }
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
#ifdef BLACK_MIP_CLEAR
    ID3D12DescriptorHeap_Release(mirror);
#endif
    ID3D12DescriptorHeap_Release(views);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
#ifdef BLACK_COPY_IMAGE
    if (ID3D12Resource_Release(copy))
        return 12;
#endif
    if (ID3D12Resource_Release(image) || ID3D12Heap_Release(heap) || ID3D12Device_Release(dev))
        return 10;
#ifdef BLACK_RGBA32_ARRAY
    return 0x13000000u | ((UINT)texture.Format << 20) | checked;
#else
    return 0x12000000u | checked;
#endif
}
