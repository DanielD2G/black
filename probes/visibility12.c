#include "pipeline12.h"

#if !defined(BLACK_COMPOUND) && !defined(BLACK_OVERLAP) && !defined(BLACK_GPU_INDIRECT) && !defined(BLACK_BUNDLE)
#define BLACK_FRAGMENTED
#endif

enum { W = 64, H = 64, Pitch = 256, Start = 512 };
static ID3D12Device *device;
static int buffer(ID3D12Resource **resource, D3D12_HEAP_TYPE heap, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES props = {.Type = heap};
    D3D12_RESOURCE_DESC info = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = Start + Pitch * H, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(device, &props, 0, &info, state, NULL,
                                                          &IID_ID3D12Resource, (void **)resource));
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *target, *readback, *upload;
    ID3D12Fence *fence;
    ID3D12PipelineState *pipeline;
    ID3D12RootSignature *root;
    ID3DBlob *blob;
    D3D12_COMMAND_QUEUE_DESC q = {0};
    D3D12_DESCRIPTOR_HEAP_DESC rtv_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &rtv_desc, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 1;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
                                                 ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                 (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                         (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, allocator, pipeline,
                                               &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 3;
    D3D12_RESOURCE_DESC image = {
        .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H, .DepthOrArraySize = 1,
        .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &local, 0, &image,
                                                    D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                    &IID_ID3D12Resource, (void **)&target)) ||
        !buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ) ||
        !buffer(&readback, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST))
        return 4;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);
    D3D12_GPU_VIRTUAL_ADDRESS base = ID3D12Resource_GetGPUVirtualAddress(upload);
    D3D12_VERTEX_BUFFER_VIEW vb = {base, sizeof(geometry.vertex), sizeof(geometry.vertex[0])};
    D3D12_RECT rect = {0, 0, W, H};
    D3D12_VIEWPORT vp = {0, 0, W, H, 0, 1};
    const float black[] = {0, 0, 0, 1};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
#ifdef BLACK_COMPOUND
    const D3D12_INDIRECT_ARGUMENT_DESC args[] = {
        {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_VERTEX_BUFFER_VIEW, .VertexBuffer = {0}},
        {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_INDEX_BUFFER_VIEW},
        {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED}};
    D3D12_COMMAND_SIGNATURE_DESC signature = {56, 3, args, 0};
    ID3D12CommandSignature *commands_sig;
    if (FAILED(ID3D12Device_CreateCommandSignature(device, &signature, NULL,
                                                   &IID_ID3D12CommandSignature, (void **)&commands_sig)))
        return 9;
    ID3D12GraphicsCommandList_ExecuteIndirect(list, commands_sig, 2, upload, 256, upload, 192);
#else
    ID3D12QueryHeap *queries;
    D3D12_QUERY_HEAP_DESC queries_desc = {D3D12_QUERY_HEAP_TYPE_OCCLUSION, 16, 0};
    if (FAILED(ID3D12Device_CreateQueryHeap(device, &queries_desc, &IID_ID3D12QueryHeap, (void **)&queries)))
        return 5;
#ifdef BLACK_BUNDLE
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *bundle;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_BUNDLE,
                 &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_BUNDLE,
                 pool, pipeline, &IID_ID3D12GraphicsCommandList, (void **)&bundle)))
        return 10;
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(bundle, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(bundle, 0, 1, &vb);
    ID3D12GraphicsCommandList_DrawInstanced(bundle, 3, 1, 1, 0);
    if (FAILED(ID3D12GraphicsCommandList_Close(bundle)))
        return 11;
#endif
#ifdef BLACK_OVERLAP
    // A and B cross. Resolve A while B is still active, then start a second
    // exact interval, including a nested invisible binary query.
    const D3D12_QUERY_TYPE exact = D3D12_QUERY_TYPE_OCCLUSION;
    const D3D12_QUERY_TYPE binary = D3D12_QUERY_TYPE_BINARY_OCCLUSION;
    ID3D12GraphicsCommandList_BeginQuery(list, queries, exact, 0);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, binary, 2);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
    ID3D12GraphicsCommandList_EndQuery(list, queries, exact, 0);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, exact, 0, 1, readback, 48);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, exact, 1);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, binary, 3);
    ID3D12GraphicsCommandList_EndQuery(list, queries, binary, 3);
    ID3D12GraphicsCommandList_EndQuery(list, queries, binary, 2);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
    ID3D12GraphicsCommandList_EndQuery(list, queries, exact, 1);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, exact, 0, 2, readback, 32);
