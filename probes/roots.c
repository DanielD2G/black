#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(D3D12_ROOT_SIGNATURE_DESC) == 40 && sizeof(D3D12_ROOT_PARAMETER1) == 32 &&
                   offsetof(D3D12_ROOT_PARAMETER, ShaderVisibility) == 24 &&
                   sizeof(D3D12_STATIC_SAMPLER_DESC) == 52,
               "D3D12 root ABI");
_Static_assert(offsetof(ID3D12DeviceVtbl, CreateRootSignature) == 16 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, SetGraphicsRootSignature) == 30 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, SetComputeRootDescriptorTable) == 31 * 8,
               "D3D12 root slots");

static const D3D12_DESCRIPTOR_RANGE old_range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 2, 4,
                                                 D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND};
static const D3D12_ROOT_PARAMETER old_params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {1, &old_range},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {3, 1, 2}}};
static const D3D12_ROOT_SIGNATURE_DESC old_desc = {
    2, old_params, 0, NULL, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};

static D3D12_DESCRIPTOR_RANGE1 ranges[] = {
    {D3D12_DESCRIPTOR_RANGE_TYPE_CBV, 1, 0, 0,
     D3D12_DESCRIPTOR_RANGE_FLAG_DATA_STATIC_WHILE_SET_AT_EXECUTE,
     D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND},
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 2, 4, D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE,
     D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND},
    {D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, 1, 0, 3, D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE,
     0}};
static D3D12_ROOT_PARAMETER1 params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {2, ranges},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {1, &ranges[2]},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {3, 0, 4}},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV,
     .Descriptor = {4, 0, D3D12_ROOT_DESCRIPTOR_FLAG_DATA_STATIC},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX}};
static const D3D12_STATIC_SAMPLER_DESC fixed_sampler = {.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR,
                                                        .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                                                        .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                                                        .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                                                        .MaxAnisotropy = 1,
                                                        .ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS,
                                                        .MaxLOD = D3D12_FLOAT32_MAX,
                                                        .ShaderRegister = 5,
                                                        .RegisterSpace = 1,
                                                        .ShaderVisibility =
                                                            D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_VERSIONED_ROOT_SIGNATURE_DESC versioned = {
    .Version = D3D_ROOT_SIGNATURE_VERSION_1_1,
    .Desc_1_1 = {4, params, 1, &fixed_sampler,
                 D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT}};
static const D3D12_SAMPLER_DESC point = {.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT,
                                         .AddressU = D3D12_TEXTURE_ADDRESS_MODE_WRAP,
                                         .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                                         .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                                         .MaxAnisotropy = 1,
                                         .ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS,
                                         .MaxLOD = D3D12_FLOAT32_MAX};
static const D3D12_RESOURCE_DESC texture_desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                                                 .Width = 4,
                                                 .Height = 4,
                                                 .DepthOrArraySize = 1,
                                                 .MipLevels = 1,
                                                 .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
                                                 .SampleDesc = {1, 0}};
static const D3D12_RESOURCE_DESC buffer_desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
                                                .Width = 1536,
                                                .Height = 1,
                                                .DepthOrArraySize = 1,
                                                .MipLevels = 1,
                                                .SampleDesc = {1, 0},
                                                .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
