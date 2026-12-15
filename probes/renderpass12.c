#include "pipeline12.h"

_Static_assert(offsetof(ID3D12GraphicsCommandList4Vtbl, BeginRenderPass) == 68 * 8 &&
                   offsetof(ID3D12GraphicsCommandList4Vtbl, EndRenderPass) == 69 * 8 &&
                   sizeof(D3D12_RENDER_PASS_RENDER_TARGET_DESC) == 88 &&
                   offsetof(D3D12_RENDER_PASS_RENDER_TARGET_DESC, BeginningAccess.Clear.ClearValue) == 12 &&
                   offsetof(D3D12_RENDER_PASS_RENDER_TARGET_DESC, EndingAccess) == 32,
               "D3D12 render pass Win64 ABI");

enum { W = 64, H = 64, PITCH = 4 * W };
static const D3D12_RECT clips[] = {{4, 6, 40, 52}, {24, 20, 60, 58}};
#define LAYER(r, g, b) {{-1, 1, 0, 1, r, g, b, 1}, {3, 1, 0, 1, r, g, b, 1}, {-1, -3, 0, 1, r, g, b, 1}}
static const float vertices[][3][8] = {LAYER(1, 0, 0), LAYER(0, 0, 1)};

static HRESULT resource(ID3D12Device *dev, D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info,
                        D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

static uint64_t verify(const UINT *pixels) {
    for (UINT y = 0; y < H; ++y) {
        for (UINT x = 0; x < W; ++x) {
            UINT expected = x >= 24 && x < 60 && y >= 20 && y < 58 ? 0xffff0000 :
                            x >= 4 && x < 40 && y >= 6 && y < 52 ? 0xff0000ff : 0xff00ff00;
            UINT actual = pixels[y * W + x];
            if (actual != expected)
                return (0xeeull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | actual;
        }
    }
    return 0x52500000 | (W * H);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList4 *list;
    ID3D12Fence *fence;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)))
        return 1;

    ID3D12Resource *target, *upload, *read;
    const D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W,
        .Height = H, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, rt, &target)))
        return 2;
    ID3D12DescriptorHeap *heap;
    const D3D12_DESCRIPTOR_HEAP_DESC rtv = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &rtv, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 3;
    D3D12_CPU_DESCRIPTOR_HANDLE color = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, color);

    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *paint;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 4;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&paint)))
        return 5;
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(vertices),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)))
        return 6;
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 7;
    for (UINT i = 0; i < sizeof(vertices); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)vertices)[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(vertices),
                                   sizeof(vertices[0][0])};
    buffer.Width = PITCH * H;
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &read)))
        return 8;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, paint,
                                              &IID_ID3D12GraphicsCommandList4, (void **)&list)))
        return 9;

    const D3D12_VIEWPORT viewport = {0, 0, W, H, 0, 1};
    ID3D12GraphicsCommandList4_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList4_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList4_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList4_IASetVertexBuffers(list, 0, 1, &vb);
    D3D12_RENDER_PASS_RENDER_TARGET_DESC pass = {
        .cpuDescriptor = color,
        .BeginningAccess = {.Type = D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_CLEAR,
                            .Clear.ClearValue = {.Format = tex.Format, .Color = {0, 1, 0, 1}}},
        .EndingAccess.Type = D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE};
    for (UINT i = 0; i < 2; ++i) {
        ID3D12GraphicsCommandList4_BeginRenderPass(list, 1, &pass, NULL, D3D12_RENDER_PASS_FLAG_NONE);
        ID3D12GraphicsCommandList4_RSSetScissorRects(list, 1, &clips[i]);
        ID3D12GraphicsCommandList4_DrawInstanced(list, 3, 1, 3 * i, 0);
        ID3D12GraphicsCommandList4_EndRenderPass(list);
        pass.BeginningAccess.Type = D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE;
    }
    transition((ID3D12GraphicsCommandList *)list, target, rt, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {tex.Format, W, H, 1, PITCH}}};
    ID3D12GraphicsCommandList4_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
    if (FAILED(ID3D12GraphicsCommandList4_Close(list)))
        return 10;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) || ID3D12Fence_GetCompletedValue(fence) != 1)
        return 11;
    const D3D12_RANGE read_range = {0, PITCH * H};
    if (FAILED(ID3D12Resource_Map(read, 0, &read_range, &mapped)))
        return 12;
    uint64_t result = verify(mapped);
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList4_Release(list);
    ID3D12PipelineState_Release(paint);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Resource_Release(read);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(target);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
