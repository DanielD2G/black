#include "small12.h"

// The recorder knows the source format. Only the device knows how many
// subresources the destination has, by which time Close has already succeeded.
uint64_t entry(void) {
    static const float corners[][8] = {
        {-1, 1, .5f, 1, 1, 0, 0, 1}, {3, 1, .5f, 1, 1, 0, 0, 1}, {-1, -3, .5f, 1, 1, 0, 0, 1},
        {-1, 1, .5f, 1, 0, 1, 0, 1}, {3, 1, .5f, 1, 0, 1, 0, 1}, {-1, -3, .5f, 1, 0, 1, 0, 1}};
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC ms = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {4, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    ID3D12Resource *src, *dst, *image, *vertices, *read;
    ID3D12CommandAllocator *pool;
    ID3D12DescriptorHeap *views;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3D12Fence *fence;
    void *mapped;
    if (FAILED(start()) || FAILED(target(&image)) || FAILED(target(&dst)) || FAILED(signature(&root)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &ms, D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                                                     NULL, &IID_ID3D12Resource, (void **)&src)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &views)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 256, &read)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(corners), &vertices)) ||
        FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < sizeof(corners) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)corners)[i];
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(views, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    const D3D12_VERTEX_BUFFER_VIEW stream = {ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(corners), 32};
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)) || ID3D12Fence_GetCompletedValue(fence))
        return 3;
#ifdef BAD_INDIRECT
    ID3D12Resource *args;
    ID3D12CommandSignature *sig;
    const D3D12_INDIRECT_ARGUMENT_DESC fields[] = {
        {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_VERTEX_BUFFER_VIEW, .VertexBuffer = {0}},
        {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW}};
    const D3D12_COMMAND_SIGNATURE_DESC command = {32, 2, fields, 0};
    if (FAILED(ID3D12Device_CreateCommandSignature(dev, &command, NULL, &IID_ID3D12CommandSignature, (void **)&sig)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 32, &args)))
        return 8;
#elif defined(LARGE_COUNT)
    ID3D12Resource *args, *count;
    ID3D12CommandSignature *sig;
    const D3D12_INDIRECT_ARGUMENT_DESC field = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
    const D3D12_COMMAND_SIGNATURE_DESC command = {16, 1, &field, 0};
    if (FAILED(ID3D12Device_CreateCommandSignature(dev, &command, NULL, &IID_ID3D12CommandSignature, (void **)&sig)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 65537 * 16, &args)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 4, &count)) ||
        FAILED(ID3D12Resource_Map(count, 0, NULL, &mapped)))
        return 8;
    *(UINT *)mapped = 1;
    if (FAILED(ID3D12Resource_Map(args, 0, NULL, &mapped)))
        return 9;
    *(D3D12_DRAW_ARGUMENTS *)mapped = (D3D12_DRAW_ARGUMENTS){3, 1, 3, 0};
#elif defined(BAD_QUERY)
    ID3D12QueryHeap *timestamps, *occlusion;
    D3D12_QUERY_HEAP_DESC queries = {D3D12_QUERY_HEAP_TYPE_TIMESTAMP, 1, 0};
    if (FAILED(ID3D12Device_CreateQueryHeap(dev, &queries, &IID_ID3D12QueryHeap, (void **)&timestamps)))
        return 8;
    queries.Type = D3D12_QUERY_HEAP_TYPE_OCCLUSION;
    if (FAILED(ID3D12Device_CreateQueryHeap(dev, &queries, &IID_ID3D12QueryHeap, (void **)&occlusion)))
        return 9;
    ID3D12QueryHeap *const heaps[] = {timestamps, timestamps, occlusion};
#elif defined(BAD_BUNDLE)
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *bundle;
    const D3D12_COMMAND_LIST_TYPE kind = D3D12_COMMAND_LIST_TYPE_BUNDLE;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, kind, &IID_ID3D12CommandAllocator, (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, kind, allocator, pipeline, &IID_ID3D12GraphicsCommandList,
                                              (void **)&bundle)))
        return 8;
    const D3D12_INDEX_BUFFER_VIEW bad = {stream.BufferLocation, 4, DXGI_FORMAT_R8G8B8A8_UNORM};
    ID3D12GraphicsCommandList_IASetIndexBuffer(bundle, &bad);
    if (FAILED(ID3D12GraphicsCommandList_Close(bundle)))
        return 9;
#endif
    // Warm the recording path with valid lists. Only submit the last one.
    for (UINT pass = 0; pass < 3; ++pass) {
        if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
            FAILED(ID3D12GraphicsCommandList_Reset(list, pool, pipeline)))
            return 4;
        transition(list, dst, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_DEST);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &stream);
        view_all();
        const D3D12_RECT left = {0, 0, 32, 64}, right = {32, 0, 64, 64};
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &left);
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
#ifdef BAD_INDIRECT
        // Reach the conversion threshold. The last offset leaves the argument four bytes short.
        for (UINT k = 0; k < 32; ++k)
            ID3D12GraphicsCommandList_OMSetStencilRef(list, k);
        ID3D12GraphicsCommandList_ExecuteIndirect(list, sig, 1, args, pass == 2 ? 4 : 0, NULL, 0);
#elif defined(BAD_QUERY)
        ID3D12GraphicsCommandList_EndQuery(list, heaps[pass], D3D12_QUERY_TYPE_TIMESTAMP, 0);
#elif defined(BAD_VERTICES)
        // The first view would move the next draw to the green triangle.
        const D3D12_VERTEX_BUFFER_VIEW pair[] = {
            {stream.BufferLocation + 96, 96, 32}, {stream.BufferLocation, 96, pass == 2 ? 2049 : 32}};
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 2, pair);
#elif defined(BAD_BUNDLE)
        if (pass == 2)
            ID3D12GraphicsCommandList_ExecuteBundle(list, bundle);
#elif !defined(LARGE_COUNT)
#ifdef LATE_LOG
        for (UINT i = 0; i < 520; ++i) {
            const D3D12_VERTEX_BUFFER_VIEW v = {stream.BufferLocation, 96, pass == 2 ? 2049 + i : 32};
            ID3D12GraphicsCommandList_IASetVertexBuffers(list, 1, 1, &v);
        }
#endif
        ID3D12GraphicsCommandList_ResolveSubresource(list, dst, pass == 2, src, 0, ms.Format);
#endif
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &right);
#ifdef BAD_VERTICES
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
#elif defined(LARGE_COUNT)
        ID3D12GraphicsCommandList_ExecuteIndirect(list, sig, 65536 + (pass == 2), args, 0, count, 0);
#else
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 3, 0);
#endif
        read_target(image, read);
        if (ID3D12GraphicsCommandList_Close(list) != S_OK)
            return 0x100 + pass;
    }
#ifdef BAD_INDIRECT
    // Give the converter a turn before submission.
    for (volatile UINT i = 0; i < 10000; ++i) {}
#endif
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
        return 5;
    const UINT *pixels = mapped;
    // The shader scales red and green by .75 and .5, then adds .125 and .25.
#ifdef BAD_VERTICES
    const UINT right_color = 0xff0040df;
#else
    const UINT right_color = 0xff00bf20;
#endif
    for (UINT i = 0; i < 64 * 64; ++i)
        if (pixels[i] != (i % 64 < 32 ? 0xff0040df : right_color))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | pixels[i];
    if (FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 6;
    ID3D12GraphicsCommandList_ResolveSubresource(list, dst, 0, src, 0, DXGI_FORMAT_R32_FLOAT);
    return ID3D12GraphicsCommandList_Close(list) == E_INVALIDARG ? 0x51201020 : 7;
}
