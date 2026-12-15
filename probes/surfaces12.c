#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdint.h>

enum { W = 1920, H = 1080, PITCH = W * 4, SPAN = PITCH * H, SMALL = 64 * 32 * 4 };
static const D3D12_HEAP_PROPERTIES gpu = {
    .Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES host = {
    .Type = D3D12_HEAP_TYPE_READBACK, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES writer = {
    .Type = D3D12_HEAP_TYPE_UPLOAD, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const float red[] = {1, 0, 0, 1}, green[] = {0, 1, 0, 1};
static const D3D12_DESCRIPTOR_HEAP_DESC rtv_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                                    .NumDescriptors = 3};
static const D3D12_DESCRIPTOR_HEAP_DESC view_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                                                     .NumDescriptors = 4};
static void barrier(ID3D12GraphicsCommandList *list, ID3D12Resource *resource, UINT from, UINT to) {
    D3D12_RESOURCE_BARRIER b = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, from, to}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static void transfer(ID3D12GraphicsCommandList *list, ID3D12Resource *image, ID3D12Resource *buffer,
                     UINT offset, DXGI_FORMAT format, int small, int upload) {
    D3D12_TEXTURE_COPY_LOCATION texture = {.pResource = image,
                                           .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION placed = {
        .pResource = buffer,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {offset, {format, small ? 64 : W, small ? 32 : H, 1, small ? 256 : PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, upload ? &texture : &placed, 0, 0, 0,
                                                upload ? &placed : &texture, NULL);
}

uint64_t entry(void) {
    ID3D12Device *d, *owner;
    ID3D12CommandQueue *q;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *f;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&d)) ||
        FAILED(ID3D12Device_CreateCommandQueue(d, &direct, &IID_ID3D12CommandQueue, (void **)&q)) ||
        FAILED(
            ID3D12Device_CreateCommandAllocator(d, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(d, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(d, 0, 0, &IID_ID3D12Fence, (void **)&f)))
        return 1;
    ID3D12DescriptorHeap *rtv, *views;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(d, &rtv_desc, &IID_ID3D12DescriptorHeap,
                                                 (void **)&rtv)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(d, &view_desc, &IID_ID3D12DescriptorHeap,
                                                 (void **)&views)))
        return 2;
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    D3D12_CPU_DESCRIPTOR_HANDLE v = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    UINT ri = ID3D12Device_GetDescriptorHandleIncrementSize(d, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    UINT vi = ID3D12Device_GetDescriptorHandleIncrementSize(d, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12Resource *main, *color[2], *read, *upload;
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                                .Width = 64,
                                .Height = 32,
                                .DepthOrArraySize = 1,
                                .MipLevels = 1,
                                .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                .SampleDesc = {1, 0},
                                .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
#ifdef BLACK_WITH_SWAP
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64,
                                     .Height = 32,
                                     .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                     .SampleDesc = {1, 0},
                                     .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
                                     .BufferCount = 2,
                                     .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)q, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&main)))
        return 3;
#else
    if (FAILED(ID3D12Device_CreateCommittedResource(d, &gpu, 0, &desc, 4, NULL, &IID_ID3D12Resource,
                                                    (void **)&main)))
        return 3;
