#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif
#include "raw12.h"

enum { WIDTH = 64, HEIGHT = 64, PITCH = WIDTH * 4, BYTES = PITCH * HEIGHT };
#ifdef BLACK_STRUCTURED
static const UINT data[] = {
    0, 0, 0, 0, 0, 0x3f800000, 0, 0,
    2, 0, 0, 0, 0x3f800000, 0, 0, 0x3f800000,
    0, 0, 0, 0, 0, 0x3f800000, 0, 0x3f800000,
    4, 0, 0, 0, 0, 0, 0x3f800000, 0x3f800000,
    0x80000000, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0x3f800000, 0, 0x3f800000, 0x3f800000,
};
static const UINT offsets[] = {0, 1, 2, 3};
static const UINT expected[] = {0xffff0000, 0xff0000ff, 0, 0};
#elif defined(BLACK_RAW_HEAP)
static const UINT data[] = {
    99, 99, 99, 99, // Prefix outside the raw view.
#ifdef DISTINCT_VIEWS
    1, 2, 1, 2, 32770, 32770, 32770, 32770, 0, 0, 1, 1, 0, 1, 2, UINT_MAX,
#elif defined(BLACK_RAW_MILLION)
    999998, 999999, 999998, 999999, 99, 99, 99, 99, 0, 0, 1, 1,
#elif defined(BLACK_RAW_VERTEX)
    1, 2, 1, 2, 3, 3, 3, 3, 0, 0, 1, 1, 0, 1, 2, UINT_MAX,
#elif defined(BLACK_RAW_UINT)
    1, 2, 1, 2, 99, 99, 99, 99, 0, 0x3f000000, 0xbf000000, 0x3f800000,
#else
    1, 2, 1, 2, 99, 99, 99, 99, 0, 0, 1, 1,
#endif
#ifdef BLACK_RAW_LOD
    0xbf800000, 0x3f800000, 0x42c80000, 0, // LOD -1, 1, 100, 0. The SRV exposes only mips 0 and 1.
    0x3fa00000, 0x3fa00000, 0x3fa00000, 0x3fa00000,
#endif
};
enum { RAW_WORDS = sizeof(data) / sizeof(UINT) - 4 };
static const UINT offsets[] = {0, 4, 8, 12};
#ifdef BLACK_RAW_UINT
static const UINT base[][8] = {{10, 20, 30, 40, 11, 22, 33, 44}, {12, 24, 36, 48, 13, 26, 39, 52}};
static const UINT expected[] = {0x281e140a, 0x34271a0d, 0, 0};
#else
static const UINT base[] = {0xff0000ff, 0xffff0000, 0xff00ff00, 0xff00ffff};
#endif
#ifdef BLACK_RAW_LOD
static const UINT expected[] = {0xff0000ff, 0xffff00ff, 0xffffff00, 0xff00ffff};
#elif defined(BLACK_RAW_FOLD)
static const UINT expected[] = {0xff0000ff, 0xffff0000, 0xff66ff33, 0xffccff33};
#elif defined(BLACK_RAW_VERTEX)
static const UINT expected[] = {0x11ffff00, 0x7fffffff, 0x0000ff00, 0x00ffffff};
#elif !defined(BLACK_RAW_UINT)
#define expected base
#endif
#else
enum { RAW_WORDS = 13 };
static const float data[] = {
    0, 0, 1, 1, // Prefix outside the view.
    1, 0, 0, 1, 0, 1, 0, 1, 0, 0, 1, 1, 1,
    1, 1, 1, 1, // A descriptor ending at word 13 must hide this suffix.
};
#ifdef BLACK_VOID
static const UINT offsets[] = {0, 20, 44, 52};
static const UINT expected[] = {0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff};
#elif defined(BLACK_RAW_ROOT)
static const UINT offsets[] = {0, 20, 32, 36};
static const UINT expected[] = {0xff0000ff, 0x00ff00ff, 0xffff0000, 0xffffff00};
#else
static const UINT offsets[] = {0, 20, 44, 52};
static const UINT expected[] = {0xff0000ff, 0x00ff00ff, 0x0000ffff, 0};
#endif
#endif
#ifndef BLACK_RAW_ROOT
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
#endif
#ifdef BLACK_RAW_VERTEX
#define RAW_VISIBILITY D3D12_SHADER_VISIBILITY_ALL
#else
#define RAW_VISIBILITY D3D12_SHADER_VISIBILITY_PIXEL
#endif
static const D3D12_ROOT_PARAMETER parameters[] = {
#ifdef BLACK_RAW_ROOT
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {1, 1},
#else
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range},
#endif
     .ShaderVisibility = RAW_VISIBILITY},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 2},
     .ShaderVisibility = RAW_VISIBILITY},
};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    .NumParameters = 2, .pParameters = parameters,
#ifdef BLACK_RAW_HEAP
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
             D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED,
