// Clears through one view of an image and draws through another. The clear goes into the pass of the
// draw, or the pass begins with it, and either of them only knows the format of the draw. At the end
// images come and go, so that a view of a new one can get the handle of an old one.
#include "resourcecases12.h"
#include "dxil/resourceviews.h"

#define CHECK(call) if (FAILED(call)) return 0xbad0000 + __LINE__
#define FMT(x) DXGI_FORMAT_##x
enum { SIDE = 16, PITCH = 256, IMAGE = PITCH * SIDE, FIRST = 3, LAST = 12 };
// Clear after a draw or in the next list, before a draw in the same batch,
// or in a separate batch before drawing or reading back the whole image.
enum { AFTER, NEXT, BEFORE, SPLIT, COPY, ORDERS };
enum { ROUNDS = 64 };

static const struct { BYTE image, drawn, cleared, bytes; float color[4]; uint32_t texel[2]; } cases[] = {
    {FMT(R16_TYPELESS), FMT(R16_FLOAT), FMT(R16_UNORM), 2, {1}, {0xffff}},
    {FMT(R16_TYPELESS), FMT(R16_UNORM), FMT(R16_FLOAT), 2, {1}, {0x3c00}},
    {FMT(R16_TYPELESS), FMT(R16_UNORM), FMT(R16_UNORM), 2, {1}, {0xffff}},
    {FMT(R16G16_TYPELESS), FMT(R16G16_FLOAT), FMT(R16G16_UNORM), 4, {1, 0.2f}, {0x3333ffff}},
    {FMT(R16G16_TYPELESS), FMT(R16G16_UNORM), FMT(R16G16_FLOAT), 4, {1, -2}, {0xc0003c00}},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_FLOAT), FMT(R16G16B16A16_UNORM), 8, {1, 1, 1, 1}, {~0u, ~0u}},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_FLOAT), FMT(R16G16B16A16_UNORM), 8, {0}, {0, 0}},
    {FMT(R16G16B16A16_TYPELESS), FMT(R16G16B16A16_UNORM), FMT(R16G16B16A16_FLOAT), 8, {1, 0.5f, 2, 1}, {0x38003c00, 0x3c004000}},
    {FMT(R8G8_TYPELESS), FMT(R8G8_UNORM), FMT(R8G8_SNORM), 2, {1, -1}, {0x817f}},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_UNORM), FMT(R8G8B8A8_UNORM_SRGB), 4, {0.5f, 0.2f, 1, 0.2f}, {0x33ff7cbc}},
    {FMT(R8G8B8A8_TYPELESS), FMT(R8G8B8A8_UNORM), FMT(R8G8B8A8_UNORM), 4, {0.2f, 0.4f, 1, 0.6f}, {0x99ff6633}},
    {FMT(B8G8R8A8_TYPELESS), FMT(B8G8R8A8_UNORM), FMT(B8G8R8A8_UNORM_SRGB), 4, {0.5f, 0.2f, 1, 0.2f}, {0x33bc7cff}},
};
enum { CASES = sizeof(cases) / sizeof(*cases) };

static D3D12_GRAPHICS_PIPELINE_STATE_DESC state = {
    .VS = {layer_vs, sizeof(layer_vs)}, .PS = {layer_ps, sizeof(layer_ps)},
    .BlendState.RenderTarget[0] = {.SrcBlend = D3D12_BLEND_ONE, .DestBlend = D3D12_BLEND_ZERO, .BlendOp = D3D12_BLEND_OP_ADD,
        .SrcBlendAlpha = D3D12_BLEND_ONE, .DestBlendAlpha = D3D12_BLEND_ZERO, .BlendOpAlpha = D3D12_BLEND_OP_ADD,
        .LogicOp = D3D12_LOGIC_OP_NOOP, .RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL},
    .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = TRUE},
    .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, .SampleMask = UINT_MAX,
    .NumRenderTargets = 1, .SampleDesc = {1, 0}};
static const D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
static const D3D12_RECT part = {FIRST, FIRST, LAST, LAST};

static void draw(ID3D12PipelineState *pipeline, D3D12_CPU_DESCRIPTOR_HANDLE target) {
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, state.pRootSignature);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &part);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &target, FALSE, NULL);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
}

