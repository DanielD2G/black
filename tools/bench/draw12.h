#ifdef BLACK_BENCH_FRAME11
#include "frame11_draw.h"
#else
// Measure Win64 calls at the guest boundary. The first list is closed and
// discarded after timing each command separately. The second is submitted.
enum { DRAWS = 10000 };
static UINT64 cpu_ns(void) {
    FILETIME created, exited, kernel, user;
    if (!GetThreadTimes(GetCurrentThread(), &created, &exited, &kernel, &user))
        return 0;
    return (((UINT64)user.dwHighDateTime << 32) + user.dwLowDateTime +
            ((UINT64)kernel.dwHighDateTime << 32) + kernel.dwLowDateTime) * 100;
}
static UINT64 wall_ticks(void) {
    LARGE_INTEGER v;
    QueryPerformanceCounter(&v);
    return v.QuadPart;
}
static void report(UINT64 draw, UINT64 table, UINT64 barrier, UINT64 record, UINT64 cpu, UINT64 wall) {
    LARGE_INTEGER frequency;
    QueryPerformanceFrequency(&frequency);
    UINT64 values[] = {draw, table, barrier, record, cpu, wall, frequency.QuadPart};
    char line[192] = "draw12";
    UINT n = 6;
    for (UINT i = 0; i < sizeof(values) / sizeof(*values); ++i) {
        char reverse[21];
        UINT len = 0;
        UINT64 v = values[i];
        do { reverse[len++] = '0' + v % 10; v /= 10; } while (v);
        line[n++] = ' ';
        while (len) line[n++] = reverse[--len];
    }
    line[n] = 0;
    OutputDebugStringA(line);
}
static void bind_draw(ID3D12RootSignature *root, ID3D12DescriptorHeap *bindings,
                      D3D12_GPU_DESCRIPTOR_HANDLE table, D3D12_CPU_DESCRIPTOR_HANDLE rtv,
                      const D3D12_VERTEX_BUFFER_VIEW *vb, const D3D12_INDEX_BUFFER_VIEW *ib) {
    const D3D12_RECT tile = {0, 0, 8, 8};
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &bindings);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, table);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, vb);
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, ib);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &tile);
}
static int benchmark_draws(IDXGISwapChain3 *swap, ID3D12Resource *target,
                           D3D12_CPU_DESCRIPTOR_HANDLE rtv, ID3D12PipelineState *pso,
                           ID3D12RootSignature *root, ID3D12DescriptorHeap *bindings,
                           D3D12_GPU_DESCRIPTOR_HANDLE first, UINT stride, UINT frame,
                           const D3D12_VERTEX_BUFFER_VIEW *vb, const D3D12_INDEX_BUFFER_VIEW *ib) {
    D3D12_GPU_DESCRIPTOR_HANDLE heap[4];
    for (UINT i = 0; i < 4; ++i) heap[i].ptr = first.ptr + i * 2 * stride;
    D3D12_RESOURCE_BARRIER barriers[2] = {
        {.Transition = {target, UINT_MAX, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}},
        {.Transition = {target, UINT_MAX, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT}}};
    bind_draw(root, bindings, first, rtv, vb, ib);
    UINT64 t0 = cpu_ns();
    for (UINT i = 0; i < DRAWS; ++i)
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, heap[i & 3]);
    UINT64 t1 = cpu_ns();
    for (UINT i = 0; i < DRAWS; ++i)
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barriers[i & 1]);
    UINT64 t2 = cpu_ns();
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
    for (UINT i = 0; i < DRAWS; ++i)
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 6, 1, INDEX_START, -1, 0);
    UINT64 t3 = cpu_ns();
    if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 0;
    UINT64 start = wall_ticks(), cpu = cpu_ns();
    if (!reset(pso)) return 0;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers);
    bind_draw(root, bindings, first, rtv, vb, ib);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    for (UINT i = 0; i < DRAWS; ++i) {
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, heap[(i + frame) & 3]);
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 6, 1, INDEX_START, -1, 0);
    }
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, barriers + 1);
    UINT64 recorded = cpu_ns();
    if (!submit_frames(swap, 1)) return 0;
    UINT64 end = cpu_ns(), wall = wall_ticks() - start;
    if (!t0 || t1 <= t0 || t2 <= t1 || t3 <= t2 || end <= cpu) return 0;
    report(t3 - t2, t1 - t0, t2 - t1, recorded - cpu, end - cpu, wall);
    return 1;
}
#endif
