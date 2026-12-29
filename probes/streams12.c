#include "small12.h"

// A slot that the pipeline reads and the list never fills, or fills and then
// clears, gives zeros. So do the vertices past the end of a view, whatever
// follows it in memory.
uint64_t entry(void) {
    enum { DRAWS = 6 };
    static const WORD order[] = {0, 1, 2, 3, 4, 5, 0, 0};
    ID3D12Resource *image, *upload, *local, *read;
    ID3D12DescriptorHeap *rtvs;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    void *mapped;
    // A strip per draw, then one color for all.
    static const float mesh[][4] = {
        {-1, 1, .5f, 1}, {-.5f, 1, .5f, 1}, {-1, -1, .5f, 1}, {-.5f, -1, .5f, 1},
        {-.5f, 1, .5f, 1}, {0, 1, .5f, 1}, {-.5f, -1, .5f, 1}, {0, -1, .5f, 1},
        {0, 1, .5f, 1}, {1, 1, .5f, 1}, {0, -1, .5f, 1}, {1, -1, .5f, 1},
        {1, 0, 0, 1},
    };
    if (FAILED(start()) || FAILED(target(&image)) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(mesh) + sizeof(order), &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 256, &read)) || FAILED(signature(&root)) ||
#ifndef GROW_HEAP
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, sizeof(mesh), &local)) ||
#endif
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &rtvs)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 1;
#ifdef GROW_HEAP
    D3D12_HEAP_DESC heap_desc = {.SizeInBytes = UINT64_C(1) << 32,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    D3D12_RESOURCE_DESC data = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 65536, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Heap *heap;
    if (FAILED(ID3D12Device_CreateHeap(dev, &heap_desc, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, heap, 65536, &data, D3D12_RESOURCE_STATE_COPY_DEST,
            NULL, &IID_ID3D12Resource, (void **)&local))) return 4;
#endif
    for (UINT i = 0; i < sizeof(mesh) / 4; ++i)
        ((volatile UINT *)mapped)[i] = ((const UINT *)mesh)[i];
    for (UINT i = 0; i < sizeof(order) / 2; ++i)
        ((volatile WORD *)((BYTE *)mapped + sizeof(mesh)))[i] = order[i];
    static D3D12_INPUT_ELEMENT_DESC split[2];
    split[0] = input[0], split[1] = input[1];
    split[1].InputSlot = 1, split[1].AlignedByteOffset = 0;
    split[1].InputSlotClass = D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA, split[1].InstanceDataStepRate = 1;
    desc.pRootSignature = root;
    desc.InputLayout.pInputElementDescs = split;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    const UINT64 at = ID3D12Resource_GetGPUVirtualAddress(upload), copy = ID3D12Resource_GetGPUVirtualAddress(local);
    const D3D12_VERTEX_BUFFER_VIEW color = {at + sizeof(mesh) - 16, 16, 16};
    const D3D12_VERTEX_BUFFER_VIEW empty = {0};
#ifdef GROW_HEAP
    const D3D12_INDEX_BUFFER_VIEW indices = {copy + sizeof(mesh), sizeof(order), DXGI_FORMAT_R16_UINT};
#else
    const D3D12_INDEX_BUFFER_VIEW indices = {at + sizeof(mesh), sizeof(order), DXGI_FORMAT_R16_UINT};
#endif
    const float white[] = {1, 1, 1, 1};
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
#ifdef GROW_HEAP
    ID3D12GraphicsCommandList_CopyBufferRegion(list, local, 0, upload, 0, sizeof(mesh) + sizeof(order));
    transition(list, local, D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER | D3D12_RESOURCE_STATE_INDEX_BUFFER);
#else
    ID3D12GraphicsCommandList_CopyBufferRegion(list, local, 0, upload, 0, sizeof(mesh));
    transition(list, local, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER);
#endif
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, white, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    view_all();
    for (UINT i = 0; i < DRAWS; ++i) {
        // Give each draw of the second strip its own rows. An indexed
        // draw at the end must not cover a failed pair of vertex views.
        const LONG row = i >= 3 ? (i - 2) * 16 : 0;
        const D3D12_RECT clip = {0, row, 64, i == 0 || i == 2 ? 64 : row + 16};
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
        // The last ones repeat the second strip with two vertices too many.
        const UINT64 start = i < 3 ? at + i * 64 : (i == 4 ? copy : at) + 64;
        const D3D12_VERTEX_BUFFER_VIEW strip = {start, 64, 16};
        if (i == 1 || i == 4) {
            // Bind two views together, first of one upload, then of two different buffers.
            const D3D12_VERTEX_BUFFER_VIEW pair[] = {strip, color};
            ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 2, pair);
        } else {
            ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &strip);
            if (i)
                ID3D12GraphicsCommandList_IASetVertexBuffers(list, 1, 1, i == 2 ? &empty : &color);
        }
        if (i == 5) {
            ID3D12GraphicsCommandList_IASetIndexBuffer(list, &indices);
            ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 6, 1, 0, 0, 0);
        } else {
            ID3D12GraphicsCommandList_DrawInstanced(list, i < 3 ? 4 : 6, 1, 0, 0);
        }
    }
    read_target(image, read);
#ifdef GROW_HEAP
    // Move the start of the binding after recording both vertex and index views.
    data.Width *= 2;
    ID3D12Resource *alias;
    if (FAILED(ID3D12Device_CreatePlacedResource(dev, heap, 0, &data, D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)&alias))) return 5;
#endif
    const UINT *pixels = finish(read);
    if (!pixels)
        return 3;
    // The pixel shader scales and offsets the colors.
    for (UINT i = 0; i < 64 * 64; ++i) {
        const UINT x = i & 63, value = pixels[i], wanted = x >= 16 && x < 32 ? 0xff0040df : 0x4020;
        if (!close_to(value, wanted))
            return UINT64_C(0xbad) << 48 | (UINT64)i << 32 | value;
    }
    return 0x51201007;
}