static const D3D12_HEAP_PROPERTIES local = {
    .Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES host = {
    .Type = D3D12_HEAP_TYPE_UPLOAD, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_COMMAND_QUEUE_DESC queue_desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const UINT values[] = {17, 9, 45, 31};

static int verify(ID3DBlob *blob, int modern) {
    const UINT *w = ID3D10Blob_GetBufferPointer(blob);
    SIZE_T n = ID3D10Blob_GetBufferSize(blob);
    if (n != (modern ? 280 : 132) || w[0] != 0x43425844 || w[5] != 1 || w[6] != n || w[7] != 1 ||
        w[8] != 36 || w[9] != 0x30535452 || w[10] != n - 44)
        return 0;
    const UINT *r = w + 11;
    if (modern)
        return w[1] == 0x52af9759 && w[2] == 0xfab5f9df && w[3] == 0x429d2e9a && w[4] == 0x2a0dfb69 &&
               r[0] == 2 && r[1] == 4 && r[2] == 24 && r[3] == 1 && r[4] == 184 && r[8] == 72 &&
               r[11] == 128 && r[18] == 2 && r[19] == 80 && r[20] == 2 && r[24] == 4 &&
               r[25] == UINT32_MAX && r[29] == 4 && r[30] == 1 && r[32] == 1 && r[33] == 136 &&
               r[34] == 3 && r[37] == 3 && r[42] == 4 && r[45] == 8 &&
               r[46] == D3D12_FILTER_MIN_MAG_MIP_LINEAR && r[56] == 5;
    return w[1] == 0xc676d23a && w[2] == 0xaa1fe2bf && w[3] == 0x1ad13361 && w[4] == 0x5c22f3a1 &&
           r[0] == 1 && r[1] == 2 && r[2] == 24 && r[8] == 48 && r[11] == 76 && r[13] == 56 &&
           r[16] == 2 && r[17] == 4 && r[18] == UINT32_MAX && r[21] == 2;
}
static int reject(void) {
    ID3DBlob *bytes = (ID3DBlob *)(uintptr_t)1, *error = NULL;
    HRESULT hr = D3D12SerializeVersionedRootSignature(&versioned, &bytes, &error);
    if (SUCCEEDED(hr) || bytes || !error || ID3D10Blob_GetBufferSize(error) < 2)
        return 0;
    const char *text = ID3D10Blob_GetBufferPointer(error);
    int okay = text[0] != 0 && text[ID3D10Blob_GetBufferSize(error) - 1] == 0;
    ID3D10Blob_Release(error);
    return okay;
}

uint64_t entry(void) {
    ID3DBlob *old, *blob, *error = NULL, *again;
    if (FAILED(D3D12SerializeRootSignature(&old_desc, D3D_ROOT_SIGNATURE_VERSION_1, &old, &error)) ||
        error || !verify(old, 0))
        return 1;
    if (FAILED(D3D12SerializeVersionedRootSignature(&versioned, &blob, &error)) || error ||
        !verify(blob, 1))
        return 2;
    if (FAILED(ID3D10Blob_QueryInterface(blob, &IID_ID3D10Blob, (void **)&again)) || again != blob ||
        ID3D10Blob_Release(again) != 1)
        return 3;
    params[2].Constants.Num32BitValues = 65;
    if (!reject())
        return 4;
    params[2].Constants.Num32BitValues = 4;
    params[2].Constants.ShaderRegister = 4;
    if (!reject())
        return 5;
    params[2].Constants.ShaderRegister = 3;
    ranges[1].RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER;
    if (!reject())
        return 6;
    ranges[1].RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
    ranges[0].Flags =
        D3D12_DESCRIPTOR_RANGE_FLAG_DATA_STATIC | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE;
    if (!reject())
        return 7;
    ranges[0].Flags = D3D12_DESCRIPTOR_RANGE_FLAG_DATA_STATIC_WHILE_SET_AT_EXECUTE;
    ID3D12Device *dev, *parent;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 8;
    ID3D12RootSignature *root, *legacy, *bad = NULL;
    BYTE *data = ID3D10Blob_GetBufferPointer(blob);
    SIZE_T size = ID3D10Blob_GetBufferSize(blob);
    data[4] ^= 1;
    if (SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, data, size, &IID_ID3D12RootSignature,
                                                   (void **)&bad)) ||
        bad)
        return 9;
    data[4] ^= 1;
    if (SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, data, size - 1, &IID_ID3D12RootSignature,
                                                   (void **)&bad)) ||
        bad)
        return 10;
    if (FAILED(ID3D12Device_CreateRootSignature(dev, 0, data, size, &IID_ID3D12RootSignature,
                                                (void **)&root)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(old),
                                                ID3D10Blob_GetBufferSize(old), &IID_ID3D12RootSignature,
                                                (void **)&legacy)))
        return 11;
    ID3D10Blob_Release(old);
    ID3D10Blob_Release(blob);
    if (FAILED(ID3D12RootSignature_GetDevice(root, &IID_ID3D12Device, (void **)&parent)) ||
        parent != dev)
        return 12;
    ID3D12Device_Release(parent);
    if (ID3D12RootSignature_QueryInterface(root, &IID_ID3D12Device, (void **)&parent) !=
            E_NOINTERFACE ||
        parent)
        return 13;
    ID3D12CommandAllocator *alloc;
    ID3D12GraphicsCommandList *list;
    ID3D12CommandQueue *queue;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &queue_desc, &IID_ID3D12CommandQueue,
                                               (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   &IID_ID3D12CommandAllocator, (void **)&alloc)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 14;
    ID3D12Resource *upload, *texture, *readback;
    ID3D12Fence *fence;
    const D3D12_HEAP_PROPERTIES cpu_heap = {
        .Type = D3D12_HEAP_TYPE_READBACK, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    if (FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence,
                                        (void **)&fence)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu_heap, 0, &buffer_desc,
                                                    D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&readback)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer_desc,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &texture_desc,
                                                    D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&texture)))
        return 15;
    UINT *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&mapped)))
        return 16;
    for (UINT i = 0; i < 384; ++i)
        mapped[i] = 0xff135724u + i;
    ID3D12Resource_Unmap(upload, 0, NULL);
    UINT64 address = ID3D12Resource_GetGPUVirtualAddress(upload);
    if (!address || (address & 255))
        return 17;
    ID3D12DescriptorHeap *depth;
    D3D12_DESCRIPTOR_HEAP_DESC depth_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 128};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &depth_desc, &IID_ID3D12DescriptorHeap,
                                                  (void **)&depth)) ||
        !ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depth).ptr ||
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(depth).ptr ||
        !ID3D12Device_GetDescriptorHandleIncrementSize(dev, depth_desc.Type))
        return 51;
    ID3D12DescriptorHeap_Release(depth);
    depth_desc.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if (ID3D12Device_CreateDescriptorHeap(dev, &depth_desc, &IID_ID3D12DescriptorHeap,
                                          (void **)&depth) != E_INVALIDARG || depth)
        return 52;
    ID3D12DescriptorHeap *heaps[3];
    for (int i = 0; i < 3; ++i) {
        D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = i == 1 ? D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER
                                                          : D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                                           .NumDescriptors = 4,
                                           .Flags = i == 2 ? D3D12_DESCRIPTOR_HEAP_FLAG_NONE
                                                           : D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
        if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap,
                                                     (void **)&heaps[i])))
            return 18;
        D3D12_DESCRIPTOR_HEAP_DESC got = ID3D12DescriptorHeap_GetDesc(heaps[i]);
        if (desc.Type != got.Type || desc.NumDescriptors != got.NumDescriptors ||
            desc.Flags != got.Flags)
            return 19;
    }
    UINT stride =
        ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CPU_DESCRIPTOR_HANDLE cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[2]);
    D3D12_CPU_DESCRIPTOR_HANDLE src = cpu,
                                dst = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[0]);
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[0]);
    D3D12_GPU_DESCRIPTOR_HANDLE sampler =
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[1]);
    if (!stride || !cpu.ptr || !gpu.ptr || !sampler.ptr ||
        ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[2]).ptr)
        return 20;
    _Static_assert(sizeof(D3D12_UNORDERED_ACCESS_VIEW_DESC) == 40 &&
                   offsetof(D3D12_UNORDERED_ACCESS_VIEW_DESC, Buffer.CounterOffsetInBytes) == 24 &&
                   offsetof(D3D12_UNORDERED_ACCESS_VIEW_DESC, Buffer.Flags) == 32, "D3D12 buffer UAV ABI");
    D3D12_RESOURCE_DESC writable = buffer_desc;
    writable.Width = 8192;
    writable.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    ID3D12Resource *uav_buffer, *counter;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &writable, D3D12_RESOURCE_STATE_COMMON,
                                                   NULL, &IID_ID3D12Resource, (void **)&uav_buffer)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &writable, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                                   NULL, &IID_ID3D12Resource, (void **)&counter)))
        return 53;
    D3D12_UNORDERED_ACCESS_VIEW_DESC raw = {
        .Format = DXGI_FORMAT_R32_TYPELESS, .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
        .Buffer = {.FirstElement = 4, .NumElements = 2044, .Flags = D3D12_BUFFER_UAV_FLAG_RAW}};
    D3D12_UNORDERED_ACCESS_VIEW_DESC structured = {
        .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
        .Buffer = {.FirstElement = 2, .NumElements = 3, .StructureByteStride = 96,
                   .CounterOffsetInBytes = D3D12_UAV_COUNTER_PLACEMENT_ALIGNMENT}};
    ID3D12Device_CreateUnorderedAccessView(dev, uav_buffer, NULL, &raw, cpu);
    D3D12_CPU_DESCRIPTOR_HANDLE next = {cpu.ptr + stride};
    ID3D12Device_CreateUnorderedAccessView(dev, uav_buffer, counter, &structured, next);
    ID3D12Device_CopyDescriptorsSimple(dev, 2, dst, src, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    if (ID3D12Resource_Release(counter) || ID3D12Resource_Release(uav_buffer))
        return 54;
    D3D12_CONSTANT_BUFFER_VIEW_DESC cbv = {address, 256};
    ID3D12Device_CreateConstantBufferView(dev, &cbv, cpu);
    cpu.ptr += stride;
    ID3D12Device_CreateShaderResourceView(dev, texture, NULL, cpu);
    D3D12_CPU_DESCRIPTOR_HANDLE empty = {cpu.ptr + stride};
    D3D12_SHADER_RESOURCE_VIEW_DESC null_srv = {.Format = DXGI_FORMAT_R32_FLOAT,
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBE,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .TextureCube.MipLevels = 1};
    ID3D12Device_CreateShaderResourceView(dev, NULL, &null_srv, empty);
    empty.ptr += stride;
    D3D12_UNORDERED_ACCESS_VIEW_DESC null_uav = {.Format = DXGI_FORMAT_R32_UINT,
        .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer.NumElements = 1};
    ID3D12Device_CreateUnorderedAccessView(dev, NULL, NULL, &null_uav, empty);
    dst.ptr += stride;
    ID3D12Device_CopyDescriptorsSimple(dev, 2, dst, src, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12Device_CreateSampler(dev, &point,
                               ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[1]));
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, legacy);
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, 123, 1);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
#ifdef BLACK_INVALID_TABLE
    gpu.ptr += stride * 3;