#elif defined(BLACK_GPU_INDIRECT)
    ID3D12Resource *gpu;
    ID3D12CommandSignature *draw, *indexed;
    D3D12_INDIRECT_ARGUMENT_DESC action = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
    D3D12_COMMAND_SIGNATURE_DESC sig = {24, 1, &action, 0};
    if (!buffer(&gpu, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COPY_DEST) ||
        FAILED(ID3D12Device_CreateCommandSignature(device, &sig, NULL, &IID_ID3D12CommandSignature, (void **)&draw)))
        return 12;
    action.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED;
    if (FAILED(ID3D12Device_CreateCommandSignature(device, &sig, NULL, &IID_ID3D12CommandSignature, (void **)&indexed)))
        return 13;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, gpu, 4, upload, 192, 192);
    transition(list, gpu, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    D3D12_INDEX_BUFFER_VIEW ib = {base + offsetof(Geometry, index), sizeof(geometry.index), DXGI_FORMAT_R16_UINT};
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
    const D3D12_QUERY_TYPE exact = D3D12_QUERY_TYPE_OCCLUSION;
    const D3D12_QUERY_TYPE binary = D3D12_QUERY_TYPE_BINARY_OCCLUSION;
    ID3D12GraphicsCommandList_BeginQuery(list, queries, exact, 1);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, draw, 3, gpu, 68, gpu, 4);
    ID3D12GraphicsCommandList_EndQuery(list, queries, exact, 1);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, binary, 2);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, indexed, 1, gpu, 140, NULL, 0);
    ID3D12GraphicsCommandList_EndQuery(list, queries, binary, 2);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, binary, 3);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, indexed, 1, gpu, 140, gpu, 8);
    ID3D12GraphicsCommandList_EndQuery(list, queries, binary, 3);
    ID3D12GraphicsCommandList_BeginQuery(list, queries, exact, 0);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, indexed, 2, gpu, 140, gpu, 12);
    ID3D12GraphicsCommandList_EndQuery(list, queries, exact, 0);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, exact, 0, 1, readback, 48);
#else
    for (UINT i = 1; i <= 3; ++i) {
        D3D12_QUERY_TYPE type = i == 1 ? D3D12_QUERY_TYPE_OCCLUSION : D3D12_QUERY_TYPE_BINARY_OCCLUSION;
        ID3D12GraphicsCommandList_BeginQuery(list, queries, type, i);
#ifdef BLACK_BUNDLE
        ID3D12GraphicsCommandList_SetPredication(list, upload, 192 + 8 * i, D3D12_PREDICATION_OP_EQUAL_ZERO);
        ID3D12GraphicsCommandList_ExecuteBundle(list, bundle);
        ID3D12GraphicsCommandList_SetPredication(list, NULL, 0, D3D12_PREDICATION_OP_EQUAL_ZERO);
#else
        if (i != 3)
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
#endif
        ID3D12GraphicsCommandList_EndQuery(list, queries, type, i);
    }
