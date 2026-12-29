#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#define INITGUID
#include <d3d12.h>
#include <stdint.h>

// Questions that a game asks before it draws: levels, formats, sizes, clocks,
// and what a serialized root signature contains.
#define CHECK(code, condition) if (!(condition)) return code

static ID3D12Device *dev;

static HRESULT ask(D3D12_FEATURE feature, void *data, UINT size) {
    return ID3D12Device_CheckFeatureSupport(dev, feature, data, size);
}

static uint64_t signatures(void) {
    D3D12_DESCRIPTOR_RANGE range = {.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_UAV, .NumDescriptors = 4,
        .BaseShaderRegister = 7, .RegisterSpace = 2, .OffsetInDescriptorsFromTableStart = 9};
    D3D12_ROOT_PARAMETER params[2] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {3, 1},
         .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL}};
    D3D12_STATIC_SAMPLER_DESC sampler = {.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        .AddressU = D3D12_TEXTURE_ADDRESS_MODE_WRAP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        .AddressW = D3D12_TEXTURE_ADDRESS_MODE_WRAP, .ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS,
        .MaxLOD = 12, .ShaderRegister = 5};
    D3D12_ROOT_SIGNATURE_DESC desc = {2, params, 1, &sampler, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    ID3DBlob *blob = (ID3DBlob *)1;
    CHECK(20, D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1_1, &blob, NULL) == E_INVALIDARG &&
              blob == (ID3DBlob *)1);
    CHECK(21, SUCCEEDED(D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)));
    void *data = ID3D10Blob_GetBufferPointer(blob);
    SIZE_T size = ID3D10Blob_GetBufferSize(blob);

    ID3D12RootSignatureDeserializer *plain;
    CHECK(22, D3D12CreateRootSignatureDeserializer(data, size, &IID_ID3D12VersionedRootSignatureDeserializer,
                                                   (void **)&plain) == E_NOINTERFACE && !plain);
    CHECK(23, SUCCEEDED(D3D12CreateRootSignatureDeserializer(data, size, &IID_ID3D12RootSignatureDeserializer,
                                                             (void **)&plain)));
    const D3D12_ROOT_SIGNATURE_DESC *old = ID3D12RootSignatureDeserializer_GetRootSignatureDesc(plain);
    CHECK(24, old->NumParameters == 2 && old->NumStaticSamplers == 1 && old->Flags == desc.Flags);
    const D3D12_DESCRIPTOR_RANGE *ranges = old->pParameters[0].DescriptorTable.pDescriptorRanges;
    CHECK(25, ranges->NumDescriptors == 4 && ranges->BaseShaderRegister == 7 && ranges->RegisterSpace == 2 &&
              ranges->OffsetInDescriptorsFromTableStart == 9);
    CHECK(26, old->pParameters[1].ShaderVisibility == D3D12_SHADER_VISIBILITY_PIXEL &&
              old->pParameters[1].Descriptor.ShaderRegister == 3 && old->pStaticSamplers->ShaderRegister == 5 &&
              old->pStaticSamplers->MaxLOD == 12);
    CHECK(27, !ID3D12RootSignatureDeserializer_Release(plain));

    ID3D12VersionedRootSignatureDeserializer *both;
    CHECK(28, SUCCEEDED(D3D12CreateVersionedRootSignatureDeserializer(data, size,
                  &IID_ID3D12VersionedRootSignatureDeserializer, (void **)&both)));
    const D3D12_VERSIONED_ROOT_SIGNATURE_DESC *now;
    CHECK(29, SUCCEEDED(ID3D12VersionedRootSignatureDeserializer_GetRootSignatureDescAtVersion(both,
                  D3D_ROOT_SIGNATURE_VERSION_1_1, &now)) && now->Version == D3D_ROOT_SIGNATURE_VERSION_1_1);
    // Version 1.0 promises nothing about when the data changes.
    const D3D12_DESCRIPTOR_RANGE1 *converted = now->Desc_1_1.pParameters[0].DescriptorTable.pDescriptorRanges;
    CHECK(30, converted->Flags == (D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE |
                                   D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE) &&
              converted->OffsetInDescriptorsFromTableStart == 9);
    CHECK(31, now->Desc_1_1.pParameters[1].Descriptor.Flags == D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE);
    CHECK(32, ID3D12VersionedRootSignatureDeserializer_GetUnconvertedRootSignatureDesc(both)->Version ==
              D3D_ROOT_SIGNATURE_VERSION_1_0);
    CHECK(33, !ID3D12VersionedRootSignatureDeserializer_Release(both));
    ID3D10Blob_Release(blob);
    return 0;
}

