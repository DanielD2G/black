#pragma once
#include "pipeline12.h"

// One device, one list and the few calls that a short check needs.
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12GraphicsCommandList *list;

static inline HRESULT start(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandAllocator *pool;
    HRESULT hr;
    if (FAILED(hr = D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(hr = ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(hr = ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)))
        return hr;
    return ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list);
}

static inline HRESULT buffer(D3D12_HEAP_TYPE type, UINT64 bytes, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = type == D3D12_HEAP_TYPE_DEFAULT ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : D3D12_RESOURCE_FLAG_NONE};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what,
        type == D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ :
        type == D3D12_HEAP_TYPE_READBACK ? D3D12_RESOURCE_STATE_COPY_DEST : D3D12_RESOURCE_STATE_COMMON,
        NULL, &IID_ID3D12Resource, (void **)out);
}

// A square RGBA8 target of 64 texels per side, ready to draw.
static inline HRESULT target(ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

static inline HRESULT heap_of(D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, BOOL visible, ID3D12DescriptorHeap **out) {
    const D3D12_DESCRIPTOR_HEAP_DESC what = {type, count, visible, 0};
    return ID3D12Device_CreateDescriptorHeap(dev, &what, &IID_ID3D12DescriptorHeap, (void **)out);
}

static inline D3D12_CPU_DESCRIPTOR_HANDLE slot_of(ID3D12DescriptorHeap *heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += (SIZE_T)i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, type);
    return at;
}

static inline HRESULT signature(ID3D12RootSignature **out) {
    ID3DBlob *blob;
    HRESULT hr = D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL);
    return FAILED(hr) ? hr : ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
        ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)out);
}

static inline void view_all(void) {
    const D3D12_VIEWPORT viewport = {0, 0, 64, 64, 0, 1};
    const D3D12_RECT scissor = {0, 0, 64, 64};
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissor);
}

static inline void read_target(ID3D12Resource *image, ID3D12Resource *out) {
    transition(list, image, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {image, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {out, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0,
            {DXGI_FORMAT_R8G8B8A8_UNORM, 64, 64, 1, 256}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
}

// Runs the list to its end and maps what it left in a readback buffer.
static inline const UINT *finish(ID3D12Resource *out) {
    ID3D12Fence *fence;
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    void *mapped;
    if (FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return NULL;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    return FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(out, 0, NULL, &mapped)) ? NULL : mapped;
}

static inline int close_to(UINT value, UINT wanted) {
    for (UINT i = 0; i < 32; i += 8)
        if ((value >> i & 255) + 1 - (wanted >> i & 255) > 2)
            return 0;
    return 1;
}
