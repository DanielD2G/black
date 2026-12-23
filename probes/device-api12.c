#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_6.h>
#include <stdint.h>

static const GUID debug_name = {0x4cca5fd8, 0x921f, 0x42c8, {0x85,0x66,0x70,0xca,0xf2,0xa9,0xb7,0x41}};
static BYTE archive[512];

static HRESULT create_from_library(ID3D12Device *base, const D3D12_COMPUTE_PIPELINE_STATE_DESC *desc,
                                   REFIID id, void **out) {
    ID3D12Device10 *device;
    ID3D12PipelineLibrary1 *lib;
    ID3D12PipelineState *state = NULL, *copy = NULL;
    ID3DBlob *blob;
    if (ID3D12Device_QueryInterface(base, &IID_ID3D12Device10, (void **)&device) ||
        ID3D12Device10_SetName(device, L"test"))
        return E_FAIL;
    UINT n = 0;
    WCHAR name[5];
    if (ID3D12Device10_GetPrivateData(device, &debug_name, &n, NULL) || n != sizeof(name) ||
        ID3D12Device10_GetPrivateData(device, &debug_name, &n, name) ||
        name[0] != 't' || name[3] != 't' || name[4] || ID3D12Device10_SetName(device, NULL) ||
        ID3D12Device10_GetPrivateData(device, &debug_name, &n, name) != DXGI_ERROR_NOT_FOUND || n)
        return E_FAIL;
    D3D12_FEATURE_DATA_D3D12_OPTIONS5 opt5 = {0};
    D3D12_FEATURE_DATA_D3D12_OPTIONS6 opt6 = {0};
    D3D12_FEATURE_DATA_D3D12_OPTIONS7 opt7 = {0};
    if (ID3D12Device10_CheckFeatureSupport(device,D3D12_FEATURE_D3D12_OPTIONS5,&opt5,sizeof(opt5)) ||
        ID3D12Device10_CheckFeatureSupport(device,D3D12_FEATURE_D3D12_OPTIONS6,&opt6,sizeof(opt6)) ||
        ID3D12Device10_CheckFeatureSupport(device,D3D12_FEATURE_D3D12_OPTIONS7,&opt7,sizeof(opt7)) ||
        opt5.RaytracingTier || opt6.VariableShadingRateTier || opt7.MeshShaderTier)
        return E_FAIL;
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC1 resources[2] = {
        {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 1024, .Height = 1, .DepthOrArraySize = 1,
         .MipLevels = 1, .SampleDesc.Count = 1, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR}};
    resources[1] = resources[0];
    resources[1].Width = 65537;
    D3D12_RESOURCE_ALLOCATION_INFO1 allocations[2];
    D3D12_RESOURCE_ALLOCATION_INFO total = ID3D12Device10_GetResourceAllocationInfo2(device,0,2,resources,allocations);
    ID3D12Resource2 *buffer;
    if (total.SizeInBytes != 3*65536 || allocations[1].Offset != 65536 ||
        ID3D12Device10_CreateCommittedResource3(device,&props,0,resources,D3D12_BARRIER_LAYOUT_UNDEFINED,
                                                NULL,NULL,0,NULL,&IID_ID3D12Resource2,(void **)&buffer))
        return E_FAIL;
    D3D12_RESOURCE_DESC1 back = ID3D12Resource2_GetDesc1(buffer);
    if (back.Width != 1024 || back.SamplerFeedbackMipRegion.Width ||
        ID3D12Resource2_SetPrivateDataInterface(buffer,&debug_name,(IUnknown *)device) ||
        ID3D12Resource2_Release(buffer))
        return E_FAIL;

    struct {
        UINT root_type, pad;
        ID3D12RootSignature *root;
        UINT shader_type, pad2;
        D3D12_SHADER_BYTECODE shader;
    } data = {0,0,desc->pRootSignature,D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CS,0,desc->CS};
    D3D12_PIPELINE_STATE_STREAM_DESC stream = {sizeof(data), &data};
    if (ID3D12Device10_CreatePipelineState(device,&stream,id,(void **)&state) ||
        ID3D12PipelineState_GetCachedBlob(state,&blob))
        return E_FAIL;
    D3D12_COMPUTE_PIPELINE_STATE_DESC cached = *desc;
    cached.CachedPSO.pCachedBlob = ID3D10Blob_GetBufferPointer(blob);
    cached.CachedPSO.CachedBlobSizeInBytes = ID3D10Blob_GetBufferSize(blob);
    if (!cached.CachedPSO.CachedBlobSizeInBytes ||
        ID3D12Device_CreateComputePipelineState(base,&cached,id,(void **)&copy))
        return E_FAIL;
    ID3D10Blob_Release(blob);
    ID3D12PipelineState_Release(copy);
    if (ID3D12Device10_CreatePipelineLibrary(device,NULL,0,&IID_ID3D12PipelineLibrary1,(void **)&lib) ||
        ID3D12PipelineLibrary1_StorePipeline(lib,L"test",state) ||
        ID3D12PipelineLibrary1_StorePipeline(lib,L"test",state)!=E_INVALIDARG)
        return E_FAIL;
    ID3D12PipelineState_Release(state);
    if (ID3D12PipelineLibrary1_LoadComputePipeline(lib,L"test",desc,id,(void **)&copy))
        return E_FAIL;
    ID3D12PipelineState_Release(copy);
    SIZE_T len = ID3D12PipelineLibrary1_GetSerializedSize(lib);
    if (!len || len > sizeof(archive) || ID3D12PipelineLibrary1_Serialize(lib,archive,len))
        return E_FAIL;
    ID3D12PipelineLibrary1_Release(lib);
    if (ID3D12Device10_CreatePipelineLibrary(device,archive,len,&IID_ID3D12PipelineLibrary1,(void **)&lib) ||
        ID3D12PipelineLibrary1_LoadPipeline(lib,L"test",&stream,id,out))
        return E_FAIL;
    ID3D12PipelineLibrary1_Release(lib);
    ID3D12Device10_Release(device);
    return S_OK;
}

// Run the existing readback and pixel checks using only the reloaded PSO.
#define ID3D12Device_CreateComputePipelineState create_from_library
#include "compute12.c"
