#pragma once

static ID3D12Resource *filtered;
static ID3D12PipelineState *filter;
static ID3D12RootSignature *filter_root;
#ifdef BLACK_REGIONS
static ID3D12DescriptorHeap *clear_heap;
static D3D12_GPU_DESCRIPTOR_HANDLE clear_gpu;
static D3D12_CPU_DESCRIPTOR_HANDLE clear_cpu;
#endif

static int create_filter(ID3D12Device *dev, ID3D12Resource *color, ID3D12DescriptorHeap *views) {
    D3D12_DESCRIPTOR_RANGE bindings[] = {
        {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0},
        {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 1}};
    D3D12_ROOT_PARAMETER params[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {2, bindings}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, 4}}};
    D3D12_STATIC_SAMPLER_DESC sampler = point;
    sampler.ShaderVisibility = D3D12_SHADER_VISIBILITY_ALL;
    D3D12_ROOT_SIGNATURE_DESC desc = {2, params, 1, &sampler, 0};
    ID3DBlob *blob;
    if (FAILED(D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&filter_root)))
        return 0;
    ID3D10Blob_Release(blob);
    D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {.pRootSignature = filter_root, .CS = {filter_cs, sizeof(filter_cs)}};
    D3D12_RESOURCE_DESC output = image;
    output.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &pso, &IID_ID3D12PipelineState, (void **)&filter)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                                    NULL, &IID_ID3D12Resource, (void **)&filtered)))
        return 0;
    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    set_srv(dev, slot, color, 1);
    slot.ptr += stride;
    ID3D12Device_CreateUnorderedAccessView(dev, filtered, NULL, NULL, slot);
    slot.ptr += stride;
    set_srv(dev, slot, filtered, 0);
#ifdef BLACK_REGIONS
    D3D12_DESCRIPTOR_HEAP_DESC cpu = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &cpu, &IID_ID3D12DescriptorHeap, (void **)&clear_heap)))
        return 0;
    clear_cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(clear_heap);
    clear_gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
    clear_gpu.ptr += stride;
    ID3D12Device_CreateUnorderedAccessView(dev, filtered, NULL, NULL, clear_cpu);
#endif
    return 1;
}

static void apply_filter(ID3D12GraphicsCommandList *list, D3D12_GPU_DESCRIPTOR_HANDLE table, UINT frame) {
    if (frame)
        transition(list, filtered, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                   D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    const float scale_bias[] = {1.0f / W, 1.0f / W, 0.5f / W, 0.5f / W};
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, filter_root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 1, 4, scale_bias, 0);
    ID3D12GraphicsCommandList_SetPipelineState(list, filter);
#ifdef BLACK_REGIONS
    const D3D12_RESOURCE_BARRIER global = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
    const FLOAT cyan[] = {0, 1, 1, 1};
    if (!frame) {
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, clear_gpu, clear_cpu, filtered, cyan, 0, NULL);
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &global);
    }
    // Preserve the rightmost 16 columns across submissions while refreshing the other columns.
    ID3D12GraphicsCommandList_Dispatch(list, 6, W / 8, 1);
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &global);
    const FLOAT color[] = {1, frame & 1 ? 1 : 0, 0, 1};
    const LONG top = frame & 1 ? 33 : 5;
    const D3D12_RECT region = {43, top, 59, top + 22};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, clear_gpu, clear_cpu, filtered, color, 1, &region);
#else
    ID3D12GraphicsCommandList_Dispatch(list, W / 8, W / 8, 1);
#endif
    transition(list, filtered, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
}
