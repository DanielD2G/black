// A frame shaped like those of recent engines, to time the replay of command
// lists: many small lists, few pipelines, descriptors chosen through the heap,
// tables of the frame in upload memory and a new slice of constants for every
// command. Each frame also creates a texture and releases an old one, as
// streaming does. Nothing is presented. The result is a digest of every output,
// so two builds can be compared. With BLACK_TURNS a small window counts the frames,
// for the switches that change while a program runs.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#ifdef BLACK_TURNS
#include <dxgi1_4.h>
#endif
#include <stdint.h>
#include "cs_branch.h"
#include "cs_extent.h"
#include "cs_main.h"
#include "cs_sample.h"
#include "raw12.h"
#include "sample_ps.h"
#include "sample_vs.h"

#ifndef BLACK_FRAMES
#define BLACK_FRAMES 40
#endif
#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define UAV D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define TARGET D3D12_RESOURCE_STATE_RENDER_TARGET
#define SHADER_READ (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)
enum { LISTS = 32, DISPATCHES = 15, PASSES = 2, DRAWS = 16, PER_LIST = DISPATCHES + PASSES * DRAWS,
       COMMANDS = LISTS * PER_LIST,
       SLOTS = 2, SOURCES = 256, IMAGES = 32, TARGETS = 16, WIDTH = 64, HEIGHT = 32, BYTES = WIDTH * HEIGHT * 4,
       // Heap: persistent views, then the slots that every frame copies again.
       LIVE = 4000, IMAGE_SRV = LIVE, IMAGE_UAV = IMAGE_SRV + IMAGES, GPU_RECORDS = IMAGE_UAV + IMAGES,
       RECORDS, ITEMS = RECORDS + LISTS, STREAMED, FRESH = STREAMED + SLOTS, FRESH_VIEWS = 8,
       HEAP = 65536, SAMPLERS = 16, RECORD = 64, ITEM_BYTES = 4096, SLICE = 256, KINDS = 4 };
enum { RECORD_TABLE, PARAMETERS, TRANSFORM, TINT, SOURCE_TABLE, SAMPLER_TABLE };

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pools[SLOTS][LISTS];
static ID3D12GraphicsCommandList *lists[LISTS];
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12PipelineState *compute[KINDS], *graphics[2 * KINDS];
static ID3D12DescriptorHeap *heap, *staging, *samplers, *rtvs;
static ID3D12Resource *source[SOURCES], *image[IMAGES], *target[TARGETS];
static ID3D12Resource *constants, *upload, *readback, *data, *streamed[SLOTS];
static uint8_t *ring;
static UINT view_size, rtv_size, sampler_size;

// The compiler clears large structures through this symbol.
void *memset(void *to, int value, size_t size) {
    volatile uint8_t *at = to;
    while (size--)
        *at++ = value;
    return to;
}

static HRESULT buffer(ID3D12Resource **res, D3D12_HEAP_TYPE type, UINT64 size, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES props = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = size, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)res);
}

static HRESULT texture(ID3D12Resource **res, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = WIDTH, .Height = HEIGHT,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = RGBA, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)res);
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *res, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static D3D12_CPU_DESCRIPTOR_HANDLE host(ID3D12DescriptorHeap *h, UINT size, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(h);
    at.ptr += (SIZE_T)i * size;
    return at;
}

static D3D12_GPU_DESCRIPTOR_HANDLE device(ID3D12DescriptorHeap *h, UINT size, UINT i) {
    D3D12_GPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(h);
    at.ptr += (UINT64)i * size;
    return at;
}

static void copy_image(ID3D12GraphicsCommandList *list, ID3D12Resource *res, ID3D12Resource *bytes, UINT64 offset,
                       int input) {
    D3D12_TEXTURE_COPY_LOCATION linear = {.pResource = bytes, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {offset, {RGBA, WIDTH, HEIGHT, 1, WIDTH * 4}}};
    D3D12_TEXTURE_COPY_LOCATION tex = {.pResource = res, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, input ? &tex : &linear, 0, 0, 0, input ? &linear : &tex, NULL);
}

