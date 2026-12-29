// Lists that nobody executes name something that ends right after. Each round
// names it in one way only: by its handle, by its address or by a view of it.
// The list is long or short, and closed or still open. Neither what ends next
// nor the list itself may notice.
#include "pipeline12.h"

enum { TARGET_SLICE, CLEAR_SLICE, DEPTH, CLEAR_DEPTH, TRANSITION, ALIAS_FROM, ALIAS_TO, COPY_FROM, COPY_TO,
       BYTES_FROM, BYTES_TO, TEXELS_FROM, TEXELS_TO, RESOLVE_FROM, RESOLVE_TO, REGION_FROM, REGION_TO, CLEAR_IMAGE,
       CLEAR_SLICES, CLEAR_BUFFER, DISCARD, VERTICES, INDICES, CONSTANTS, READS, WRITES, KERNEL_CONSTANTS,
       KERNEL_READS, KERNEL_WRITES, ARGUMENTS, COUNT, RESULTS, WAYS, FORMS = 4, ROUNDS = WAYS * FORMS * 6 };
enum { BUFFER, PLACED, IMAGE, ARRAY, SAMPLES, DEEP, THINGS };
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define TARGET D3D12_RESOURCE_STATE_RENDER_TARGET
#define UAV D3D12_RESOURCE_STATE_UNORDERED_ACCESS
enum { SIDE = 64, BYTES = 65536 };

static ID3D12Device *dev;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12GraphicsCommandList1 *list1;
static ID3D12DescriptorHeap *rtv, *dsv, *seen, *hidden;
static ID3D12Heap *memory;
static ID3D12RootSignature *root;
static ID3D12PipelineState *pipeline;
static ID3D12CommandSignature *draws;
static ID3D12QueryHeap *stamps;
static ID3D12Resource *still[THINGS];

static const BYTE kinds[WAYS] = {
    [TARGET_SLICE] = ARRAY, [CLEAR_SLICE] = ARRAY, [DEPTH] = DEEP, [CLEAR_DEPTH] = DEEP, [TRANSITION] = IMAGE,
    [ALIAS_FROM] = PLACED, [ALIAS_TO] = PLACED, [TEXELS_FROM] = IMAGE, [TEXELS_TO] = ARRAY,
    [RESOLVE_FROM] = SAMPLES, [RESOLVE_TO] = ARRAY, [REGION_FROM] = SAMPLES, [REGION_TO] = IMAGE,
    [CLEAR_IMAGE] = IMAGE, [CLEAR_SLICES] = ARRAY, [DISCARD] = IMAGE};

static HRESULT make(ID3D12Resource **out, int kind) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC info = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    if (kind == PLACED)
        return ID3D12Device_CreatePlacedResource(dev, memory, 0, &info, UAV, NULL, &IID_ID3D12Resource, (void **)out);
    if (kind != BUFFER) {
        info = (D3D12_RESOURCE_DESC){.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
            .DepthOrArraySize = kind == ARRAY ? 3 : 1, .MipLevels = 1, .Format = RGBA, .SampleDesc = {1, 0},
            .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        if (kind == SAMPLES)
            info.SampleDesc.Count = 4;
        else if (kind != DEEP)
            info.Flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        if (kind == DEEP)
            info.Format = DXGI_FORMAT_D32_FLOAT, info.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    }
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, &info, kind == BUFFER ? UAV : kind == DEEP ? D3D12_RESOURCE_STATE_DEPTH_WRITE : TARGET,
                                                NULL, &IID_ID3D12Resource, (void **)out);
}

static HRESULT descriptors(ID3D12DescriptorHeap **heap, D3D12_DESCRIPTOR_HEAP_TYPE type, int visible) {
    const D3D12_DESCRIPTOR_HEAP_DESC info = {.Type = type, .NumDescriptors = 2, .Flags = visible};
    return ID3D12Device_CreateDescriptorHeap(dev, &info, &IID_ID3D12DescriptorHeap, (void **)heap);
}

static D3D12_CPU_DESCRIPTOR_HANDLE host(ID3D12DescriptorHeap *heap) {
    return ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
}

// Another object ends. Nobody can say what depends on it, so the device takes
// every recording that there is.
static int other(void) {
    ID3D12DescriptorHeap *heap;
    if (FAILED(descriptors(&heap, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0)))
        return 0;
    ID3D12DescriptorHeap_Release(heap);
    return 1;
}