#else
    gpu.ptr += stride;
#endif
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, gpu);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 1, sampler);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 2, 4, values, 0);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstant(list, 2, 55, 1);
    ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, 3, address + 256);
    D3D12_TEXTURE_COPY_LOCATION dst_copy = {.pResource = texture,
                                            .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION src_copy = {
        .pResource = upload,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {512, {DXGI_FORMAT_R8G8B8A8_UNORM, 4, 4, 1, 256}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst_copy, 0, 0, 0, &src_copy, NULL);
    D3D12_RESOURCE_BARRIER transition = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {texture, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_COPY_DEST,
                       D3D12_RESOURCE_STATE_COPY_SOURCE}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &transition);
    D3D12_TEXTURE_COPY_LOCATION output = src_copy;
    output.pResource = readback;
    output.PlacedFootprint.Offset = 0;
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &output, 0, 0, 0, &dst_copy, NULL);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 21;
    ID3D12CommandList *cmd = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&mapped)))
        return 22;
    for (int y = 0; y < 4; ++y)
        for (int x = 0; x < 4; ++x)
            if (mapped[y * 64 + x] != 0xff135724u + 128 + y * 64 + x)
                return 23;
    ID3D12Resource_Unmap(readback, 0, NULL);
    ID3D12Resource_Release(readback);
    ID3D12Fence_Release(fence);
    ID3D12DescriptorHeap_Release(heaps[2]);
    ID3D12DescriptorHeap_Release(heaps[1]);
    ID3D12DescriptorHeap_Release(heaps[0]);
    ID3D12Resource_Release(texture);
    ID3D12Resource_Release(upload);
    ID3D12RootSignature_Release(legacy);
    ID3D12RootSignature_Release(root);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(alloc);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return 0x52545330;
}