static int signature(void) {
    static const D3D12_DESCRIPTOR_RANGE records = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
    static const D3D12_DESCRIPTOR_RANGE view = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 1, 0};
    static const D3D12_DESCRIPTOR_RANGE state = {D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, 1, 0, 1, 0};
    static const D3D12_ROOT_PARAMETER params[] = {
        [RECORD_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &records}},
        [PARAMETERS] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {14, 0}},
        [TRANSFORM] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 1}},
        [TINT] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 0}},
        [SOURCE_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &view}},
        [SAMPLER_TABLE] = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &state}}};
    static const D3D12_ROOT_SIGNATURE_DESC desc = {.NumParameters = sizeof(params) / sizeof(*params), .pParameters = params,
        .Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT |
                 D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
                 D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED};
    ID3DBlob *blob;
    return SUCCEEDED(D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) &&
           SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                      ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                      (void **)&root));
}

static int pipelines(void) {
    const D3D12_SHADER_BYTECODE kernels[KINDS] = {{cs_main66, sizeof(cs_main66)}, {cs_sample66, sizeof(cs_sample66)},
        {cs_branch66, sizeof(cs_branch66)}, {cs_extent66, sizeof(cs_extent66)}};
    const D3D12_SHADER_BYTECODE shaders[KINDS][2] = {
        {{raw_vertex, sizeof(raw_vertex)}, {raw_varying, sizeof(raw_varying)}},
        {{raw_vs, sizeof(raw_vs)}, {raw_heap, sizeof(raw_heap)}},
        {{raw_vs, sizeof(raw_vs)}, {raw_fold, sizeof(raw_fold)}},
        {{sample_vs66, sizeof(sample_vs66)}, {sample_ps66, sizeof(sample_ps66)}}};
    static const D3D12_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
    for (UINT i = 0; i < KINDS; ++i) {
        D3D12_COMPUTE_PIPELINE_STATE_DESC desc = {.pRootSignature = root, .CS = kernels[i]};
        if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&compute[i])))
            return 0;
    }
    for (UINT i = 0; i < 2 * KINDS; ++i) {
        D3D12_GRAPHICS_PIPELINE_STATE_DESC desc = {.pRootSignature = root, .VS = shaders[i % KINDS][0],
            .PS = shaders[i % KINDS][1], .SampleMask = ~0u,
            .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = 1},
            .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, .NumRenderTargets = 1,
            .RTVFormats = {RGBA}, .SampleDesc = {1, 0}};
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask = i < KINDS ? 15 : 7;
        if (i % KINDS == 3)
            desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){elements, 2};
        if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&graphics[i])))
            return 0;
    }
    return 1;
}

static HRESULT descriptors(ID3D12DescriptorHeap **out, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, int visible) {
    D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = type, .NumDescriptors = count,
        .Flags = visible ? D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE : 0};
    return ID3D12Device_CreateDescriptorHeap(dev, &desc, &IID_ID3D12DescriptorHeap, (void **)out);
}

// Which image a draw reads. The outputs of the compute work take part too.
static UINT chosen(UINT command, UINT in_list) {
    return in_list % 5 == 4 ? IMAGE_SRV + command % IMAGES : (command * 37) % LIVE;
}

