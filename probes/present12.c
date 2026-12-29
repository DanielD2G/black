#include "pipeline12.h"
#include <dxgi1_5.h>
#include <xinput.h>
#include "hid-usages.h"

_Static_assert(offsetof(IDXGIFactory2Vtbl, CreateSwapChainForHwnd) == 15 * 8 &&
                   offsetof(IDXGISwapChain3Vtbl, GetCurrentBackBufferIndex) == 36 * 8 &&
                   sizeof(DXGI_SWAP_CHAIN_DESC1) == 48 && sizeof(D3D12_RESOURCE_DESC) == 56,
               "DXGI x64 ABI");

#if defined(BLACK_BGRA_SWAP)
enum { WIDTH = 1920, HEIGHT = 1080, COUNT = 3, FRAMES = 1800 };
#elif defined(BLACK_COMPACT_SWAP)
enum { WIDTH = 1920, HEIGHT = 1080, COUNT = 2, FRAMES = 1800 };
#else
enum { WIDTH = 960, HEIGHT = 540, COUNT = 3, FRAMES = 1800 };
#endif
static const DXGI_SWAP_CHAIN_DESC1 display = {.Width = WIDTH,
                                              .Height = HEIGHT,
#ifdef BLACK_BGRA_SWAP
                                              .Format = DXGI_FORMAT_B8G8R8A8_UNORM,
#else
                                              .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
#endif
                                              .SampleDesc = {1, 0},
                                              .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
                                              .BufferCount = COUNT,
#ifdef BLACK_COMPACT_SWAP
                                              .Scaling = DXGI_SCALING_NONE,
                                              .Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH,
#endif
                                              .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                                 .NumDescriptors = COUNT};
static const D3D12_HEAP_PROPERTIES writer = {
    .Type = D3D12_HEAP_TYPE_UPLOAD, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
                                           .Width = sizeof(geometry),
                                           .Height = 1,
                                           .DepthOrArraySize = 1,
                                           .MipLevels = 1,
                                           .SampleDesc = {1, 0},
                                           .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static const D3D12_RECT clip = {0, 0, WIDTH, HEIGHT};
static const float dark[] = {0.025f, 0.035f, 0.055f, 1};

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    IDXGISwapChain3 *swap;
    HWND hwnd = GetDesktopWindow();
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(
            ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)))
        return 1;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, hwnd, &display, NULL,
                                                    NULL, &base)))
        return 2;
    if (FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)))
        return 3;
#ifdef BLACK_COMPACT_SWAP
    IDXGISwapChain4 *hdr;
    UINT support;
    DXGI_COLOR_SPACE_TYPE sdr = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
    if (FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain4, (void **)&hdr)) ||
        FAILED(IDXGISwapChain4_CheckColorSpaceSupport(hdr, sdr, &support)) ||
        !(support & DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT) ||
        FAILED(IDXGISwapChain4_SetColorSpace1(hdr, sdr)) ||
        FAILED(IDXGISwapChain4_SetHDRMetaData(hdr, DXGI_HDR_METADATA_TYPE_NONE, 0, NULL)))
        return 24;
    IDXGISwapChain4_Release(hdr);
#endif
    IDXGISwapChain1_Release(base);
    DXGI_SWAP_CHAIN_DESC1 info;
    HWND window;
    if (FAILED(IDXGIFactory2_MakeWindowAssociation(factory, hwnd, DXGI_MWA_NO_ALT_ENTER)) ||
        FAILED(IDXGIFactory2_GetWindowAssociation(factory, &window)) || window != hwnd ||
        SUCCEEDED(IDXGIFactory2_MakeWindowAssociation(factory, hwnd, 8)))
        return 26;
    ID3D12Device *owner;
    if (FAILED(IDXGISwapChain3_GetDesc1(swap, &info)) || info.Width != WIDTH || info.Height != HEIGHT ||
        info.BufferCount != COUNT || info.Format != display.Format ||
        FAILED(IDXGISwapChain3_GetHwnd(swap, &window)) || hwnd != window ||
        FAILED(IDXGISwapChain3_GetDevice(swap, &IID_ID3D12Device, (void **)&owner)) || owner != device)
        return 4;
    ID3D12Device_Release(owner);
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *targets[COUNT], *bad = (ID3D12Resource *)(uintptr_t)1;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[COUNT];
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &views, &IID_ID3D12DescriptorHeap,
                                                 (void **)&heap)) ||
        SUCCEEDED(IDXGISwapChain3_GetBuffer(swap, COUNT, &IID_ID3D12Resource, (void **)&bad)) || bad)
        return 5;
    D3D12_CPU_DESCRIPTOR_HANDLE start = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    D3D12_DESCRIPTOR_HEAP_DESC actual = ID3D12DescriptorHeap_GetDesc(heap);
    if (actual.Type != views.Type || actual.NumDescriptors != COUNT || actual.Flags ||
        actual.NodeMask || ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap).ptr)
        return 25;
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    for (unsigned i = 0; i < COUNT; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&targets[i])))
            return 6;
        for (unsigned j = 0; j < i; ++j)
            if (targets[j] == targets[i])
                return 7;
        D3D12_RESOURCE_DESC target = ID3D12Resource_GetDesc(targets[i]);
        if (target.Width != WIDTH || target.Height != HEIGHT || target.Format != display.Format ||
            !(target.Flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET))
            return 8;
        rtv[i].ptr = start.ptr + stride * i;
