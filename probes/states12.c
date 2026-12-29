#include "pipeline12.h"

// States that only the general converter draws with: a D16 shadow pass without
// a pixel shader, single points, a strip restarted by its indices, and integer
// clears.
enum { SIDE = 64, PITCH = 256, BYTES = SIDE * PITCH };
#define CENTER(x, y) ((2 * (x) + 1) / (float)SIDE - 1), (1 - (2 * (y) + 1) / (float)SIDE)
#define RED 1, 0, 0, 1
#define GREEN 0, 1, 0, 1
#define BLUE 0, 0, 1, 1
static const struct {
    float vertex[17][8];
    UINT16 index[9];
} mesh = {
    .vertex = {
        // The shadow covers the left half at depth 0.25.
        {-1, 1, .25f, 1, RED}, {0, 1, .25f, 1, RED}, {-1, -1, .25f, 1, RED}, {0, -1, .25f, 1, RED},
        // Everything else is drawn at 0.5, behind it.
        {-1, 1, .5f, 1, BLUE}, {3, 1, .5f, 1, BLUE}, {-1, -3, .5f, 1, BLUE},
        {CENTER(40, 8), 0, 1, GREEN}, {CENTER(3, 60), 0, 1, GREEN},
        // Two columns, eight pixels wide and as many apart.
        {.25f, 0, 0, 1, RED}, {.5f, 0, 0, 1, RED}, {.25f, -.5f, 0, 1, RED}, {.5f, -.5f, 0, 1, RED},
        {.75f, 0, 0, 1, RED}, {1, 0, 0, 1, RED}, {.75f, -.5f, 0, 1, RED}, {1, -.5f, 0, 1, RED},
    },
    .index = {9, 10, 11, 12, 0xffff, 13, 14, 15, 16},
};

static UINT expected(UINT x, UINT y) {
    // The pixel shader scales and offsets the colors of the vertices.
    const UINT blue = 0xffff4020, red = 0xff0040df, green = 0xff00bf20;
    if ((x == 40 && y == 8) || (x == 3 && y == 60))
        return green;
    if (y >= 32 && y < 48 && x >= 40 && (x < 48 || x >= 56))
        return red;
    return x < 32 ? 0xff000000 : blue;
}

static int alike(UINT a, UINT b) {
    for (UINT i = 0; i < 32; i += 8) {
        int d = (int)(a >> i & 255) - (int)(b >> i & 255);
        if (d < -1 || d > 1)
            return 0;
    }
    return 1;
}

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
    enum { SHADOW, BEHIND, POINTS, STRIP, COUNT };
    ID3D12PipelineState *pipelines[COUNT];
    for (UINT i = 0; i < COUNT; ++i) {
        const int shadow = i == SHADOW;
        desc.pRootSignature = root;
        desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
        desc.DSVFormat = DXGI_FORMAT_D16_UNORM;
        desc.DepthStencilState.DepthEnable = TRUE;
        desc.DepthStencilState.DepthWriteMask = shadow ? D3D12_DEPTH_WRITE_MASK_ALL : D3D12_DEPTH_WRITE_MASK_ZERO;
        desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS;
        desc.PS.pShaderBytecode = shadow ? NULL : linked12_ps;
        desc.PS.BytecodeLength = shadow ? 0 : sizeof(linked12_ps);
        desc.NumRenderTargets = !shadow;
        desc.RTVFormats[0] = shadow ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_R8G8B8A8_UNORM;
        desc.PrimitiveTopologyType = i == POINTS ? D3D12_PRIMITIVE_TOPOLOGY_TYPE_POINT : D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        desc.IBStripCutValue = i == STRIP ? D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_0xFFFF : D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED;
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipelines[i])))
            return 0x10 + i;
    }
    ID3D12Resource *target, *integers, *depth, *upload, *read;
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 2 * BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET, source = D3D12_RESOURCE_STATE_COPY_SOURCE;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &target)))
        return 3;
    image.Format = DXGI_FORMAT_R16G16_TYPELESS;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, rt, &integers)))
        return 4;
    image.Format = DXGI_FORMAT_D16_UNORM;
    image.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, image, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
        FAILED(resource(D3D12_HEAP_TYPE_UPLOAD, buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(resource(D3D12_HEAP_TYPE_READBACK, buffer, D3D12_RESOURCE_STATE_COPY_DEST, &read)))
        return 5;
    const D3D12_RANGE none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 6;
    for (UINT i = 0; i < sizeof(mesh) / 4; ++i)
        ((volatile UINT *)mapped)[i] = ((const UINT *)&mesh)[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs),
                                      dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(dsvs),
        whole = {rtv.ptr + ID3D12Device_GetDescriptorHandleIncrementSize(dev, colors.Type)};
    const D3D12_RENDER_TARGET_VIEW_DESC pair = {.Format = DXGI_FORMAT_R16G16_SINT,
                                                .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    ID3D12Device_CreateRenderTargetView(dev, integers, &pair, whole);
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, dsv);
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, pipelines[SHADOW],
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 7;
    const UINT64 at = ID3D12Resource_GetGPUVirtualAddress(upload);
    const D3D12_VERTEX_BUFFER_VIEW vb = {at, sizeof(mesh.vertex), sizeof(mesh.vertex[0])};
    const D3D12_INDEX_BUFFER_VIEW ib = {at + offsetof(__typeof__(mesh), index), sizeof(mesh.index), DXGI_FORMAT_R16_UINT};
    const D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT full = {0, 0, SIDE, SIDE};
    const float black[] = {0, 0, 0, 1}, wide[] = {-3.75f, 99999, 0, 0};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, whole, wide, 0, NULL);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &full);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 0, NULL, FALSE, &dsv);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    ID3D12GraphicsCommandList_DrawInstanced(list, 4, 1, 0, 0);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, &dsv);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[BEHIND]);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 4, 0);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[POINTS]);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_POINTLIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 2, 1, 7, 0);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[STRIP]);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 9, 1, 0, 0, 0);
    transition(list, target, rt, source);
    transition(list, integers, rt, source);
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_TEXTURE_COPY_LOCATION from = {i ? integers : target, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
            to = {read, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {i * BYTES,
                {i ? DXGI_FORMAT_R16G16_TYPELESS : DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, PITCH}}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    ID3D12CommandList *lists[] = {(ID3D12CommandList *)list};
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
        return 9;
    const UINT *pixels = mapped;
    UINT good = 0;
    for (UINT y = 0; y < SIDE; ++y)
        for (UINT x = 0; x < SIDE; ++x) {
            UINT value = pixels[y * PITCH / 4 + x];
            if (!alike(value, expected(x, y)))
                return UINT64_C(0xbad) << 48 | (UINT64)y << 40 | (UINT64)x << 32 | value;
            good += pixels[BYTES / 4 + y * PITCH / 4 + x] == 0x7ffffffd;
        }
    return 0x51200000u | good;
}