static int resources(void) {
    const UINT records = COMMANDS * RECORD, items = ITEM_BYTES;
    if (FAILED(buffer(&constants, D3D12_HEAP_TYPE_UPLOAD, SLOTS * COMMANDS * 3 * SLICE, D3D12_RESOURCE_STATE_GENERIC_READ)) ||
        FAILED(buffer(&upload, D3D12_HEAP_TYPE_UPLOAD, SOURCES * BYTES + records + items + SLICE, D3D12_RESOURCE_STATE_GENERIC_READ)) ||
        FAILED(buffer(&readback, D3D12_HEAP_TYPE_READBACK, (IMAGES + TARGETS) * BYTES, D3D12_RESOURCE_STATE_COPY_DEST)) ||
        FAILED(buffer(&data, D3D12_HEAP_TYPE_DEFAULT, records, D3D12_RESOURCE_STATE_COPY_DEST)) ||
        FAILED(descriptors(&heap, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, HEAP, 1)) ||
        FAILED(descriptors(&staging, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, SOURCES, 0)) ||
        FAILED(descriptors(&samplers, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLERS, 1)) ||
        FAILED(descriptors(&rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, TARGETS, 0)))
        return 0;
    view_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    rtv_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    sampler_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    const D3D12_RANGE none = {0, 0};
    UINT *bytes;
    if (FAILED(ID3D12Resource_Map(constants, 0, &none, (void **)&ring)) ||
        FAILED(ID3D12Resource_Map(upload, 0, &none, (void **)&bytes)))
        return 0;
    for (UINT i = 0; i < SOURCES * BYTES / 4; ++i)
        bytes[i] = 0xff000000u | (i * 2654435761u >> 8);
    UINT *record = bytes + SOURCES * BYTES / 4;
    for (UINT i = 0; i < COMMANDS; ++i, record += RECORD / 4) {
        const UINT in_list = i % PER_LIST, list = i / PER_LIST;
        for (UINT j = 0; j < RECORD / 4; ++j)
            record[j] = 0;
        if (in_list < DISPATCHES) {
            // Offsets 4, 20 and 36: source, sampler and output.
            record[1] = (i * 37) % LIVE;
            record[5] = i % SAMPLERS;
            record[9] = IMAGE_UAV + (list * 4 + in_list) % IMAGES;
        } else {
            // Offsets 0, 16, 32 and 48: image, items, sampler and first item.
            record[0] = chosen(i, in_list);
            record[4] = ITEMS;
            record[8] = i % SAMPLERS;
            record[12] = i % 64;
        }
    }
    float *item = (float *)record;
    for (UINT i = 0; i < items / 4; ++i)
        item[i] = i % 4 == 3 ? 0.0f : (i % 97) / 97.0f;
    static const float corners[3][6] = {{-1, 1, 0, 1, 0, 0}, {3, 1, 0, 1, 2, 0}, {-1, -3, 0, 1, 0, 2}};
    float *vertex = item + items / 4;
    for (UINT i = 0; i < 18; ++i)
        vertex[i] = corners[i / 6][i % 6];
    USHORT *index = (USHORT *)(vertex + 18);
    for (UINT i = 0; i < 3; ++i)
        index[i] = i;

    ID3D12GraphicsCommandList *list = lists[0];
    ID3D12GraphicsCommandList_CopyBufferRegion(list, data, 0, upload, SOURCES * BYTES, records);
    transition(list, data, D3D12_RESOURCE_STATE_COPY_DEST, SHADER_READ);
    for (UINT i = 0; i < SOURCES; ++i) {
        if (FAILED(texture(&source[i], 0, D3D12_RESOURCE_STATE_COPY_DEST)))
            return 0;
        copy_image(list, source[i], upload, i * BYTES, 1);
        transition(list, source[i], D3D12_RESOURCE_STATE_COPY_DEST, SHADER_READ);
        ID3D12Device_CreateShaderResourceView(dev, source[i], NULL, host(staging, view_size, i));
    }
    for (UINT i = 0; i < LIVE; ++i)
        ID3D12Device_CreateShaderResourceView(dev, source[i % SOURCES], NULL, host(heap, view_size, i));
    for (UINT i = 0; i < IMAGES; ++i) {
        if (FAILED(texture(&image[i], D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, SHADER_READ)))
            return 0;
        ID3D12Device_CreateShaderResourceView(dev, image[i], NULL, host(heap, view_size, IMAGE_SRV + i));
        ID3D12Device_CreateUnorderedAccessView(dev, image[i], NULL, NULL, host(heap, view_size, IMAGE_UAV + i));
    }
    for (UINT i = 0; i < TARGETS; ++i) {
        if (FAILED(texture(&target[i], D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, SHADER_READ)))
            return 0;
        ID3D12Device_CreateRenderTargetView(dev, target[i], NULL, host(rtvs, rtv_size, i));
    }
    D3D12_SHADER_RESOURCE_VIEW_DESC view = {.ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = (SOURCES * BYTES + records) / 16, .NumElements = items / 16, .StructureByteStride = 16}};
    ID3D12Device_CreateShaderResourceView(dev, upload, &view, host(heap, view_size, ITEMS));
    view.Format = DXGI_FORMAT_R32_TYPELESS;
    view.Buffer = (D3D12_BUFFER_SRV){.NumElements = records / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW};
    ID3D12Device_CreateShaderResourceView(dev, data, &view, host(heap, view_size, GPU_RECORDS));
    for (UINT i = 0; i < LISTS; ++i) {
        view.Buffer = (D3D12_BUFFER_SRV){.FirstElement = (SOURCES * BYTES + i * PER_LIST * RECORD) / 4,
            .NumElements = PER_LIST * RECORD / 4, .Flags = D3D12_BUFFER_SRV_FLAG_RAW};
        ID3D12Device_CreateShaderResourceView(dev, upload, &view, host(heap, view_size, RECORDS + i));
    }
    for (UINT i = 0; i < SAMPLERS; ++i) {
        const D3D12_TEXTURE_ADDRESS_MODE mode = i & 1 ? D3D12_TEXTURE_ADDRESS_MODE_WRAP : D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        D3D12_SAMPLER_DESC desc = {.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, .AddressU = mode, .AddressV = mode,
            .AddressW = mode, .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = (float)(1 + i / 2)};
        ID3D12Device_CreateSampler(dev, &desc, host(samplers, sampler_size, i));
    }
    return 1;
}

