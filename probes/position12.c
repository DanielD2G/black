#include "small12.h"

// SV_Position gives a pixel shader the W of the clip space, not its reciprocal.
// The target has a single layer, but its view is that of an array.
// With MANY the vertices are in the last of more than 8192 upload buffers, and
// the call that binds them covers the 32 slots of the interface.
#ifdef MANY
enum { SLOTS = D3D12_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT };

static HRESULT vertex_buffer(UINT64 bytes, ID3D12Resource **out) {
    const D3D12_HEAP_DESC what = {.SizeInBytes = 65536, .Properties = {.Type = D3D12_HEAP_TYPE_UPLOAD},
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    const D3D12_RESOURCE_DESC one = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 256, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Heap *heap;
    HRESULT hr = ID3D12Device_CreateHeap(dev, &what, &IID_ID3D12Heap, (void **)&heap);
    for (UINT i = 0; SUCCEEDED(hr) && i < 8200; ++i)
        hr = ID3D12Device_CreatePlacedResource(dev, heap, 0, &one, D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                               &IID_ID3D12Resource, (void **)out);
    return FAILED(hr) ? hr : buffer(D3D12_HEAP_TYPE_UPLOAD, bytes, out);
}
#else
enum { SLOTS = 1 };
#define vertex_buffer(bytes, out) buffer(D3D12_HEAP_TYPE_UPLOAD, bytes, out)
#endif

uint64_t entry(void) {
    static const float corners[3][8] = {{-2, 6, 0.5f, 2}, {6, -2, 0.5f, 2}, {-2, -2, 0.5f, 2}};
    ID3D12DescriptorHeap *targets;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pipeline;
    ID3D12Resource *vertices, *image, *read;
    void *mapped;
    if (FAILED(start()) || FAILED(target(&image)) || FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &targets)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256 * 64, &read)) || FAILED(signature(&root)) ||
        FAILED(vertex_buffer(sizeof(corners), &vertices)) || FAILED(ID3D12Resource_Map(vertices, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < sizeof(corners) / 4; ++i)
        ((volatile float *)mapped)[i] = ((const float *)corners)[i];
    desc.PS = (D3D12_SHADER_BYTECODE){where12_ps, sizeof(where12_ps)};
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(targets, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    static D3D12_VERTEX_BUFFER_VIEW streams[SLOTS];
    streams[0] = (D3D12_VERTEX_BUFFER_VIEW){ID3D12Resource_GetGPUVirtualAddress(vertices), sizeof(corners), sizeof(*corners)};
    ID3D12Device_CreateRenderTargetView(dev, image, &(D3D12_RENDER_TARGET_VIEW_DESC){.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY, .Texture2DArray = {.ArraySize = 1}}, rtv);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    view_all();
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, SLOTS, streams);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    read_target(image, read);
    const UINT *texels = finish(read);
    if (!texels)
        return 3;
    for (UINT y = 0; y < 64; y += 9)
        for (UINT x = 0; x < 64; x += 7)
            if (!close_to(texels[y * 64 + x], 0x80400000 | (y * 4 + 2) << 8 | (x * 4 + 2)))
                return UINT64_C(0xbad) << 48 | (UINT64)(y << 8 | x) << 32 | texels[y * 64 + x];
    return 0x51201016;
}
