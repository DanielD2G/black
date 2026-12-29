#include "small12.h"

enum { BYTES = 65536, BUFFERS = 3, CASES = 5 };
static const UINT bytes[CASES] = {4, 0x24, 0xfffc, BYTES, 0xd8};
static const D3D12_RECT rect = {1, 0, 8, 1};
static const D3D12_DESCRIPTOR_HEAP_TYPE kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
static ID3D12DescriptorHeap *visible, *plain;

static D3D12_GPU_DESCRIPTOR_HANDLE address(UINT i) {
    D3D12_GPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(visible);
    at.ptr += i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, kind);
    return at;
}

static void order(ID3D12Resource *buffer) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {buffer}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void clear(ID3D12Resource *buffer, UINT i, UINT value, BOOL partial) {
    const UINT values[] = {value, value, value, value};
    ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, address(i), slot_of(plain, kind, i),
        buffer, values, partial, partial ? &rect : NULL);
    order(buffer);
}

uint64_t entry(void) {
    const D3D12_HEAP_DESC heap = {.SizeInBytes = BUFFERS * BYTES, .Properties = {.Type = D3D12_HEAP_TYPE_DEFAULT},
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    const D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 0};
    const D3D12_ROOT_PARAMETER param = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        .DescriptorTable = {1, &range}};
    const D3D12_ROOT_SIGNATURE_DESC root = {.NumParameters = 1, .pParameters = &param};
    const D3D12_INDIRECT_ARGUMENT_DESC action = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH};
    const D3D12_COMMAND_SIGNATURE_DESC sig = {sizeof(D3D12_DISPATCH_ARGUMENTS), 1, &action, 0};
    ID3D12Heap *storage;
    ID3D12CommandSignature *commands;
    ID3D12Resource *counters[BUFFERS], *read;
    ID3DBlob *blob;
    ID3D12RootSignature *layout;
    ID3D12PipelineState *pipeline;
    const D3D12_RESOURCE_STATES uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS, src = D3D12_RESOURCE_STATE_COPY_SOURCE;
    (void)desc;
    if (FAILED(start()) || FAILED(ID3D12Device_CreateHeap(dev, &heap, &IID_ID3D12Heap, (void **)&storage)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, BUFFERS * CASES * BYTES, &read)) ||
        FAILED(heap_of(kind, BUFFERS * CASES, TRUE, &visible)) || FAILED(heap_of(kind, BUFFERS * CASES, FALSE, &plain)) ||
        FAILED(D3D12SerializeRootSignature(&root, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
            &IID_ID3D12RootSignature, (void **)&layout)) ||
        FAILED(ID3D12Device_CreateCommandSignature(dev, &sig, NULL, &IID_ID3D12CommandSignature, (void **)&commands)))
        return 1;
    const D3D12_COMPUTE_PIPELINE_STATE_DESC compute = {.pRootSignature = layout, .CS = {add_cs, sizeof(add_cs)}};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &compute, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 2;
    for (UINT j = 0; j < BUFFERS; ++j) {
        if (FAILED(ID3D12Device_CreatePlacedResource(dev, storage, j * BYTES, &info, uav, NULL,
                                                     &IID_ID3D12Resource, (void **)&counters[j])))
            return 3;
        for (UINT k = 0; k < CASES; ++k) {
            const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_TYPELESS,
                .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
                .Buffer = {.NumElements = bytes[k] / 4, .Flags = D3D12_BUFFER_UAV_FLAG_RAW}};
            UINT i = j * CASES + k;
            ID3D12Device_CreateUnorderedAccessView(dev, counters[j], NULL, &view, slot_of(visible, kind, i));
            ID3D12Device_CreateUnorderedAccessView(dev, counters[j], NULL, &view, slot_of(plain, kind, i));
        }
    }
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &visible);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, layout);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    for (UINT k = 0; k < CASES; ++k) {
        for (UINT j = 0; j < BUFFERS; ++j) {
            ID3D12Resource *b = counters[j];
            UINT full = j * CASES + 3;
            clear(b, full, 0, FALSE);
            ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, address(full));
            ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
            order(b);
            clear(b, j * CASES + k, k == 4 ? 0 : 7, k == 3);
            ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
            order(b);
        }
        if (k == 4) {
            transition(list, counters[1], uav, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            ID3D12GraphicsCommandList_ExecuteIndirect(list, commands, 1, counters[1], 0, NULL, 0);
            transition(list, counters[1], D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, uav);
        }
        for (UINT j = 0; j < BUFFERS; ++j) {
            transition(list, counters[j], uav, src);
            ID3D12GraphicsCommandList_CopyBufferRegion(list, read, (j * CASES + k) * BYTES, counters[j], 0, BYTES);
            transition(list, counters[j], src, uav);
        }
    }
    const UINT *data = finish(read);
    if (!data)
        return 4;
    for (UINT j = 0; j < BUFFERS; ++j)
        for (UINT k = 0; k < CASES; ++k)
            for (UINT w = 0; w < BYTES / 4; ++w) {
                BOOL covered = k == 3 ? w >= 1 && w < 8 : w < bytes[k] / 4;
                UINT expected = covered ? (k == 4 ? 0 : 7) : (w < 3);
                if (w < 3)
                    expected += 1 + (k == 4 && j == 2);
                if (data[(j * CASES + k) * BYTES / 4 + w] != expected)
                    return 0xbad00000 | j << 18 | k << 14 | w;
            }
    return 0x51200000 | BUFFERS * CASES;
}