#endif
};
static D3D12_GRAPHICS_PIPELINE_STATE_DESC pipeline = {
#ifdef BLACK_RAW_VERTEX
    .VS = {raw_vertex, sizeof(raw_vertex)},
    .PS = {raw_varying, sizeof(raw_varying)},
#elif defined(BLACK_VOID)
    .VS = {raw_instance, sizeof(raw_instance)},
    .PS = {raw_void, sizeof(raw_void)},
#elif defined(BLACK_STRUCTURED)
    .VS = {raw_instance, sizeof(raw_instance)},
    .PS = {raw_struct, sizeof(raw_struct)},
#else
    .VS = {raw_vs, sizeof(raw_vs)},
#ifdef BLACK_RAW_UINT
    .PS = {raw_uint, sizeof(raw_uint)},
#elif defined(BLACK_RAW_LOD)
    .PS = {raw_lod, sizeof(raw_lod)},
#elif defined(BLACK_RAW_FOLD)
    .PS = {raw_fold, sizeof(raw_fold)},
#elif defined(BLACK_RAW_HEAP)
    .PS = {raw_heap, sizeof(raw_heap)},
#else
    .PS = {raw_ps, sizeof(raw_ps)},
#endif
#endif
    .BlendState.RenderTarget[0] = {
        .SrcBlend = D3D12_BLEND_ONE, .DestBlend = D3D12_BLEND_ZERO, .BlendOp = D3D12_BLEND_OP_ADD,
        .SrcBlendAlpha = D3D12_BLEND_ONE, .DestBlendAlpha = D3D12_BLEND_ZERO,
        .BlendOpAlpha = D3D12_BLEND_OP_ADD, .LogicOp = D3D12_LOGIC_OP_NOOP,
        .RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL},
    .SampleMask = UINT_MAX,
    .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE,
                        .DepthClipEnable = TRUE, .MultisampleEnable = TRUE},
    .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
    .NumRenderTargets = 1, .RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *target,
                       D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {target, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12Resource *target, *upload, *readback;
    ID3D12DescriptorHeap *rtvs;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC output = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &output, &IID_ID3D12DescriptorHeap, (void **)&rtvs)))
        return 1;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
    pipeline.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &pipeline, &IID_ID3D12PipelineState, (void **)&pso)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, pool, pso,
            &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 3;
    const D3D12_RESOURCE_STATES rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
            &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&target)))
        return 4;
    transition(list, target, D3D12_RESOURCE_STATE_PRESENT, rt);
#else
    const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = WIDTH, .Height = HEIGHT, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &gpu, 0, &image, rt, NULL,
        &IID_ID3D12Resource, (void **)&target)))
        return 4;
#endif
    const D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_UPLOAD}, host = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = sizeof(data),
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    void *mapped;
    const D3D12_RANGE none = {0, 0};
#ifdef DISTINCT_VIEWS
    buffer.Width = 32768 * 16 + 128;
#elif defined(BLACK_RAW_LOD)
    buffer.Width = 2048 + 256;
#elif defined(BLACK_RAW_HEAP)
    buffer.Width = 1024 + 256;
#endif
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
            NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 5;
#if defined(BLACK_RAW_HEAP) || defined(BLACK_STRUCTURED)
    for (UINT i = 0; i < sizeof(data) / sizeof(UINT); ++i)
        ((UINT *)mapped)[i] = data[i];
#ifdef BLACK_RAW_VERTEX
    static const UINT items[] = {0, 0, 0x3f800000, 17, 0, 0, 0, 127};
    for (UINT i = 0; i < 8; ++i)
        ((UINT *)mapped)[32 + i] = items[i];
#endif
#ifdef BLACK_RAW_HEAP
    for (UINT i = 0; i < 2; ++i) {
#ifdef BLACK_RAW_UINT
        for (UINT j = 0; j < 8; ++j)
            ((UINT *)mapped)[128 * (i + 1) + j] = base[i][j];
#else
        ((UINT *)mapped)[128 * (i + 1)] = base[i];
        ((UINT *)mapped)[128 * (i + 1) + 1] = base[i + 2];
#endif
#ifdef BLACK_RAW_LOD
        ((UINT *)mapped)[128 * (i + 3)] = expected[2 - i];
#endif
    }
