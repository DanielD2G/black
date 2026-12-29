#pragma once
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { PAGE = 65536 };
static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = PAGE, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;

static int start(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {0};
    return SUCCEEDED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) &&
        SUCCEEDED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) &&
        SUCCEEDED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) &&
        SUCCEEDED(ID3D12Device_CreateCommandList(device, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) &&
        SUCCEEDED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence));
}

static inline int submit(UINT64 value) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *cmd = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, value)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
}

static int staging(D3D12_HEAP_TYPE type, UINT pages, ID3D12Resource **resource) {
    D3D12_HEAP_PROPERTIES props = {.Type = type};
    D3D12_RESOURCE_DESC desc = buffer;
    desc.Width *= pages;
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(device, &props, 0, &desc,
        type == D3D12_HEAP_TYPE_READBACK ? D3D12_RESOURCE_STATE_COPY_DEST : D3D12_RESOURCE_STATE_GENERIC_READ,
        NULL, &IID_ID3D12Resource, (void **)resource));
}

static void transition(ID3D12Resource *r, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER b = {.Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static UINT finish(UINT result) {
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Fence_Release(fence);
    return ID3D12Device_Release(device) ? 99 : result;
}

static inline ID3D12RootSignature *root_signature(const D3D12_ROOT_SIGNATURE_DESC *desc) {
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)))
        return NULL;
    HRESULT hr = ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
        ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root);
    ID3D10Blob_Release(blob);
    return FAILED(hr) ? NULL : root;
}
