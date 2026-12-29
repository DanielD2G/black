// Record real D3D12 calls against an offscreen target. No queue, GPU submit or present.
#include "pipeline12.h"

static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12PipelineState *pipeline;
static ID3D12RootSignature *root;
static D3D12_CPU_DESCRIPTOR_HANDLE rtv;
static D3D12_VERTEX_BUFFER_VIEW vb;

static int setup_draw(void) {
    ID3D12Device *dev;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *target, *upload;
    ID3DBlob *blob;
    const D3D12_DESCRIPTOR_HEAP_DESC output = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT}, cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = 64, .Height = 64, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(geometry),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &output, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
               ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root))) return 0;
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, pipeline, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &image, D3D12_RESOURCE_STATE_RENDER_TARGET,
               NULL, &IID_ID3D12Resource, (void **)&target)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
               NULL, &IID_ID3D12Resource, (void **)&upload))) return 0;
    rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    vb = (D3D12_VERTEX_BUFFER_VIEW){ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(geometry.vertex), 32};
    return 1;
}

static int begin_draw(void) {
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, pipeline)))
        return 0;
    const D3D12_VIEWPORT viewport = {0, 0, 64, 64, 0, 1};
    const D3D12_RECT full = {0, 0, 64, 64};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &full);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    return 1;
}
