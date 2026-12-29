#include "small12.h"

// Close refuses a list with a resolve in a format that its source does not have, also when
// the list is recorded again and again. The good ones between them still close and run.
static HRESULT image(UINT samples, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {samples, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    static const DXGI_FORMAT wrong[] = {DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_UNKNOWN};
    static const float red[4] = {1, 0, 0, 1};
    enum { ROUNDS = 13, SPAN = 256 * 64 };
    ID3D12Resource *from, *to, *read;
    ID3D12DescriptorHeap *heap;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList1 *region;
    ID3D12Fence *fence;
    (void)desc;
    if (FAILED(start()) || FAILED(image(4, D3D12_RESOURCE_STATE_RENDER_TARGET, &from)) ||
        FAILED(image(1, D3D12_RESOURCE_STATE_RESOLVE_DEST, &to)) || FAILED(buffer(D3D12_HEAP_TYPE_READBACK, SPAN, &read)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &heap)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12GraphicsCommandList_QueryInterface(list, &IID_ID3D12GraphicsCommandList1, (void **)&region)))
        return 1;
    const D3D12_CPU_DESCRIPTOR_HANDLE view = slot_of(heap, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    ID3D12Device_CreateRenderTargetView(dev, from, NULL, view);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, view, red, 0, NULL);
    transition(list, from, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 2;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    // Threads learn of the device with the first fence value that they read.
    if (ID3D12Fence_GetCompletedValue(fence))
        return 3;
    for (UINT i = 0; i < ROUNDS; ++i) {
        const UINT bad = i % 4;
        const DXGI_FORMAT format = bad ? wrong[bad - 1] : DXGI_FORMAT_R8G8B8A8_UNORM;
        if (list) {
            if (FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
                return 0x300 + i;
        } else {
            if (FAILED(ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool, NULL,
                                                       &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
                FAILED(ID3D12GraphicsCommandList_QueryInterface(list, &IID_ID3D12GraphicsCommandList1, (void **)&region)))
                return 0x400 + i;
            lists[0] = (ID3D12CommandList *)list;
        }
        if (i < ROUNDS / 2)
            ID3D12GraphicsCommandList_ResolveSubresource(list, to, 0, from, 0, format);
        else
            ID3D12GraphicsCommandList1_ResolveSubresourceRegion(region, to, 0, 0, 0, from, 0, NULL, format,
                                                               D3D12_RESOLVE_MODE_AVERAGE);
        const HRESULT hr = ID3D12GraphicsCommandList_Close(list);
        if (hr != (bad ? E_INVALIDARG : S_OK))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | (UINT)hr;
        if (!bad) {
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
            continue;
        }
        const HRESULT reset = ID3D12GraphicsCommandList_Reset(list, pool, NULL);
        if (reset != hr)
            return UINT64_C(0xbad1) << 48 | (UINT64)i << 32 | (UINT)reset;
        ID3D12GraphicsCommandList1_Release(region);
        ID3D12GraphicsCommandList_Release(list);
        list = NULL;
    }
    if (FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 4;
    transition(list, to, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
    read_target(to, read);
    const UINT *results = finish(read);
    if (!results)
        return 5;
    return results[0] == 0xff0000ff && results[64 * 63 + 63] == 0xff0000ff ? 0x5120101d : results[0];
}