#endif
#else
    for (UINT i = 0; i < sizeof(data) / sizeof(float); ++i)
        ((float *)mapped)[i] = data[i];
#endif
    ID3D12Resource_Unmap(upload, 0, NULL);
#ifdef BLACK_RAW_DEFAULT
    // Black can copy an upload heap to an aligned place. It has to read this
    // one where it is, although the view starts at a multiple of 16 bytes.
    const D3D12_HEAP_PROPERTIES private = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    ID3D12Resource *staging = upload;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &private, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
            NULL, &IID_ID3D12Resource, (void **)&upload)))
        return 15;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, upload, 0, staging, 0, buffer.Width);
    transition(list, upload, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
#endif
    buffer.Width = BYTES;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &host, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
            NULL, &IID_ID3D12Resource, (void **)&readback)))
        return 6;
#ifdef BLACK_RAW_ROOT
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(list, 0, ID3D12Resource_GetGPUVirtualAddress(upload) + 16);
#else
    ID3D12DescriptorHeap *views;
    D3D12_DESCRIPTOR_HEAP_DESC input = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 1,
        .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
#ifdef DISTINCT_VIEWS
    input.NumDescriptors = 32771;
#elif defined(BLACK_RAW_MILLION)
    input.NumDescriptors = 1000000;
#elif defined(BLACK_RAW_VERTEX)
    input.NumDescriptors = 4;
#elif defined(BLACK_RAW_HEAP)
    input.NumDescriptors = 3;
#endif
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &input, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 7;
#ifdef BLACK_STRUCTURED
    const D3D12_SHADER_RESOURCE_VIEW_DESC srv = {
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = 1, .NumElements = 4, .StructureByteStride = 32}};
#else
    const D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = 4, .NumElements = RAW_WORDS, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
#endif
    ID3D12Device_CreateShaderResourceView(device, upload, &srv, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views));
#ifdef BLACK_RAW_HEAP
    ID3D12DescriptorHeap *states;
    ID3D12Resource *textures[2];
    input.Type = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;
    input.NumDescriptors = 2;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &input, &IID_ID3D12DescriptorHeap, (void **)&states)))
        return 11;
    D3D12_CPU_DESCRIPTOR_HANDLE texture = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
#ifdef BLACK_RAW_MILLION
    texture.ptr += 999997ull * ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE state = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(states);
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC row = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = 2, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
#ifdef BLACK_RAW_UINT
    row.Format = DXGI_FORMAT_R32G32B32A32_UINT;
    row.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
#elif defined(BLACK_RAW_LOD)
    row.MipLevels = 2;
#endif
    for (UINT i = 0; i < 2; ++i) {
        if (FAILED(ID3D12Device_CreateCommittedResource(device, &local, 0, &row,
                D3D12_RESOURCE_STATE_COPY_DEST, NULL, &IID_ID3D12Resource, (void **)&textures[i])))
            return 12;
        const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {512 * (i + 1), {row.Format, 2, 1, 1, 256}}};
        const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = textures[i]};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
#ifdef BLACK_RAW_LOD
        const D3D12_TEXTURE_COPY_LOCATION mip = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {512 * (i + 3), {DXGI_FORMAT_R8G8B8A8_UNORM, 1, 1, 1, 256}}};
        const D3D12_TEXTURE_COPY_LOCATION level = {.pResource = textures[i], .SubresourceIndex = 1};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &level, 0, 0, 0, &mip, NULL);
#endif
        D3D12_RESOURCE_STATES sampled = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
#ifdef BLACK_RAW_VERTEX
        sampled |= D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
#endif
        transition(list, textures[i], D3D12_RESOURCE_STATE_COPY_DEST, sampled);
        texture.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        ID3D12Device_CreateShaderResourceView(device, textures[i], NULL, texture);
        const D3D12_SAMPLER_DESC sampler = {
            .AddressU = i ? D3D12_TEXTURE_ADDRESS_MODE_CLAMP : D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            .ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS, .MaxAnisotropy = 1, .MaxLOD = D3D12_FLOAT32_MAX};
        ID3D12Device_CreateSampler(device, &sampler, state);
        state.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    }
#ifdef BLACK_RAW_VERTEX
#ifdef DISTINCT_VIEWS
    // Raw and structured views share one storage buffer array. The final
    // structured view supplies the blue and alpha channels of the triangle.
    D3D12_SHADER_RESOURCE_VIEW_DESC distinct = srv;
    for (UINT i = 1; i < 32768; ++i) {
        distinct.Buffer.FirstElement = 4 + 4 * i;
        texture.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        ID3D12Device_CreateShaderResourceView(device, upload, &distinct, texture);
    }
