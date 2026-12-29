#include "pipeline12.h"

// Attachments that a pipeline declares and a draw lacks, attachments of two
// sizes, a viewport that starts outside the target, a scissor without pixels
// and a vertex stream without a stride.
enum { SIDE = 64, PITCH = 256, BYTES = SIDE * PITCH, STRIPS = 4 };
static const struct {
    float position[4 * STRIPS][4], color[STRIPS][4];
} mesh = {
    .position = {
        // Depth alone, over the left quarter.
        {-1, 1, .25f, 1}, {-.5f, 1, .25f, 1}, {-1, -1, .25f, 1}, {-.5f, -1, .25f, 1},
        {-1, 1, .5f, 1}, {1, 1, .5f, 1}, {-1, -1, .5f, 1}, {1, -1, .5f, 1},
        // The viewport puts this quarter at pixel 32, 32.
        {0, 0, .3f, 1}, {1, 0, .3f, 1}, {0, -1, .3f, 1}, {1, -1, .3f, 1},
        {-1, 1, 0, 1}, {1, 1, 0, 1}, {-1, -1, 0, 1}, {1, -1, 0, 1},
    },
    .color = {{1, 1, 1, 1}, {0, 0, 1, 1}, {1, 0, 0, 1}, {0, 1, 0, 1}},
};

static ID3D12Device *dev;

static HRESULT resource(D3D12_HEAP_TYPE type, D3D12_RESOURCE_DESC what, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *rtvs, *dsvs;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC colors = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2},
                                     depths = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &colors, &IID_ID3D12DescriptorHeap, (void **)&rtvs)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &depths, &IID_ID3D12DescriptorHeap, (void **)&dsvs)))
        return 1;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    static D3D12_INPUT_ELEMENT_DESC split[2];
    split[0] = input[0], split[1] = input[1];
    split[1].InputSlot = 1, split[1].AlignedByteOffset = 0;
    // Two colors, though no draw binds the second one.
    ID3D12PipelineState *pipeline;
    desc.pRootSignature = root;
    desc.InputLayout.pInputElementDescs = split;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.NumRenderTargets = 2;
    desc.RTVFormats[1] = DXGI_FORMAT_R16G16B16A16_FLOAT;
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 3;
    ID3D12Resource *target, *depth, *upload, *read;
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET, source = D3D12_RESOURCE_STATE_COPY_SOURCE;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &target)))
        return 4;
    image.Width = image.Height = SIDE + 32;
    image.Format = DXGI_FORMAT_D32_FLOAT;
    image.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(resource(D3D12_HEAP_TYPE_UPLOAD, buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(resource(D3D12_HEAP_TYPE_READBACK, buffer, D3D12_RESOURCE_STATE_COPY_DEST, &read)))
        return 5;
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 6;
    for (UINT i = 0; i < sizeof(mesh) / 4; ++i)
        ((volatile UINT *)mapped)[i] = ((const UINT *)&mesh)[i];
    const D3D12_CPU_DESCRIPTOR_HANDLE dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(dsvs);
    D3D12_CPU_DESCRIPTOR_HANDLE rtv[2] = {ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs)};
    rtv[1].ptr = rtv[0].ptr + ID3D12Device_GetDescriptorHandleIncrementSize(dev, colors.Type);
    const D3D12_RENDER_TARGET_VIEW_DESC nothing = {.Format = DXGI_FORMAT_R16G16B16A16_FLOAT,
                                                   .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv[0]);
    ID3D12Device_CreateRenderTargetView(dev, NULL, &nothing, rtv[1]);
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, dsv);
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, pipeline,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 7;
    const UINT64 at = ID3D12Resource_GetGPUVirtualAddress(upload);
    const float black[] = {0, 0, 0, 1};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv[0], black, 0, NULL);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    for (UINT i = 0; i < STRIPS; ++i) {
        const D3D12_VIEWPORT viewport = {i == 2 ? -32 : 0, i == 2 ? -32 : 0, i == 2 ? 2 * SIDE : SIDE,
                                         i == 2 ? 2 * SIDE : SIDE, 0, 1};
        const D3D12_RECT scissor = {0, 0, i == 3 ? 0 : SIDE, SIDE};
        const D3D12_VERTEX_BUFFER_VIEW views[] = {
            {at + i * 64, 64, 16},
            {at + offsetof(__typeof__(mesh), color) + i * 16, 16, 0},
        };
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissor);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 2, views);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, i ? 1 + (i & 1) : 0, rtv, FALSE, &dsv);
        ID3D12GraphicsCommandList_DrawInstanced(list, 4, 1, 0, 0);
    }
    transition(list, target, rt, source);
    const D3D12_TEXTURE_COPY_LOCATION from = {target, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0,
            {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, PITCH}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
        return 9;
    const UINT *pixels = mapped;
    for (UINT y = 0; y < SIDE; ++y)
        for (UINT x = 0; x < SIDE; ++x) {
            const UINT value = pixels[y * PITCH / 4 + x];
            // The pixel shader scales and offsets the colors.
            const UINT wanted = x < 16 ? 0xff000000 : x >= 32 && y >= 32 ? 0xff0040df : 0xffff4020;
            for (UINT i = 0; i < 32; i += 8)
                if ((value >> i & 255) + 1 - (wanted >> i & 255) > 2)
                    return UINT64_C(0xbad) << 48 | (UINT64)y << 40 | (UINT64)x << 32 | value;
        }
    return 0x51201002;
}