#ifdef BLACK_COMPACT_SWAP
        D3D12_RENDER_TARGET_VIEW_DESC target_view = {
            .Format = display.Format,
            .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            .Texture2DArray = {.ArraySize = 1}};
        ID3D12Device_CreateRenderTargetView(device, targets[i], &target_view, rtv[i]);
#else
        ID3D12Device_CreateRenderTargetView(device, targets[i], NULL, rtv[i]);
#endif
    }
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *scaled, *linear;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 9;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.RTVFormats[0] = display.Format;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&scaled)))
        return 10;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&linear)))
        return 11;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   &IID_ID3D12CommandAllocator, (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator,
                                              scaled, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence,
                                        (void **)&fence)))
        return 12;
    ID3D12Resource *upload;
    D3D12_RANGE no_reads = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &no_reads, &mapped)))
        return 13;
    *(Geometry *)mapped = geometry;
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_GPU_VIRTUAL_ADDRESS address = ID3D12Resource_GetGPUVirtualAddress(upload);
    D3D12_VERTEX_BUFFER_VIEW vb = {address, sizeof(geometry.vertex), sizeof(geometry.vertex[0])};
    D3D12_INDEX_BUFFER_VIEW ib = {address + offsetof(Geometry, index), sizeof(geometry.index),
                                  DXGI_FORMAT_R16_UINT};
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    unsigned events = 0;
    if (FAILED(IDXGISwapChain3_Present(swap, 0, DXGI_PRESENT_TEST)))
        return 14;
    for (unsigned i = 0; i < FRAMES; ++i) {
        unsigned n = IDXGISwapChain3_GetCurrentBackBufferIndex(swap);
        if (n != i % COUNT)
            return 15;
        if (i && (FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
                  FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, scaled))))
            return 16;
        XINPUT_STATE state;
        unsigned phase = i % 640;
        int x = phase < 320 ? (int)phase : 640 - (int)phase;
        int y = 54;
        int pressed = 0;
        DWORD code = XInputGetState(0, &state);
        if (code == ERROR_SUCCESS) {
            if (!(events & 1) && !check_hid_usages())
                return 26;
            int lx = state.Gamepad.sThumbLX, ly = state.Gamepad.sThumbLY;
            events |= 1;
            if (lx < -4096 || lx > 4096 || ly < -4096 || ly > 4096) {
                events |= 4;
                x = ((lx + 32768) * 320) >> 16;
                y = ((32767 - ly) * 108) >> 16;
            }
            if (state.Gamepad.wButtons & XINPUT_GAMEPAD_A) {
                events |= 2;
                pressed = 1;
            }
        } else if (code != ERROR_DEVICE_NOT_CONNECTED) {
            return 17;
        }
        D3D12_VIEWPORT viewport = {(float)x, (float)y, 640, 432, 0, 1};
        transition(list, targets[n], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv[n], FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[n], dark, 0, NULL);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
        if (((i / 120) & 1) ^ pressed)
            ID3D12GraphicsCommandList_SetPipelineState(list, linear);
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 3, 1, 1, -1, 0);
        transition(list, targets[n], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 18;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
        if (!(i & 1) && FAILED(ID3D12CommandQueue_Signal(queue, fence, i + 1)))
            return 19;
        if (!i && FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)))
            return 20;
        if (FAILED(IDXGISwapChain3_Present(swap, 1, 0)))
            return 21;
        if ((i & 1) && FAILED(ID3D12CommandQueue_Signal(queue, fence, i + 1)))
            return 19;
        if (ID3D12Fence_GetCompletedValue(fence) < i + 1 &&
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, i + 1, NULL)))
            return 22;
    }
    UINT count;
    if (FAILED(IDXGISwapChain3_GetLastPresentCount(swap, &count)) || count != FRAMES ||
        ID3D12Fence_GetCompletedValue(fence) != FRAMES)
        return 23;
    ID3D12Resource_Release(upload);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12PipelineState_Release(scaled);
    ID3D12PipelineState_Release(linear);
    ID3D12RootSignature_Release(root);
    for (unsigned i = 0; i < COUNT; ++i)
        ID3D12Resource_Release(targets[i]);
    ID3D12DescriptorHeap_Release(heap);
    IDXGISwapChain3_Release(swap);
    IDXGIFactory2_Release(factory);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(device);
    return 0xd1200000u | (events << 16) | count;
}
