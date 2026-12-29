#pragma once
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static UINT64 serial;

static int submit_frames(IDXGISwapChain3 *swap, UINT sync) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *batch[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, batch);
    ++serial;
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)))
        return 0;
    if (swap && FAILED(IDXGISwapChain3_Present(swap, sync, 0)))
        return 0;
    return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL));
}

static int reset(ID3D12PipelineState *pso) {
    return SUCCEEDED(ID3D12CommandAllocator_Reset(pool)) && SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, pool, pso));
}

static HRESULT upload_buffer(UINT bytes, ID3D12Resource **buffer) {
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC storage = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &storage, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                 NULL, &IID_ID3D12Resource, (void **)buffer);
}