#endif
    texture.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    const D3D12_SHADER_RESOURCE_VIEW_DESC items_view = {
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = 8, .NumElements = 2, .StructureByteStride = 16}};
    ID3D12Device_CreateShaderResourceView(device, upload, &items_view, texture);
#endif
    ID3D12DescriptorHeap *heaps[] = {views, states};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
#else
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
#endif
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views));
#endif
#ifdef BLACK_RAW_INDIRECT
    static const UINT records[] = {
        3, 1, 0, 0, 0, 0, 0, 0,
        3, 1, 5, 7, 0, 0, 0, 0,
        3, 1, 1, (UINT)-39, 0, 0, 0, 0,
        3, 1, 1, 2, 9, 0, 0, 0,
        0, 40, 41, 42, // Indices of the last two draws.
    };
    ID3D12Resource *source, *args;
    ID3D12CommandSignature *draws[2];
    const D3D12_HEAP_PROPERTIES device_local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    buffer.Width = sizeof(records);
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
            NULL, &IID_ID3D12Resource, (void **)&source)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &device_local, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
            NULL, &IID_ID3D12Resource, (void **)&args)) ||
        FAILED(ID3D12Resource_Map(source, 0, &none, &mapped)))
        return 13;
    for (UINT i = 0; i < sizeof(records) / sizeof(UINT); ++i)
        ((UINT *)mapped)[i] = records[i];
    ID3D12Resource_Unmap(source, 0, NULL);
    for (UINT i = 0; i < 2; ++i) {
        const D3D12_INDIRECT_ARGUMENT_DESC draw = {
            .Type = i ? D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED : D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
        const D3D12_COMMAND_SIGNATURE_DESC desc = {32, 1, &draw, 0};
        if (FAILED(ID3D12Device_CreateCommandSignature(device, &desc, NULL, &IID_ID3D12CommandSignature,
                (void **)&draws[i])))
            return 14;
    }
    ID3D12GraphicsCommandList_CopyBufferRegion(list, args, 0, source, 0, sizeof(records));
    transition(list, args, D3D12_RESOURCE_STATE_COPY_DEST,
               D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT | D3D12_RESOURCE_STATE_INDEX_BUFFER);
    const D3D12_INDEX_BUFFER_VIEW indices = {ID3D12Resource_GetGPUVirtualAddress(args) + 128, 16, DXGI_FORMAT_R32_UINT};
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, &indices);
#endif
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtvs);
    const D3D12_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
    const float clear[] = {1, 1, 1, 1};
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    for (UINT i = 0; i < 4; ++i) {
        const D3D12_RECT clip = {i * 16, 0, (i + 1) * 16, HEIGHT};
        const UINT values[] = {offsets[i], 0xdeadbeef};
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
        ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 1, 2, values, 0);
#ifdef BLACK_RAW_INDIRECT
        // Neither ID includes the start of the draw, even when only the GPU knows it.
        ID3D12GraphicsCommandList_ExecuteIndirect(list, draws[i / 2], 1, args, i * 32, NULL, 0);
#else
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, i & 1, 0);
#endif
    }
    transition(list, target, rt, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target};
    const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {DXGI_FORMAT_R8G8B8A8_UNORM, WIDTH, HEIGHT, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_REMOTE_BLIT
    transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
        return 9;
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, 1)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, 1, NULL)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, &mapped)))
        return 10;
    for (UINT i = 0; i < WIDTH * HEIGHT; ++i)
        if (((const UINT *)mapped)[i] != expected[(i % WIDTH) / 16])
            return 0xee000000 | i;
    ID3D12Resource_Unmap(readback, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
#ifdef BLACK_RAW_INDIRECT
    ID3D12Resource_Release(source);
    ID3D12Resource_Release(args);
    ID3D12CommandSignature_Release(draws[0]);
    ID3D12CommandSignature_Release(draws[1]);
#endif
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
#ifdef BLACK_RAW_HEAP
    ID3D12Resource_Release(textures[0]);
    ID3D12Resource_Release(textures[1]);
    ID3D12DescriptorHeap_Release(states);
#endif
#ifndef BLACK_RAW_ROOT
    ID3D12DescriptorHeap_Release(views);
#endif
    ID3D12DescriptorHeap_Release(rtvs);
    ID3D12Resource_Release(upload);
#ifdef BLACK_RAW_DEFAULT
    ID3D12Resource_Release(staging);
#endif
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(target);
#ifdef BLACK_REMOTE_BLIT
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(device);
    return 0xd1120000 | (WIDTH * HEIGHT);
}