static void unordered(ID3D12Resource *it, int kind) {
    D3D12_UNORDERED_ACCESS_VIEW_DESC view = {.Format = RGBA, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
    if (kind == ARRAY)
        view.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY, view.Texture2DArray.FirstArraySlice = 1,
        view.Texture2DArray.ArraySize = 2;
    if (kind == BUFFER)
        view = (D3D12_UNORDERED_ACCESS_VIEW_DESC){.Format = DXGI_FORMAT_R32_UINT,
            .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer = {.NumElements = 64}};
    ID3D12Device_CreateUnorderedAccessView(dev, it, NULL, &view, host(seen));
    ID3D12Device_CreateUnorderedAccessView(dev, it, NULL, &view, host(hidden));
}

static void views(ID3D12Resource *it, int kind) {
    const D3D12_RENDER_TARGET_VIEW_DESC slice = {.Format = RGBA, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
        .Texture2DArray = {.FirstArraySlice = 2, .ArraySize = 1}};
    if (kind == ARRAY)
        ID3D12Device_CreateRenderTargetView(dev, it, &slice, host(rtv));
    if (kind == DEEP)
        ID3D12Device_CreateDepthStencilView(dev, it, NULL, host(dsv));
    if (kind == BUFFER || kind == IMAGE || kind == ARRAY)
        unordered(it, kind);
}

static void name(int way, ID3D12Resource *it) {
    const D3D12_CPU_DESCRIPTOR_HANDLE color = host(rtv), depth = host(dsv);
    const D3D12_GPU_VIRTUAL_ADDRESS at = kinds[way] == BUFFER ? ID3D12Resource_GetGPUVirtualAddress(it) : 0;
    const UINT ones[4] = {1, 1, 1, 1};
    const float zero[4] = {0};
    const D3D12_GPU_DESCRIPTOR_HANDLE shown = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(seen);
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_ALIASING};
    const D3D12_TEXTURE_COPY_LOCATION own = {.pResource = it, .SubresourceIndex = way == TEXELS_TO ? 2 : 0},
        its = {.pResource = still[IMAGE]};
    const D3D12_VERTEX_BUFFER_VIEW vertices = {at + 256, 1024, 32};
    const D3D12_INDEX_BUFFER_VIEW indices = {at + 256, 1024, DXGI_FORMAT_R16_UINT};
    const D3D12_RECT part = {1, 2, 3, 4};
    switch (way) {
    case TARGET_SLICE: ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &color, FALSE, NULL); break;
    case CLEAR_SLICE: ID3D12GraphicsCommandList_ClearRenderTargetView(list, color, zero, 0, NULL); break;
    case DEPTH: ID3D12GraphicsCommandList_OMSetRenderTargets(list, 0, NULL, FALSE, &depth); break;
    case CLEAR_DEPTH:
        ID3D12GraphicsCommandList_ClearDepthStencilView(list, depth, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
        break;
    case TRANSITION:
        transition(list, it, TARGET, UAV);
        transition(list, it, UAV, TARGET);
        break;
    case ALIAS_FROM:
    case ALIAS_TO:
        *(way == ALIAS_FROM ? &barrier.Aliasing.pResourceBefore : &barrier.Aliasing.pResourceAfter) = it;
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
        break;
    case COPY_FROM: ID3D12GraphicsCommandList_CopyResource(list, still[BUFFER], it); break;
    case COPY_TO: ID3D12GraphicsCommandList_CopyResource(list, it, still[BUFFER]); break;
    case BYTES_FROM: ID3D12GraphicsCommandList_CopyBufferRegion(list, still[BUFFER], 0, it, 16, 32); break;
    case BYTES_TO: ID3D12GraphicsCommandList_CopyBufferRegion(list, it, 0, still[BUFFER], 16, 32); break;
    case TEXELS_FROM: ID3D12GraphicsCommandList_CopyTextureRegion(list, &its, 0, 0, 0, &own, NULL); break;
    case TEXELS_TO: ID3D12GraphicsCommandList_CopyTextureRegion(list, &own, 0, 0, 0, &its, NULL); break;
    case RESOLVE_FROM: ID3D12GraphicsCommandList_ResolveSubresource(list, still[IMAGE], 0, it, 0, RGBA); break;
    case RESOLVE_TO: ID3D12GraphicsCommandList_ResolveSubresource(list, it, 2, still[SAMPLES], 0, RGBA); break;
    case REGION_FROM:
    case REGION_TO:
        ID3D12GraphicsCommandList1_ResolveSubresourceRegion(list1, way == REGION_TO ? it : still[IMAGE], 0, 5, 6,
            way == REGION_TO ? still[SAMPLES] : it, 0, (D3D12_RECT *)&part, RGBA, D3D12_RESOLVE_MODE_AVERAGE);
        break;
    case CLEAR_IMAGE: ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(list, shown, host(hidden), it, zero, 1, &part); break;
    case CLEAR_SLICES:
    case CLEAR_BUFFER: ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(list, shown, host(hidden), it, ones, 0, NULL); break;
    case DISCARD: ID3D12GraphicsCommandList_DiscardResource(list, it, NULL); break;
    case VERTICES: ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices); break;
    case INDICES: ID3D12GraphicsCommandList_IASetIndexBuffer(list, &indices); break;
    case CONSTANTS: ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, 0, at + 256); break;
    case READS: ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(list, 1, at + 16); break;
    case WRITES: ID3D12GraphicsCommandList_SetGraphicsRootUnorderedAccessView(list, 2, at); break;
    case KERNEL_CONSTANTS: ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 0, at); break;
    case KERNEL_READS: ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 1, at + BYTES - 16); break;
    case KERNEL_WRITES: ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(list, 2, at + 16); break;
    case ARGUMENTS: ID3D12GraphicsCommandList_ExecuteIndirect(list, draws, 1, it, 16, NULL, 0); break;
    case COUNT: ID3D12GraphicsCommandList_ExecuteIndirect(list, draws, 1, still[BUFFER], 0, it, 16); break;
    default:
        ID3D12GraphicsCommandList_EndQuery(list, stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
        ID3D12GraphicsCommandList_ResolveQueryData(list, stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0, 1, it, 8);
    }
}