// The first wrong texel, or -1. A draw that comes last hides its part of the clear.
static int wrong(const BYTE *image, UINT index, int order) {
    for (UINT i = 0; i < SIDE * SIDE; ++i) {
        const UINT x = i % SIDE, y = i / SIDE;
        const int hidden = (order == BEFORE || order == SPLIT) && x >= FIRST && x < LAST && y >= FIRST && y < LAST;
        const BYTE *at = image + y * PITCH + x * cases[index].bytes, *want = (const BYTE *)cases[index].texel;
        static const BYTE zero[8];
        if (order == BEFORE && cases[index].drawn == cases[index].cleared &&
            x >= FIRST - 1 && x <= LAST && y >= FIRST - 1 && y <= LAST)
            want = zero;
        for (UINT b = 0; b < cases[index].bytes && !hidden; ++b)
            if (at[b] != want[b])
                return (int)i;
    }
    return -1;
}

static HRESULT target(UINT width, UINT height, DXGI_FORMAT format, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC info = {
        .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = width, .Height = height, .DepthOrArraySize = 1,
        .MipLevels = 1, .Format = format, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    return ID3D12Device_CreateCommittedResource(device, &heap, 0, &info, D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

// A rectangle of ones through another view of an image of halves, in many images one after another.
static uint32_t reborn(ID3D12Resource *read, D3D12_CPU_DESCRIPTOR_HANDLE half, D3D12_CPU_DESCRIPTOR_HANDLE one, UINT64 value) {
    static const float zeros[4], ones[4] = {1};
    for (UINT i = 0; i < ROUNDS; ++i) {
        const UINT width = SIDE + i * 7 % 80, height = SIDE + i * 13 % 90;
        const D3D12_RECT left = {FIRST, FIRST, (LONG)width / 2, (LONG)height - FIRST};
        const D3D12_RECT right = {left.right, FIRST, (LONG)width - FIRST, left.bottom};
        ID3D12Resource *image;
        CHECK(target(width, height, FMT(R16_TYPELESS), &image));
        D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = FMT(R16_FLOAT), .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
        ID3D12Device_CreateRenderTargetView(device, image, &view, half);
        view.Format = FMT(R16_UNORM);
        ID3D12Device_CreateRenderTargetView(device, image, &view, one);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, half, zeros, 0, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, one, ones, 1, &left);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, one, ones, 1, &right);
        transition(image, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = image},
            to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                  .PlacedFootprint = {0, {FMT(R16_UNORM), width, height, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        CHECK(ID3D12GraphicsCommandList_Close(list));
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
        CHECK(ID3D12CommandQueue_Signal(queue, fence, value + i));
        CHECK(ID3D12Fence_SetEventOnCompletion(fence, value + i, NULL));
        CHECK(ID3D12CommandAllocator_Reset(pool));
        CHECK(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
        ID3D12Resource_Release(image);
        const BYTE *data;
        CHECK(ID3D12Resource_Map(read, 0, NULL, (void **)&data));
        for (UINT y = 0; y < height; ++y)
            for (UINT x = 0; x < width; ++x) {
                const int inside = x >= FIRST && x < width - FIRST && y >= FIRST && y < height - FIRST;
                if (((const uint16_t *)(data + y * PITCH))[x] != (inside ? 0xffff : 0))
                    return 0xbad80000u | i;
            }
        ID3D12Resource_Unmap(read, 0, NULL);
    }
    return 0;
}

uint64_t entry(void) {
    ID3D12Resource *read, *images[CASES][ORDERS];
    ID3D12PipelineState *pipelines[CASES];
    ID3D12DescriptorHeap *views;
    ID3D12CommandAllocator *other;
    ID3D12GraphicsCommandList *before;
    if (!start() || !staging(D3D12_HEAP_TYPE_READBACK, CASES * ORDERS * IMAGE / PAGE + 1, &read))
        return 1;
    const D3D12_DESCRIPTOR_HEAP_DESC all = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = CASES * ORDERS * 2};
    const D3D12_ROOT_SIGNATURE_DESC signature = {0};
    CHECK(ID3D12Device_CreateDescriptorHeap(device, &all, &IID_ID3D12DescriptorHeap, (void **)&views));
    CHECK(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&other));
    CHECK(ID3D12Device_CreateCommandList(device, 0, 0, other, NULL, &IID_ID3D12GraphicsCommandList, (void **)&before));
    if (!(state.pRootSignature = root_signature(&signature)))
        return 2;
    const UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(device, all.Type);
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    ID3D12GraphicsCommandList *const second = list;
    for (UINT i = 0; i < CASES; ++i) {
        state.RTVFormats[0] = cases[i].drawn;
        CHECK(ID3D12Device_CreateGraphicsPipelineState(device, &state, &IID_ID3D12PipelineState, (void **)&pipelines[i]));
        for (UINT order = 0; order < ORDERS; ++order) {
            CHECK(target(SIDE, SIDE, cases[i].image, &images[i][order]));
            const D3D12_CPU_DESCRIPTOR_HANDLE drawn = at, cleared = {at.ptr + step};
            D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = cases[i].drawn, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
            ID3D12Device_CreateRenderTargetView(device, images[i][order], &view, drawn);
            view.Format = cases[i].cleared;
            ID3D12Device_CreateRenderTargetView(device, images[i][order], &view, cleared);
            at.ptr += 2 * step;
            if (order == NEXT) {
                // The end of the first list, so that the pass is still open when the second one begins.
                list = before;
                draw(pipelines[i], drawn);
                CHECK(ID3D12GraphicsCommandList_Close(list));
                list = second;
            } else if (order == AFTER) {
                draw(pipelines[i], drawn);
            }
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, cleared, cases[i].color, 0, NULL);
            const UINT64 value = 2 * (i * ORDERS + order + 1);
            if (order == SPLIT || order == COPY) {
                if (!submit(value - 1))
                    return 3;
                CHECK(ID3D12CommandAllocator_Reset(pool));
                CHECK(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
            }
            if (order == BEFORE || order == SPLIT) {
                // The draw covers the middle of this clear. Its border survives the draw.
                if (order == BEFORE && cases[i].drawn == cases[i].cleared) {
                    const D3D12_RECT edge = {FIRST - 1, FIRST - 1, LAST + 1, LAST + 1};
                    const float zero[4] = {0};
                    ID3D12GraphicsCommandList_ClearRenderTargetView(list, cleared, zero, 1, &edge);
                }
                draw(pipelines[i], drawn);
            }
            transition(images[i][order], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
            const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = images[i][order]},
                to = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                      .PlacedFootprint = {(i * ORDERS + order) * IMAGE, {cases[i].cleared, SIDE, SIDE, 1, PITCH}}};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
            CHECK(ID3D12GraphicsCommandList_Close(list));
            ID3D12CommandList *both[] = {(ID3D12CommandList *)before, (ID3D12CommandList *)list};
            ID3D12CommandQueue_ExecuteCommandLists(queue, order == NEXT ? 2 : 1, both + (order != NEXT));
            CHECK(ID3D12CommandQueue_Signal(queue, fence, value));
            CHECK(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
            CHECK(ID3D12CommandAllocator_Reset(pool));
            CHECK(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
            if (order == NEXT) {
                CHECK(ID3D12CommandAllocator_Reset(other));
                CHECK(ID3D12GraphicsCommandList_Reset(before, other, NULL));
            }
        }
    }
    const BYTE *data;
    CHECK(ID3D12Resource_Map(read, 0, NULL, (void **)&data));
    for (UINT i = 0; i < CASES * ORDERS; ++i) {
        const int texel = wrong(data + i * IMAGE, i / ORDERS, i % ORDERS);
        if (texel >= 0)
            return 0xbad00000u | i / ORDERS << 12 | i % ORDERS << 8 | texel;
        ID3D12Resource_Release(images[i / ORDERS][i % ORDERS]);
    }
    ID3D12Resource_Unmap(read, 0, NULL);
    at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    const uint32_t stale = reborn(read, at, (D3D12_CPU_DESCRIPTOR_HANDLE){at.ptr + step}, 2 * CASES * ORDERS + 1);
    if (stale)
        return stale;
    for (UINT i = 0; i < CASES; ++i)
        ID3D12PipelineState_Release(pipelines[i]);
    ID3D12RootSignature_Release(state.pRootSignature);
    ID3D12DescriptorHeap_Release(views);
    ID3D12GraphicsCommandList_Release(before);
    ID3D12CommandAllocator_Release(other);
    ID3D12Resource_Release(read);
    return finish(0x9a55c1ea);
}