#endif
    ID3D12Device_CreateRenderTargetView(d, main, NULL, h);
    D3D12_CPU_DESCRIPTOR_HANDLE target[2];
    desc.Width = W;
    desc.Height = H;
    for (unsigned i = 0; i < 2; i++) {
        DXGI_FORMAT fmt = i ? DXGI_FORMAT_B8G8R8A8_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;
        desc.Format = i ? DXGI_FORMAT_B8G8R8A8_TYPELESS : fmt;
        desc.Flags = i ? 1 : 5;
        D3D12_CLEAR_VALUE clear = {.Format = fmt, .Color = {1, 0, 0, 1}};
        if (FAILED(ID3D12Device_CreateCommittedResource(d, &gpu, 0, &desc, 4, &clear,
                                                        &IID_ID3D12Resource, (void **)&color[i])))
            return 4 + i;
        D3D12_RESOURCE_DESC info = ID3D12Resource_GetDesc(color[i]);
        D3D12_HEAP_PROPERTIES props;
        D3D12_HEAP_FLAGS flags;
        ID3D12Resource *self;
        if (info.Width != W || info.Height != H || info.Format != desc.Format ||
            info.Flags != desc.Flags || ID3D12Resource_GetGPUVirtualAddress(color[i]) ||
            FAILED(ID3D12Resource_GetHeapProperties(color[i], &props, &flags)) || props.Type != 1 ||
            flags || FAILED(ID3D12Resource_GetDevice(color[i], &IID_ID3D12Device, (void **)&owner)) ||
            owner != d ||
            FAILED(ID3D12Resource_QueryInterface(color[i], &IID_ID3D12Resource, (void **)&self)) ||
            self != color[i] || ID3D12Resource_Release(self) != 1)
            return 6 + i;
        ID3D12Device_Release(owner);
        target[i].ptr = h.ptr + (i + 1) * ri;
        D3D12_RENDER_TARGET_VIEW_DESC td = {.Format = fmt,
                                            .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
        ID3D12Device_CreateRenderTargetView(d, color[i], i ? &td : NULL, target[i]);
        D3D12_SHADER_RESOURCE_VIEW_DESC sd = {.Format = fmt,
                                              .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
                                              .Shader4ComponentMapping =
                                                  D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                                              .Texture2D = {0, 1, 0, 0}};
        ID3D12Device_CreateShaderResourceView(d, color[i], i ? &sd : NULL, v);
        v.ptr += vi;
    }
    D3D12_UNORDERED_ACCESS_VIEW_DESC ua = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                           .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateUnorderedAccessView(d, color[0], NULL, &ua, v);
    if (main == color[0] || main == color[1] || color[0] == color[1])
        return 8;
    D3D12_RESOURCE_DESC buf = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
                               .Width = 2 * SPAN + SMALL,
                               .Height = 1,
                               .DepthOrArraySize = 1,
                               .MipLevels = 1,
                               .SampleDesc = {1, 0},
                               .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommittedResource(d, &host, 0, &buf, 0x400, NULL, &IID_ID3D12Resource,
                                                    (void **)&read)))
        return 9;
    buf.Width = SPAN;
    if (FAILED(ID3D12Device_CreateCommittedResource(d, &writer, 0, &buf, 0xac3, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)))
        return 10;
    uint32_t *pixels;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&pixels)))
        return 11;
    pixels[0] = 0xff112233;
    pixels[SPAN / 4 - 1] = 0xff445566;
    ID3D12Resource_Unmap(upload, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &target[0], 0, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target[0], red, 0, NULL);
    barrier(list, color[0], 4, 8);
    D3D12_RESOURCE_BARRIER u = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {color[0]}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &u);
    barrier(list, color[0], 8, 0x800);
    transfer(list, color[0], read, 0, 28, 0, 0);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target[1], red, 0, NULL);
    barrier(list, color[1], 4, 0x800);
    transfer(list, color[1], read, SPAN, 90, 0, 0);
    barrier(list, color[0], 0x800, 0x400);
    transfer(list, color[0], upload, 0, 28, 0, 1);
    barrier(list, color[0], 0x400, 0x800);
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 12;
    ID3D12CommandQueue_ExecuteCommandLists(q, 1, cmd);
    if (ID3D12Resource_Release(color[1]) != 0 || FAILED(ID3D12CommandQueue_Signal(q, f, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(f, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&pixels)))
        return 13;
    for (unsigned i = 0; i < SPAN / 4; i += 997)
        if (pixels[i] != 0xff0000ffu || pixels[i + SPAN / 4] != 0xffff0000u)
            return 14;
    ID3D12Resource_Unmap(read, 0, NULL);
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 15;
#ifdef BLACK_WITH_SWAP
    barrier(list, main, 0, 4);
#endif
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, h, green, 0, NULL);
    transfer(list, color[0], read, 0, 28, 0, 0);
    barrier(list, main, 4, 0x800);
    transfer(list, main, read, 2 * SPAN, 28, 1, 0);
#ifdef BLACK_WITH_SWAP
    barrier(list, main, 0x800, 0);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 16;
    ID3D12CommandQueue_ExecuteCommandLists(q, 1, cmd);
    if (FAILED(ID3D12CommandQueue_Signal(q, f, 2)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(f, 2, NULL)))
        return 17;
#ifdef BLACK_WITH_SWAP
    if (FAILED(IDXGISwapChain1_Present(swap, 1, 0)))
        return 18;
#endif
    if (FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&pixels)))
        return 19;
    if (pixels[0] != 0xff112233 || pixels[SPAN / 4 - 1] != 0xff445566 ||
        pixels[2 * SPAN / 4] != 0xff00ff00 || pixels[(2 * SPAN + SMALL) / 4 - 1] != 0xff00ff00)
        return 20;
    ID3D12Resource_Unmap(read, 0, NULL);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(color[0]);
    ID3D12Resource_Release(main);
#ifdef BLACK_WITH_SWAP
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    ID3D12DescriptorHeap_Release(rtv);
    ID3D12DescriptorHeap_Release(views);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Fence_Release(f);
    ID3D12CommandQueue_Release(q);
    ID3D12Device_Release(d);
    return 0x53555246;
}