static int setup(void) {
    const D3D12_ROOT_PARAMETER params[] = {{.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV}, {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV}};
    const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 3, .pParameters = params, .Flags = root_desc.Flags};
    const D3D12_INDIRECT_ARGUMENT_DESC draw = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
    const D3D12_COMMAND_SIGNATURE_DESC arguments = {16, 1, &draw, 0};
    const D3D12_QUERY_HEAP_DESC times = {D3D12_QUERY_HEAP_TYPE_TIMESTAMP, 1, 0};
    const D3D12_HEAP_DESC block = {BYTES, {.Type = D3D12_HEAP_TYPE_DEFAULT}, 0, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3DBlob *blob;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 1;
    desc.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandSignature(dev, &arguments, NULL, &IID_ID3D12CommandSignature, (void **)&draws)) ||
        FAILED(ID3D12Device_CreateQueryHeap(dev, &times, &IID_ID3D12QueryHeap, (void **)&stamps)) ||
        FAILED(ID3D12Device_CreateHeap(dev, &block, &IID_ID3D12Heap, (void **)&memory)))
        return 2;
    if (FAILED(descriptors(&rtv, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0)) ||
        FAILED(descriptors(&dsv, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0)) ||
        FAILED(descriptors(&seen, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1)) ||
        FAILED(descriptors(&hidden, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 0)))
        return 3;
    for (int kind = 0; kind < THINGS; ++kind)
        if (kind != PLACED && FAILED(make(&still[kind], kind)))
            return 4;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12GraphicsCommandList_QueryInterface(list, &IID_ID3D12GraphicsCommandList1, (void **)&list1)) ||
        FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 5;
    return 0;
}

uint64_t entry(void) {
    const int cause = setup();
    if (cause)
        return cause;
    for (UINT round = 0; round < ROUNDS; ++round) {
        const UINT way = round % WAYS, form = round / WAYS % FORMS, kind = kinds[way];
        const int open = form & 1, times = form & 2 ? 3 : 20;
        ID3D12Resource *it;
        // The device takes the last list, so that this one begins with nothing before it.
        if (!other() || FAILED(make(&it, kind)))
            return 0xe0000000 | round;
        views(it, kind);
        if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
            FAILED(ID3D12GraphicsCommandList_Reset(list, pool, pipeline)))
            return 0xe1000000 | round;
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &seen);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        if (way == ARGUMENTS || way == COUNT) {
            const D3D12_RENDER_TARGET_VIEW_DESC first = {.Format = RGBA, .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
            const D3D12_CPU_DESCRIPTOR_HANDLE at = host(rtv);
            ID3D12Device_CreateRenderTargetView(dev, still[IMAGE], &first, at);
            ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &at, FALSE, NULL);
        }
        for (int i = 0; i < times; ++i)
            name(way, it);
        if (!open && FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 0xe2000000 | round;
        if (ID3D12Resource_Release(it))
            return 0xe3000000 | round;
        if (!other() || (open && FAILED(ID3D12GraphicsCommandList_Close(list))))
            return 0xe4000000 | round;
    }
    return 0xe2ded012;
}