static D3D12_GPU_VIRTUAL_ADDRESS constant(UINT64 base, UINT slot, UINT command, UINT which) {
    return base + ((UINT64)(slot * COMMANDS + command) * 3 + which) * SLICE;
}

static void record_list(UINT frame, UINT l) {
    const UINT slot = frame % SLOTS;
    const UINT64 base = ID3D12Resource_GetGPUVirtualAddress(constants);
    const UINT64 geometry = ID3D12Resource_GetGPUVirtualAddress(upload) + SOURCES * BYTES + COMMANDS * RECORD + ITEM_BYTES;
    const D3D12_VERTEX_BUFFER_VIEW vertices = {geometry, 72, 24};
    const D3D12_INDEX_BUFFER_VIEW indices = {geometry + 72, 6, DXGI_FORMAT_R16_UINT};
    ID3D12GraphicsCommandList *list = lists[l];
    ID3D12DescriptorHeap *heaps[] = {heap, samplers};
    const UINT begin = l * PER_LIST;
    UINT command = begin;
    // The views of a list land where the previous frame no longer reads.
    const UINT fresh = FRESH + (slot * LISTS + l) * FRESH_VIEWS;
    for (UINT i = 0; i < FRESH_VIEWS; ++i)
        ID3D12Device_CopyDescriptorsSimple(dev, 1, host(heap, view_size, fresh + i),
                                           host(staging, view_size, (frame * 7 + l * 11 + i) % SOURCES),
                                           D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, RECORD_TABLE, device(heap, view_size, GPU_RECORDS));
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, RECORD_TABLE, device(heap, view_size, RECORDS + l));
    const UINT first = l * 4 % IMAGES;
    for (UINT i = 0; i < DISPATCHES; ++i)
        transition(list, image[(first + i) % IMAGES], SHADER_READ, UAV);
    for (UINT i = 0; i < DISPATCHES; ++i, ++command) {
        UINT *words = (UINT *)(ring + constant(0, slot, command, 0));
        words[0] = command * RECORD;
        words[1] = frame;
        if (i % 4 == 0)
            ID3D12GraphicsCommandList_SetPipelineState(list, compute[(l + i / 4) % KINDS]);
        ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, PARAMETERS, constant(base, slot, command, 0));
        ID3D12GraphicsCommandList_Dispatch(list, 2, 2, 1);
        if (i % 3 == 2) {
            D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
            ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &order);
        }
    }
    for (UINT i = 0; i < DISPATCHES; ++i)
        transition(list, image[(first + i) % IMAGES], UAV, SHADER_READ);
    const D3D12_VIEWPORT area = {0, 0, WIDTH, HEIGHT, 0, 1};
    const D3D12_RECT scissor = {0, 0, WIDTH, HEIGHT};
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &area);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissor);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices);
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, &indices);
    for (UINT p = 0; p < PASSES; ++p) {
        const UINT t = (l * PASSES + p) % TARGETS;
        const D3D12_CPU_DESCRIPTOR_HANDLE rtv = host(rtvs, rtv_size, t);
        transition(list, target[t], SHADER_READ, TARGET);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, 0, NULL);
        for (UINT i = 0; i < DRAWS; ++i, ++command) {
            // Runs of one pipeline, as engines sort their draws.
            const UINT kind = (l + p + i / 4) % (2 * KINDS);
            if (i % 4 == 0)
                ID3D12GraphicsCommandList_SetPipelineState(list, graphics[kind]);
            if (kind % KINDS == 3) {
                float *transform = (float *)(ring + constant(0, slot, command, 1));
                float *tint = (float *)(ring + constant(0, slot, command, 2));
                for (UINT j = 0; j < 32; ++j)
                    transform[j] = 0.25f + (float)((command + frame + j) % 13) * 0.0625f;
                for (UINT j = 0; j < 4; ++j)
                    tint[j] = (float)((command + frame) % 7) * 0.125f;
                ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, TRANSFORM, constant(base, slot, command, 1));
                ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, TINT, constant(base, slot, command, 2));
                ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, SOURCE_TABLE,
                    device(heap, view_size, fresh + i % FRESH_VIEWS));
                ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, SAMPLER_TABLE,
                    device(samplers, sampler_size, (l + i / 4) % SAMPLERS));
                ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 3, 1, 0, 0, 0);
            } else {
                UINT *words = (UINT *)(ring + constant(0, slot, command, 0));
                words[0] = (command - begin) * RECORD;
                words[1] = frame;
                ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, PARAMETERS, constant(base, slot, command, 0));
                ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
            }
        }
        transition(list, target[t], TARGET, SHADER_READ);
    }
}