#ifdef BLACK_FRAGMENTED
    // Resolve visible and invisible intervals interspersed with unwritten slots.
    const D3D12_QUERY_TYPE binary = D3D12_QUERY_TYPE_BINARY_OCCLUSION;
    for (UINT i = 5; i <= 11; ++i) {
        if (i == 6 || i == 10)
            continue;
        ID3D12GraphicsCommandList_BeginQuery(list, queries, binary, i);
        if (i != 9)
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
        ID3D12GraphicsCommandList_EndQuery(list, queries, binary, i);
    }
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 72, upload, 384, 112);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, binary, 2, 12, readback, 80);
#endif
#endif
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, D3D12_QUERY_TYPE_OCCLUSION, 1, 1, readback, 8);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, D3D12_QUERY_TYPE_BINARY_OCCLUSION, 2, 2, readback, 16);
#endif
    transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {Start, {DXGI_FORMAT_R8G8B8A8_UNORM, W, H, 1, Pitch}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 6;
    void *mapped;
    D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 7;
    *(Geometry *)mapped = geometry;
#ifdef BLACK_FRAGMENTED
    for (UINT i = 0; i < 14; ++i)
        ((UINT64 *)mapped)[48 + i] = UINT64_MAX;
#endif
#ifdef BLACK_GPU_INDIRECT
    UINT *counts = (UINT *)((BYTE *)mapped + 192);
    counts[0] = 2;
    counts[1] = 0;
    counts[2] = UINT_MAX;
    for (UINT i = 0; i < 3; ++i)
        *(D3D12_DRAW_ARGUMENTS *)((BYTE *)mapped + 256 + 24 * i) =
            (D3D12_DRAW_ARGUMENTS){3, i != 0, 1, 0};
    for (UINT i = 0; i < 2; ++i)
        *(D3D12_DRAW_INDEXED_ARGUMENTS *)((BYTE *)mapped + 328 + 24 * i) =
            (D3D12_DRAW_INDEXED_ARGUMENTS){3, 1, 1, -1, 0};
#endif
#ifdef BLACK_BUNDLE
    // Set after Close. Include a predicate with only the high word set.
    ((UINT64 *)mapped)[25] = 1ull << 32;
    ((UINT64 *)mapped)[26] = 1;
    ((UINT64 *)mapped)[27] = 0;
#endif
#ifdef BLACK_COMPOUND
    *(UINT *)((BYTE *)mapped + 192) = 1;
    *(D3D12_VERTEX_BUFFER_VIEW *)((BYTE *)mapped + 256) = vb;
    *(D3D12_INDEX_BUFFER_VIEW *)((BYTE *)mapped + 272) = (D3D12_INDEX_BUFFER_VIEW){
        base + offsetof(Geometry, index), sizeof(geometry.index), DXGI_FORMAT_R16_UINT};
    *(D3D12_DRAW_INDEXED_ARGUMENTS *)((BYTE *)mapped + 288) =
        (D3D12_DRAW_INDEXED_ARGUMENTS){3, 1, 1, -1, 0};
#endif
    ID3D12Resource_Unmap(upload, 0, NULL);
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, &mapped)))
        return 8;

    UINT covered = 0;
    for (int y = 0; y < H; ++y)
        for (int x = 0; x < W; ++x) {
            BYTE *pixel = (BYTE *)mapped + Start + y * Pitch + x * 4;
            covered += !!(pixel[0] | pixel[1] | pixel[2]);
        }
    if (covered != 1152)
        return 0x10000 + covered;
#ifdef BLACK_COMPOUND
    ID3D12CommandSignature_Release(commands_sig);
#else
    UINT64 *results = mapped;
    if (results[1] != covered)
        return 0x20000 + results[1];
#ifdef BLACK_OVERLAP
    if (results[4] != covered * 2 || results[5] != covered || results[6] != results[4] || results[7])
        return 0x40000 + results[4];
#else
    if (results[4])
        return 0x50000;
#endif
#ifdef BLACK_GPU_INDIRECT
    if (results[6] != covered * 2 || results[5] || results[7])
        return 0x60000 + results[6];
    ID3D12CommandSignature_Release(draw);
    ID3D12CommandSignature_Release(indexed);
    ID3D12Resource_Release(gpu);
#endif
    if (results[2] != 1 || results[3] || results[0])
        return 0x30000 + results[2];
#ifdef BLACK_FRAGMENTED
    const UINT64 expected[] = {UINT64_MAX, 1, 0, 0, 1, 0, 1, 1, 0, 0, 1, 0, 0, UINT64_MAX};
    for (UINT i = 0; i < 14; ++i)
        if (results[9 + i] != expected[i])
            return 0x70000 + i;
#endif
    ID3D12QueryHeap_Release(queries);
#ifdef BLACK_BUNDLE
    ID3D12GraphicsCommandList_Release(bundle);
    ID3D12CommandAllocator_Release(pool);
#endif
#endif
    ID3D12Resource_Unmap(readback, 0, &none);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(target);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12Fence_Release(fence);
    ID3D12Device_Release(device);
    return 0x0cc12000 + covered;
}
