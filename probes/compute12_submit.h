static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;

static void transition(ID3D12Resource *res, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static int submit(UINT64 serial) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, cmd);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL));
}

#ifdef BLACK_REMOTE_BLIT
static IDXGISwapChain1 *chain;

static int open_display(void) {
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)))
        return 0;
    HRESULT hr = IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                      &desc, NULL, NULL, &chain);
    IDXGIFactory2_Release(factory);
    return SUCCEEDED(hr);
}

static int present(void) {
    D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    ID3D12DescriptorHeap *rtvs;
    ID3D12Resource *target;
    if (FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)) ||
        FAILED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D12Resource, (void **)&target)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap, (void **)&rtvs)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    const FLOAT color[] = {0, 0.25f, 0.5f, 1};
    transition(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    transition(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    UINT frames;
    int ok = submit(2) && SUCCEEDED(IDXGISwapChain1_Present(chain, 1, 0)) &&
             SUCCEEDED(IDXGISwapChain1_GetLastPresentCount(chain, &frames)) && frames == 1;
    ID3D12Resource_Release(target);
    ID3D12DescriptorHeap_Release(rtvs);
    IDXGISwapChain1_Release(chain);
    return ok;
}
#endif