#ifdef BLACK_TURNS
static IDXGISwapChain1 *swap;
static int window(void) {
    DXGI_SWAP_CHAIN_DESC1 desc = {.Width = 64, .Height = 64, .Format = RGBA, .SampleDesc.Count = 1,
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = SLOTS, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    return SUCCEEDED(CreateDXGIFactory1(&IID_IDXGIFactory2, (void **)&factory)) &&
           SUCCEEDED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc,
                                                          NULL, NULL, &swap));
}
#endif

static int wait_for(UINT64 value) {
    return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
}

static int run_lists(UINT count, UINT64 value) {
    for (UINT i = 0; i < count; ++i)
        if (FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
            return 0;
    for (UINT i = 0; i < count; i += 4) {
        ID3D12CommandList *group[4];
        UINT n = 0;
        for (; n < 4 && i + n < count; ++n)
            group[n] = (ID3D12CommandList *)lists[i + n];
        ID3D12CommandQueue_ExecuteCommandLists(queue, n, group);
    }
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, value));
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) || !signature())
        return 2;
    for (UINT i = 0; i < SLOTS * LISTS; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)&pools[i / LISTS][i % LISTS])))
            return 3;
    for (UINT i = 0; i < LISTS; ++i) {
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pools[0][i], NULL, &IID_ID3D12GraphicsCommandList,
                                                  (void **)&lists[i])) ||
            (i && FAILED(ID3D12GraphicsCommandList_Close(lists[i]))))
            return 3;
    }
    if (!pipelines())
        return 4;
    if (!resources() || !run_lists(1, 1) || !wait_for(1))
        return 5;
#ifdef BLACK_TURNS
    if (!window())
        return 9;
#endif
    for (UINT frame = 0; frame < BLACK_FRAMES; ++frame) {
        // Two frames in flight, as with a swap chain of three buffers.
        if (frame >= SLOTS && !wait_for(frame + 2 - SLOTS))
            return 6;
        ID3D12Resource **stream = &streamed[frame % SLOTS];
        if (*stream)
            ID3D12Resource_Release(*stream);
        if (FAILED(texture(stream, 0, SHADER_READ)))
            return 6;
        ID3D12Device_CreateShaderResourceView(dev, *stream, NULL, host(heap, view_size, STREAMED + frame % SLOTS));
        for (UINT l = 0; l < LISTS; ++l) {
            ID3D12CommandAllocator *pool = pools[frame % SLOTS][l];
            if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(lists[l], pool, compute[0])))
                return 6;
            record_list(frame, l);
        }
        if (!run_lists(LISTS, frame + 2))
            return 6;
#ifdef BLACK_TURNS
        if (FAILED(IDXGISwapChain1_Present(swap, 0, 0)))
            return 9;
#endif
    }
    if (!wait_for(BLACK_FRAMES + 1) || FAILED(ID3D12CommandAllocator_Reset(pools[0][0])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(lists[0], pools[0][0], NULL)))
        return 7;
    for (UINT i = 0; i < IMAGES + TARGETS; ++i) {
        ID3D12Resource *res = i < IMAGES ? image[i] : target[i - IMAGES];
        transition(lists[0], res, SHADER_READ, D3D12_RESOURCE_STATE_COPY_SOURCE);
        copy_image(lists[0], res, readback, i * BYTES, 0);
    }
    const UINT *out;
    if (!run_lists(1, BLACK_FRAMES + 2) || !wait_for(BLACK_FRAMES + 2) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&out)))
        return 8;
    // Every output has to hold something, or the digest compares nothing.
    UINT hash = 2166136261u;
    for (UINT i = 0; i < IMAGES + TARGETS; ++i) {
        UINT used = 0;
        for (UINT j = 0; j < BYTES / 4; ++j) {
            const UINT word = out[i * BYTES / 4 + j];
            used |= word & 0xffffff;
            hash = (hash ^ word) * 16777619u;
        }
        if (!used)
            return 0xee000000u | i;
    }
    return 0x52000000u | (hash >> 8);
}
