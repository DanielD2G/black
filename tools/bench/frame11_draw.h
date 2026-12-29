// Reuse the textured probe's device, uploads, swap chain and fence. Stage
// descriptors in a CPU-only heap, then copy a pair for each material.
enum { materials = 205, draws = 888 };
static ID3D12DescriptorHeap *staging_views, *tables;
extern void render_begin(UINT frame);
extern void render_join(void);
extern void render_done(void);

#ifdef BLACK_FRAME_MIX
static ID3D12DescriptorHeap *depth_views;
static ID3D12Resource *depth;
static D3D12_CPU_DESCRIPTOR_HANDLE dsv;

static int create_depth(void) {
    D3D12_DESCRIPTOR_HEAP_DESC h = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 1};
    D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC texture = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = WIDTH, .Height = HEIGHT, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_D32_FLOAT, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
    D3D12_DEPTH_STENCIL_VIEW_DESC view = {.Format = texture.Format, .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&depth_views)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &texture, D3D12_RESOURCE_STATE_DEPTH_WRITE,
                                                    NULL, &IID_ID3D12Resource, (void **)&depth))) return 0;
    dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depth_views);
    ID3D12Device_CreateDepthStencilView(dev, depth, &view, dsv);
    return 1;
}
#endif

static int create_views(ID3D12Resource **textures, UINT stride, D3D12_GPU_VIRTUAL_ADDRESS base) {
    D3D12_DESCRIPTOR_HEAP_DESC h = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 8};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&staging_views)))
        return 0;
    h.NumDescriptors = 2 * materials;
    h.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &h, &IID_ID3D12DescriptorHeap, (void **)&tables)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(staging_views);
    for (UINT i = 0; i < 4; ++i) {
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = formats[i & 1],
            .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
        ID3D12Device_CreateShaderResourceView(dev, textures[i & 1], &srv, cpu);
        cpu.ptr += stride;
        D3D12_CONSTANT_BUFFER_VIEW_DESC cb = {base + (i >= 2 ? 512 : 256), 256};
        ID3D12Device_CreateConstantBufferView(dev, &cb, cpu);
        cpu.ptr += stride;
    }
    return 1;
}

// The probe owns the original textures locally. Its draw hook also passes
// the small visible table used by --draw12, which cannot be a copy source.
#define benchmark_draws(swap, target, rtv, pso, root, bindings, first, stride, frame, vb, ib) \
    draw_frame(swap, target, rtv, pso, root, src, stride, frame, vb, ib)

static int draw_frame(IDXGISwapChain3 *swap, ID3D12Resource *target, D3D12_CPU_DESCRIPTOR_HANDLE rtv,
                      ID3D12PipelineState *pso, ID3D12RootSignature *root, ID3D12Resource **textures,
                      UINT stride, UINT frame, const D3D12_VERTEX_BUFFER_VIEW *vb,
                      const D3D12_INDEX_BUFFER_VIEW *ib) {
    if (!frame && !create_views(textures, stride, vb->BufferLocation)) return 0;
#ifdef BLACK_FRAME_MIX
    if (!frame && !create_depth()) return 0;
    if (FAILED(ID3D12CommandQueue_Wait(queue, fence, serial))) return 0;
#endif
    render_begin(frame);
    D3D12_CPU_DESCRIPTOR_HANDLE cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(staging_views);
    D3D12_CPU_DESCRIPTOR_HANDLE dst = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(tables);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(tables);
    for (UINT i = 0; i < materials; ++i) {
        D3D12_CPU_DESCRIPTOR_HANDLE from = {cpu.ptr + ((frame + i) & 3) * 2 * stride};
        ID3D12Device_CopyDescriptorsSimple(dev, 2, dst, from, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        dst.ptr += 2 * stride;
    }
    transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &tables);
    for (UINT i = 0; i < draws; ++i) {
        if (!(i % 16)) {
#ifdef BLACK_FRAME_MIX
            if (!(i % 320))
                ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
#endif
            LONG x = i % 128, y = i / 128 * 16;
            D3D12_RECT tile = {x, y, x + 16, y + 16};
            ID3D12GraphicsCommandList_SetPipelineState(list, pso);
            ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
            ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, vb);
            ID3D12GraphicsCommandList_IASetIndexBuffer(list, ib);
            ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
            ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
            ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &tile);
        }
        D3D12_GPU_DESCRIPTOR_HANDLE table_at = {gpu.ptr + (i % materials) * 2 * stride};
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, table_at);
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 6, 1, INDEX_START, -1, 0);
    }
    transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    render_join();
    if (!submit_frames(swap, 0)) return 0;
    render_done();
    if (frame + 1 == BLACK_FRAMES) {
#ifdef BLACK_FRAME_MIX
        ID3D12Resource_Release(depth);
        ID3D12DescriptorHeap_Release(depth_views);
#endif
        ID3D12DescriptorHeap_Release(staging_views);
        ID3D12DescriptorHeap_Release(tables);
    }
    return 1;
}
