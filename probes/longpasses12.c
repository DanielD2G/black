// Four lists paint disjoint stripes of the same image. Each signal precedes
// the next list, but the program asks about the first only after all four.
// tools/tests/queue12 also checks which signals reached Vulkan separately.
#include "small12.h"
#include "dxil/resourceviews.h"

#define CHECK(call) if (FAILED(call)) return 0xbad0000 + __LINE__

#ifndef PIXELS_PER_DRAW
#define PIXELS_PER_DRAW 1
#endif

uint64_t entry(void) {
    ID3D12Resource *image, *read;
    ID3D12DescriptorHeap *colors;
    ID3D12PipelineState *pipeline;
    ID3D12Fence *fence;
    CHECK(start());
    CHECK(target(&image));
    CHECK(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 64 * 4, &read));
    CHECK(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, FALSE, &colors));
    CHECK(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence));
    CHECK(signature(&desc.pRootSignature));
    desc.VS = (D3D12_SHADER_BYTECODE){layer_vs, sizeof(layer_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){layer_ps, sizeof(layer_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){0};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    CHECK(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline));
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
    ID3D12GraphicsCommandList *copy = list;
    for (UINT stripe = 0; stripe < 4; ++stripe) {
        ID3D12CommandAllocator *pool;
        CHECK(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool));
        CHECK(ID3D12Device_CreateCommandList(dev, 0, 0, pool, pipeline, &IID_ID3D12GraphicsCommandList, (void **)&list));
        if (!stripe) {
            const float blue[] = {0, 0, 1, 1};
            ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, blue, 0, NULL);
        }
        view_all();
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, desc.pRootSignature);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        for (UINT i = 0; i < 1024; i += PIXELS_PER_DRAW) {
            LONG x = i % 64, y = stripe * 16 + i / 64;
            const D3D12_RECT span = {x, y, x + PIXELS_PER_DRAW, y + 1};
            ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &span);
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
        }
        CHECK(ID3D12GraphicsCommandList_Close(list));
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
        CHECK(ID3D12CommandQueue_Signal(queue, fence, stripe + 1));
    }
    CHECK(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL));
    if (ID3D12Fence_GetCompletedValue(fence) < 1)
        return 2;
    list = copy;
    read_target(image, read);
    const UINT *pixels = finish(read);
    if (!pixels || ID3D12Fence_GetCompletedValue(fence) < 4)
        return 3;
    for (UINT i = 0; i < 64 * 64; ++i)
        if (pixels[i] != 0xff0000ff)
            return 0xbad00000 | i;
    return 0x12001000;
}