uint64_t entry(void) {
    CHECK(1, D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, NULL, NULL) == S_FALSE);
    CHECK(2, D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_10_0, &IID_ID3D12Device, (void **)&dev) == E_INVALIDARG);
    CHECK(3, SUCCEEDED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)));

    const D3D_FEATURE_LEVEL old[] = {D3D_FEATURE_LEVEL_9_1, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
    D3D12_FEATURE_DATA_FEATURE_LEVELS levels = {3, old, 0};
    CHECK(4, SUCCEEDED(ask(D3D12_FEATURE_FEATURE_LEVELS, &levels, sizeof levels)) &&
             levels.MaxSupportedFeatureLevel == D3D_FEATURE_LEVEL_10_1);
    D3D12_FEATURE_DATA_FORMAT_SUPPORT format = {0};
    CHECK(5, SUCCEEDED(ask(D3D12_FEATURE_FORMAT_SUPPORT, &format, sizeof format)) &&
             format.Support1 == D3D12_FORMAT_SUPPORT1_BUFFER);
    format.Format = (DXGI_FORMAT)190;
    CHECK(6, ask(D3D12_FEATURE_FORMAT_SUPPORT, &format, sizeof format) == E_FAIL && !format.Support1);
    D3D12_FEATURE_DATA_FORMAT_INFO info = {DXGI_FORMAT_UNKNOWN, 0};
    CHECK(7, SUCCEEDED(ask(D3D12_FEATURE_FORMAT_INFO, &info, sizeof info)) && info.PlaneCount == 1);
    D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS quality = {DXGI_FORMAT_R8G8B8A8_UNORM, 3, 0, 9};
    CHECK(8, SUCCEEDED(ask(D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS, &quality, sizeof quality)) &&
             !quality.NumQualityLevels);
    quality.SampleCount = 1;
    CHECK(9, SUCCEEDED(ask(D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS, &quality, sizeof quality)) &&
             quality.NumQualityLevels == 1);

    D3D12_RESOURCE_ALLOCATION_INFO none = ID3D12Device_GetResourceAllocationInfo(dev, 0, 0, NULL);
    CHECK(10, !none.SizeInBytes && none.Alignment == 1);
    const D3D12_RESOURCE_DESC target = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 100, .Height = 60,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {4, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT place;
    UINT64 total;
    ID3D12Device_GetCopyableFootprints(dev, &target, 0, 1, 0, &place, NULL, NULL, &total);
    CHECK(11, place.Footprint.RowPitch == 512 && place.Footprint.Height == 60 && total == 59 * 512 + 400);

    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandQueue *queue;
    CHECK(12, SUCCEEDED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) &&
              ID3D12CommandQueue_GetDesc(queue).NodeMask == 1);
    // Both clocks move at the rates that the program reads.
    UINT64 gpu[2], cpu[2], gpu_rate;
    LARGE_INTEGER cpu_rate;
    CHECK(13, SUCCEEDED(ID3D12CommandQueue_GetClockCalibration(queue, &gpu[0], &cpu[0])));
    Sleep(50);
    CHECK(14, SUCCEEDED(ID3D12CommandQueue_GetClockCalibration(queue, &gpu[1], &cpu[1])) &&
              SUCCEEDED(ID3D12CommandQueue_GetTimestampFrequency(queue, &gpu_rate)) &&
              QueryPerformanceFrequency(&cpu_rate));
    const UINT64 gpu_us = (gpu[1] - gpu[0]) * 1000000 / gpu_rate;
    const UINT64 cpu_us = (cpu[1] - cpu[0]) * 1000000 / cpu_rate.QuadPart;
    CHECK(15, cpu_us >= 49000 && gpu_us + 5000 > cpu_us && gpu_us < cpu_us + 5000);

    uint64_t failed = signatures();
    return failed ? failed : 0x51201004;
}
