#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_LAB
#include <dxgi1_5.h>
#ifdef BLACK_FRAMES
#include "pad12.h"
#endif
#endif

#ifdef BLACK_FILTER
#define BLACK_PASSES
#define INTERMEDIATE_READ D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
#else
#define INTERMEDIATE_READ D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
#endif

enum { BLIT = 0, SOLID = 2, OUTLINE = 3, GAMMA_CORRECTION = 4 };

#if !defined(BLACK_EMBEDDED) || defined(BLACK_PASSES)
#include "shaders12.h"
#endif

#ifdef BLACK_EMBEDDED
static struct {
    uint64_t vs, ps;
    uint32_t vs_size, ps_size;
    uint64_t mode;
    WCHAR path[512];
} job;
_Static_assert(sizeof(job) == 1056, "draw.bin layout");
static BYTE vertex[1 << 20], pixel[1 << 20];

static int read_at(HANDLE file, uint64_t offset, void *dest, DWORD size) {
    LARGE_INTEGER pos = {.QuadPart = offset};
    DWORD n;
    return SetFilePointerEx(file, pos, NULL, FILE_BEGIN) && ReadFile(file, dest, size, &n, NULL)
           && n == size;
}

static int programs(void) {
    HANDLE file = CreateFileW(L"draw.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 0;
    int ok = read_at(file, 0, &job, sizeof(job));
    CloseHandle(file);
    if (!ok || job.path[511] || job.mode == 1 || job.mode > GAMMA_CORRECTION ||
        job.vs_size > sizeof(vertex) || job.ps_size > sizeof(pixel))
        return 0;
    file = CreateFileW(job.path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 0;
    ok = read_at(file, job.vs, vertex, job.vs_size) && read_at(file, job.ps, pixel, job.ps_size);
    CloseHandle(file);
    return ok;
}
#else
#ifdef BLACK_DXIL_SAMPLE
#ifdef BLACK_INDEXED_ROWS
#include "dxil/indexed_vs.h"
#define vertex indexed_vs66
#else
#include "dxil/sample_vs.h"
#define vertex sample_vs66
#endif
#include "dxil/sample_ps.h"
#define BLACK_HEAP
#define pixel sample_ps66
enum { MODE = BLIT };
#else
#define vertex blit_vs
#if defined(BLACK_MIXED) || defined(BLACK_EXPIRED_HEAP) || defined(BLACK_PASSES)
#define pixel sample12_ps
enum { MODE = GAMMA_CORRECTION };
#elif defined(BLACK_CBV) || defined(BLACK_ROOT_CBV) || defined(BLACK_ROOT_VALUES)
#ifdef BLACK_DXIL_CBV
#include "dxil/solid.h"
#define pixel solid66
#else
#define pixel constant12_ps
#endif
enum { MODE = SOLID };
#else
#define pixel blit_ps
enum { MODE = BLIT };
#endif
#endif
static const struct { UINT vs_size, ps_size, mode; } job = {sizeof(vertex), sizeof(pixel), MODE};
#endif

#ifdef BLACK_HEAP
enum { NUM_HEAPS = 2 };
#else
enum { NUM_HEAPS = 1 };
#endif
#if defined(BLACK_HEAP) && !defined(BLACK_BENCH)
enum { U = 1 };
#else
enum { U = 0 };
#endif
enum { W = 64, PITCH = 256, SLICE = 512 };
enum { CB_BASE = 3 * SLICE, CB_STRIDE = D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT };
static const float colors[2][4] = {{0.25f, 0.5f, 0.75f, 1}, {1, 0.25f, 0.5f, 0.75f}};
static const float gamma_constants[2][4] = {{0.75f, 2, 0, 0}, {0.5f, 2, 0, 0}};
static const float quad[][6] = {
    {-1, 1, 0, 1, U, 0}, {1, 1, 0, 1, U + 1, 0}, {1, -1, 0, 1, U + 1, 1},
    {1, -1, 0, 1, U + 1, 1}, {-1, -1, 0, 1, U, 1}, {-1, 1, 0, 1, U, 0}};
static const UINT texels[2][4] = {{0x2100af00, 0xff179155, 0xaaf0a021, 0x0c10bbef},
                                   {0x9178dacf, 0x4511f5a0, 0x00322ea3, 0xffc2ef01}};
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM};
static const D3D12_INPUT_ELEMENT_DESC inputs[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
#ifdef BLACK_DXIL_SAMPLE
enum { SAMPLE_SPACE = 1, ROOT_CAPACITY = 4 };
#else
enum { SAMPLE_SPACE = 0, ROOT_CAPACITY = 3 };
#endif
static const D3D12_DESCRIPTOR_RANGE ranges[] = {
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 3, 0, 1},
    {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, SAMPLE_SPACE, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND},
    {D3D12_DESCRIPTOR_RANGE_TYPE_CBV, 1, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND},
    {D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, 1, 0, SAMPLE_SPACE, 1}};
static D3D12_ROOT_PARAMETER parameters[ROOT_CAPACITY] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {2, ranges}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
     .DescriptorTable = {1, ranges + 3}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL}};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16,
    .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static D3D12_ROOT_SIGNATURE_DESC signature = {
    NUM_HEAPS, parameters, 2 - NUM_HEAPS, &point,
    D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_HEAP_PROPERTIES gpu = {.Type = D3D12_HEAP_TYPE_DEFAULT};
static const D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    .Width = W, .Height = W, .DepthOrArraySize = 1, .MipLevels = 1,
    .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
    .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
static const D3D12_RECT clip = {0, 0, W, W};
static const FLOAT clear[] = {1, 0, 1, 1};

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *resource,
                       D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static HRESULT buffer(ID3D12Device *dev, ID3D12Resource **out, int read) {
    D3D12_HEAP_PROPERTIES props = {.Type = read ? D3D12_HEAP_TYPE_READBACK : D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = read ? W * PITCH : CB_BASE + 2 * CB_STRIDE, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
        .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        read ? D3D12_RESOURCE_STATE_COPY_DEST : D3D12_RESOURCE_STATE_GENERIC_READ,
        NULL, &IID_ID3D12Resource, (void **)out);
}

static int fill(ID3D12Resource *upload) {
    void *mapped;
    if (FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 0;
    BYTE *data = mapped;
    for (UINT i = 0; i < sizeof(quad); ++i)
        data[i] = ((const BYTE *)quad)[i];
    for (UINT i = 0; i < 2; ++i) {
        const float *values = job.mode == GAMMA_CORRECTION ? gamma_constants[i] : colors[i];
        float *cb = (float *)(data + CB_BASE + CB_STRIDE * i);
        for (UINT j = 0; j < 4; ++j) {
            cb[j] = values[j];
            UINT color = texels[i][j];
            if (i)
                color = (color & 0xff00ff00) | ((color >> 16) & 255) | ((color & 255) << 16);
            *(UINT *)(data + (1 + i) * SLICE + (j >> 1) * PITCH + (j & 1) * 4) = color;
        }
#ifdef BLACK_DXIL_SAMPLE
        cb[0] = i ? 2 : 0;
        cb[1] = i ? 0 : 1;
#ifdef BLACK_INDEXED_ROWS
        cb[2] = i ? __builtin_inff() : __builtin_nanf("");
        cb[3] = i ? -9 : 9;
        for (UINT row = 1; row < 8; ++row) {
            cb[4 * row] = 0;
            cb[4 * row + 1] = i ? -1 : 1;
            cb[4 * row + 2] = (row == 3 ? 2 : row == (i ? 7 : 1) ? 1 : 0) * (i ? 1 : -1);
            cb[4 * row + 3] = 0;
        }
#else
        cb[7 * 4] = i ? 1 : -1;
        cb[7 * 4 + 1] = i ? -1 : 1;
#endif
#endif
    }
    ID3D12Resource_Unmap(upload, 0, NULL);
    return 1;
}

static void set_srv(ID3D12Device *dev, D3D12_CPU_DESCRIPTOR_HANDLE handle,
                    ID3D12Resource *texture, UINT i) {
    D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = formats[i],
        .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
    ID3D12Device_CreateShaderResourceView(dev, texture, &srv, handle);
}

#ifdef BLACK_FILTER
#include "filter12.h"
#endif

#ifndef BLACK_LAB
static int matches(UINT actual, UINT texel, UINT i, UINT x, UINT y) {
#ifdef BLACK_EMPTY_SRV
    if (i)
        return actual == 0;
#endif
#ifdef BLACK_FILTER
    actual = (actual & 0xff00ff00) | ((actual & 255) << 16) | ((actual >> 16) & 255);
#endif
    if (job.mode == BLIT)
        return actual == texel;
    if (job.mode == GAMMA_CORRECTION) {
        for (UINT shift = 0; shift < 24; shift += 8) {
            UINT q = (texel >> shift) & 255;
            UINT expected = (q * q * (3 - i) + 510) / 1020;
            UINT value = (actual >> shift) & 255;
            if (value > expected + 1 || expected > value + 1)
                return 0;
        }
        return (actual >> 24) == 255;
    }
#ifdef BLACK_DXIL_CBV
    UINT expected = i ? 0x9f8060bf : 0xbf9f8060;
#else
    UINT expected = i ? 0xbf8040ff : 0xffbf8040;
#endif
    if (job.mode == OUTLINE) {
        // 100 * (0.01 - 0.5 / 64) at the outer pixel centers rounds to 56 in UNORM8.
        UINT alpha = (!x || !y || x == W - 1 || y == W - 1) ? 56 : 0;
        expected = (expected & 0xffffff) | (alpha << 24);
    }
    return actual == expected;
}

static UINT verify(const UINT *result, UINT swap) {
    UINT matched = 0;
    for (UINT y = 0; y < W; ++y) {
        for (UINT x = 0; x < W; ++x) {
            UINT i = (x / 32) ^ swap;
#ifdef BLACK_DXIL_SAMPLE
            UINT index = ((y / 32) * 2 + ((x / 16) & 1)) ^ (i ? 1 : 2);
#else
            UINT u = U && i ? 1 : (x / 16) & 1;
            UINT index = (y / 32) * 2 + u;
#endif
            matched += matches(result[y * W + x], texels[i][index], i, x, y);
        }
    }
    return matched;
}
#else
static HRESULT backbuffers(ID3D12CommandQueue *queue, IDXGISwapChain1 **chain, ID3D12Resource *targets[2]) {
    DXGI_SWAP_CHAIN_DESC1 display = {.Width = W, .Height = W, .Format = formats[0], .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    HRESULT hr = CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory);
    if (FAILED(hr))
        return hr;
    hr = IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &display, NULL,
                                              NULL, chain);
    IDXGIFactory2_Release(factory);
    for (UINT i = 0; SUCCEEDED(hr) && i < display.BufferCount; ++i)
        hr = IDXGISwapChain1_GetBuffer(*chain, i, &IID_ID3D12Resource, (void **)&targets[i]);
    return hr;
}

static int submit_phase(ID3D12CommandQueue *queue, ID3D12CommandAllocator *pool,
                        ID3D12GraphicsCommandList *list, ID3D12Fence *fence, UINT value) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *batch[] = {(ID3D12CommandList *)list};
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, batch);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, value)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, value, NULL)) &&
           SUCCEEDED(ID3D12CommandAllocator_Reset(pool)) &&
           SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
}
#endif

#ifdef BLACK_RENDER_THREAD
static DWORD WINAPI render_thread(void *arg) {
    (void)arg;
#else
uint64_t entry(void) {
#endif
#ifdef BLACK_EMBEDDED
    if (!programs())
        return 1;
#endif
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 2;
#if defined(BLACK_ROOT_VALUES)
    const int root_values = 1, root_cbv = 0;
#elif defined(BLACK_ROOT_CBV)
    const int root_values = 0, root_cbv = 1;
#else
    const int root_values = 0, root_cbv = job.mode == OUTLINE;
#endif
    const int table_cbv = job.mode != BLIT && !root_cbv && !root_values;
    if (table_cbv)
        parameters[0].DescriptorTable.NumDescriptorRanges = 3;
    if (root_values || root_cbv) {
        D3D12_ROOT_PARAMETER *param = &parameters[signature.NumParameters++];
        param->ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
        if (root_values) {
            param->ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
            param->Constants = (D3D12_ROOT_CONSTANTS){0, 0, 4};
        } else {
            param->ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
            param->Descriptor = (D3D12_ROOT_DESCRIPTOR){0, 0};
        }
    }
#ifdef BLACK_DXIL_SAMPLE
    for (UINT space = 0; space < 2; ++space) {
        D3D12_ROOT_PARAMETER *param = &parameters[signature.NumParameters++];
        param->ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
        param->Descriptor = (D3D12_ROOT_DESCRIPTOR){0, space};
        param->ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX;
    }
#endif
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 3;
    ID3D10Blob_Release(blob);
    static D3D12_GRAPHICS_PIPELINE_STATE_DESC pso_desc = {
        .BlendState.RenderTarget[0] = {.SrcBlend = D3D12_BLEND_ONE, .DestBlend = D3D12_BLEND_ZERO,
            .BlendOp = D3D12_BLEND_OP_ADD, .SrcBlendAlpha = D3D12_BLEND_ONE,
            .DestBlendAlpha = D3D12_BLEND_ZERO, .BlendOpAlpha = D3D12_BLEND_OP_ADD,
            .LogicOp = D3D12_LOGIC_OP_NOOP, .RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL},
        .SampleMask = UINT_MAX, .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID,
            .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = TRUE},
        .InputLayout = {inputs, 2}, .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        .NumRenderTargets = 1, .RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
    pso_desc.pRootSignature = root;
    pso_desc.VS = (D3D12_SHADER_BYTECODE){vertex, job.vs_size};
    pso_desc.PS = (D3D12_SHADER_BYTECODE){pixel, job.ps_size};
    ID3D12PipelineState *pso;
    ID3D12Resource *target, *upload, *src[2];
#ifdef BLACK_LAB
    IDXGISwapChain1 *chain;
    ID3D12Resource *targets[2];
#else
    ID3D12Resource *read;
#endif
    ID3D12DescriptorHeap *views, *heaps[NUM_HEAPS];
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
#ifdef BLACK_PASSES
    ++heap.NumDescriptors;
    pso_desc.RTVFormats[0] = formats[1];
#endif
#ifdef BLACK_LAB
    ++heap.NumDescriptors;
#endif
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &pso_desc, &IID_ID3D12PipelineState,
                                                        (void **)&pso)) ||
#ifdef BLACK_LAB
        FAILED(backbuffers(queue, &chain, targets)) ||
#else
        FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &image, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                    NULL, &IID_ID3D12Resource, (void **)&target)) ||
#endif
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 4;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
#ifdef BLACK_LAB
    D3D12_CPU_DESCRIPTOR_HANDLE back[2] = {rtv, rtv};
    back[1].ptr += (heap.NumDescriptors - 1) * ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
    for (UINT i = 0; i < 2; ++i)
        ID3D12Device_CreateRenderTargetView(dev, targets[i], NULL, back[i]);
#else
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE first = rtv;
#ifdef BLACK_PASSES
    ID3D12Resource *intermediate;
    ID3D12PipelineState *compose;
    ID3D12DescriptorHeap *sampled;
    D3D12_RESOURCE_DESC color = image;
    color.Format = DXGI_FORMAT_B8G8R8A8_TYPELESS;
    D3D12_RENDER_TARGET_VIEW_DESC view = {.Format = formats[1],
        .ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D};
    pso_desc.RTVFormats[0] = formats[0];
    pso_desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    pso_desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    heap = (D3D12_DESCRIPTOR_HEAP_DESC){.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = 4, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &pso_desc, &IID_ID3D12PipelineState,
                                                        (void **)&compose)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &color, D3D12_RESOURCE_STATE_RENDER_TARGET,
                                                    NULL, &IID_ID3D12Resource, (void **)&intermediate)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&sampled)))
        return 13;
    first.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    ID3D12Device_CreateRenderTargetView(dev, intermediate, &view, first);
#ifdef BLACK_FILTER
    if (!create_filter(dev, intermediate, sampled))
        return 14;
#else
    D3D12_CPU_DESCRIPTOR_HANDLE source = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(sampled);
    source.ptr += 2 * ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
    set_srv(dev, source, intermediate, 1);
#endif
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(sampled);
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE handles[NUM_HEAPS][2];
    D3D12_CPU_DESCRIPTOR_HANDLE cb_cpu[2];
    D3D12_CONSTANT_BUFFER_VIEW_DESC cb[2];
    D3D12_GPU_DESCRIPTOR_HANDLE gpu_tables[NUM_HEAPS][2];
    for (UINT h = 0; h < NUM_HEAPS; ++h) {
        heap.Type = h ? D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER : D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        heap.NumDescriptors = h ? 4 : (table_cbv ? 8 : 6);
        heap.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
        if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap,
                                                       (void **)&heaps[h])))
            return 5;
        UINT size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
        for (UINT i = 0; i < 2; ++i) {
            UINT start = i * (heap.NumDescriptors / 2);
            handles[h][i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heaps[h]);
            handles[h][i].ptr += (start + (h ? 1 : 2)) * size;
            if (!h && table_cbv)
                cb_cpu[i].ptr = handles[h][i].ptr + size;
            gpu_tables[h][i] = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[h]);
            gpu_tables[h][i].ptr += start * size;
        }
    }
    if (FAILED(buffer(dev, &upload, 0)) ||
#ifndef BLACK_LAB
        FAILED(buffer(dev, &read, 1)) ||
#endif
        !fill(upload))
        return 6;
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(quad), sizeof(quad[0])};
    D3D12_RESOURCE_DESC tex = image;
    tex.Width = tex.Height = 2;
    tex.Flags = D3D12_RESOURCE_FLAG_NONE;
    for (UINT i = 0; i < 2; ++i) {
        cb[i] = (D3D12_CONSTANT_BUFFER_VIEW_DESC){vb.BufferLocation + CB_BASE + CB_STRIDE * i, CB_STRIDE};
#ifdef BLACK_SPLIT
        UINT initial = i;
#else
        UINT initial = 1 - i;
#endif
        if (table_cbv)
            ID3D12Device_CreateConstantBufferView(dev, &cb[i], cb_cpu[initial]);
        tex.Format = i ? DXGI_FORMAT_B8G8R8A8_TYPELESS : formats[0];
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &tex, D3D12_RESOURCE_STATE_COPY_DEST,
                                                        NULL, &IID_ID3D12Resource, (void **)&src[i])))
            return 7;
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {(i + 1) * SLICE, {formats[i], 2, 2, 1, PITCH}}};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = src[i]};
#ifdef BLACK_EMPTY_SRV
        if (!i)
#endif
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
#ifdef BLACK_SAMPLE_STATE
        transition(list, src[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
#else
        transition(list, src[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
#endif
        D3D12_CPU_DESCRIPTOR_HANDLE unused = handles[0][i];
        unused.ptr -= ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        set_srv(dev, unused, src[i], i);
        set_srv(dev, handles[0][initial], src[i], i);
#ifdef BLACK_HEAP
        D3D12_SAMPLER_DESC sampler = {.AddressU = i ? D3D12_TEXTURE_ADDRESS_MODE_CLAMP : D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            .AddressV = point.AddressV, .AddressW = point.AddressW, .MaxAnisotropy = 1,
            .ComparisonFunc = point.ComparisonFunc, .MaxLOD = point.MaxLOD};
        ID3D12Device_CreateSampler(dev, &sampler, handles[1][i]);
#endif
    }
    ID3D12CommandList *cmd[] = {(ID3D12CommandList *)list};
#ifdef BLACK_LAB
#ifdef BLACK_IN_FLIGHT
    ID3D12CommandAllocator *alternate;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&alternate)))
        return 21;
#endif
    UINT serial = 0, events = 0;
    if (!submit_phase(queue, pool, list, fence, ++serial))
        return 15;
#endif
#ifdef BLACK_BENCH
    _Static_assert(BLACK_BENCH >= 2 && !(BLACK_BENCH & 1), "benchmark needs pairs of draws");
    LARGE_INTEGER freq, begin, finish;
#ifdef BLACK_BENCH_SPLIT
    LARGE_INTEGER recorded;
#endif
    if (!QueryPerformanceFrequency(&freq) || !freq.QuadPart)
        return 8;
    const UINT frames = 2;
#elif defined(BLACK_LAB) && defined(BLACK_FRAMES) && !defined(BLACK_EMBEDDED)
    _Static_assert(BLACK_FRAMES > 0 && BLACK_FRAMES <= 65535, "frame count outside probe range");
    const UINT frames = BLACK_FRAMES;
#elif defined(BLACK_PASSES) && !defined(BLACK_EMBEDDED)
    const UINT frames = 8;
#else
    const UINT frames = 1;
#endif
    for (UINT frame = 0; frame < frames; ++frame) {
#ifdef BLACK_PASSES
        const UINT swap = frame & 1;
#else
        const UINT swap = 0;
#endif
        UINT draws = 2;
        if (frame) {
#ifdef BLACK_IN_FLIGHT
            // Only the allocator from two frames ago needs to be idle.
            if (frame >= 2 && (FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial - 1, NULL)) ||
                               ID3D12Fence_GetCompletedValue(fence) < serial - 1))
                return 22;
            ID3D12CommandAllocator *old = pool;
            pool = alternate;
            alternate = old;
#endif
            if (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
                return 9;
#ifndef BLACK_LAB
            transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
#ifdef BLACK_PASSES
            transition(list, intermediate, INTERMEDIATE_READ,
                       D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
#ifdef BLACK_BENCH
            draws = BLACK_BENCH;
#endif
        }
#ifdef BLACK_LAB
#ifdef BLACK_FRAMES
        if (!read_pad(&events))
            return 19;
#endif
        target = targets[frame & 1];
        rtv = back[frame & 1];
#ifndef BLACK_PASSES
        first = rtv;
#endif
#ifndef BLACK_SPLIT
        transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
#endif
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetPipelineState(list, pso);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, NUM_HEAPS, heaps);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &first, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, first, clear, 0, NULL);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
#ifdef BLACK_BENCH
        if (frame && !QueryPerformanceCounter(&begin))
            return 8;
#endif
        for (UINT pass = 0; pass < draws; ++pass) {
            UINT side = pass & 1;
            UINT i = side ^ swap;
            D3D12_VIEWPORT vp = {side * 32, 0, 32, W, 0, 1};
            if (job.mode == OUTLINE) {
                vp = (D3D12_VIEWPORT){0, 0, W, W, 0, 1};
                D3D12_RECT half = {side * 32, 0, (side + 1) * 32, W};
                ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &half);
            }
            ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
            for (UINT h = 0; h < NUM_HEAPS; ++h)
                ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, h, gpu_tables[h][i]);
#ifdef BLACK_DXIL_SAMPLE
            for (UINT space = 0; space < 2; ++space)
                ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, NUM_HEAPS + space,
                                                                            cb[i ^ space].BufferLocation);
#endif
            if (root_cbv)
                ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, NUM_HEAPS, cb[i].BufferLocation);
            if (root_values)
                ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, NUM_HEAPS, 4, colors[i], 0);
            ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
        }
#ifdef BLACK_PASSES
        transition(list, intermediate, D3D12_RESOURCE_STATE_RENDER_TARGET, INTERMEDIATE_READ);
#ifdef BLACK_SPLIT
        if (!submit_phase(queue, pool, list, fence, ++serial))
            return 19;
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &sampled);
        apply_filter(list, table, frame);
        if (!submit_phase(queue, pool, list, fence, ++serial))
            return 20;
        transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
#endif
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &sampled);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, table);
#if defined(BLACK_FILTER) && !defined(BLACK_SPLIT)
        apply_filter(list, table, frame);
#endif
        ID3D12GraphicsCommandList_SetPipelineState(list, compose);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
        D3D12_VIEWPORT vp = {0, 0, W, W, 0, 1};
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
#ifdef BLACK_TILE_READ
        // Start with a texture already in shader-read layout. Only the
        // second draw in this pass samples the previous render target.
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, heaps);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, gpu_tables[0][swap]);
        ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &sampled);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, table);
#endif
        ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
#endif
#ifdef BLACK_LAB
        transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
#else
        transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = target};
        D3D12_TEXTURE_COPY_LOCATION to = {.pResource = read,
            .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {0, {formats[0], W, W, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
#endif
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 10;
#if defined(BLACK_BENCH) && defined(BLACK_BENCH_SPLIT)
        if (frame && !QueryPerformanceCounter(&recorded))
            return 8;
#endif
#ifndef BLACK_SPLIT
        // A recorded root table retains a GPU address. The descriptors are consumed at execution.
        if (!frame) {
            for (UINT i = 0; i < 2; ++i) {
                set_srv(dev, handles[0][i], src[i], i);
                if (table_cbv)
                    ID3D12Device_CreateConstantBufferView(dev, &cb[i], cb_cpu[i]);
            }
        }
#endif
#ifdef BLACK_SAMPLE_STALE
        ID3D12Resource *stale;
        tex.Format = formats[0];
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &gpu, 0, &tex,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, NULL, &IID_ID3D12Resource, (void **)&stale)))
            return 11;
        set_srv(dev, handles[0][0], stale, 0);
        ID3D12Resource_Release(stale);
#endif
#ifdef BLACK_EXPIRED_HEAP
        ID3D12DescriptorHeap_Release(heaps[0]);
#endif
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, cmd);
#ifdef BLACK_LAB
        ++serial;
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) ||
#ifndef BLACK_IN_FLIGHT
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
#endif
            FAILED(IDXGISwapChain1_Present(chain, 1, 0)))
            return 17;
#ifdef BLACK_IN_FLIGHT
        if (FAILED(ID3D12CommandQueue_Wait(queue, fence, serial)))
            return 24;
#endif
#else
        void *mapped;
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 1, NULL)) ||
            FAILED(ID3D12Resource_Map(read, 0, NULL, &mapped)))
            return 12;
#ifdef BLACK_BENCH
        if (frame && !QueryPerformanceCounter(&finish))
            return 8;
#endif
        UINT checked = verify(mapped, swap);
        ID3D12Resource_Unmap(read, 0, NULL);
        if (checked != W * W)
            return 0xee000000 | checked;
#endif
    }
#ifdef BLACK_PASSES
#ifdef BLACK_FILTER
#ifdef BLACK_REGIONS
    ID3D12DescriptorHeap_Release(clear_heap);
#endif
    ID3D12Resource_Release(filtered);
    ID3D12PipelineState_Release(filter);
    ID3D12RootSignature_Release(filter_root);
#endif
    ID3D12Resource_Release(intermediate);
    ID3D12PipelineState_Release(compose);
    ID3D12DescriptorHeap_Release(sampled);
#endif
#ifdef BLACK_IN_FLIGHT
    if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != serial)
        return 23;
    ID3D12CommandAllocator_Release(alternate);
#endif
    ID3D12Resource_Release(src[0]);
    ID3D12Resource_Release(src[1]);
    ID3D12Resource_Release(upload);
#ifdef BLACK_LAB
    UINT presented;
    if (FAILED(IDXGISwapChain1_GetLastPresentCount(chain, &presented)) || presented != frames)
        return 18;
    ID3D12Resource_Release(targets[0]);
    ID3D12Resource_Release(targets[1]);
    IDXGISwapChain1_Release(chain);
#else
    ID3D12Resource_Release(target);
    ID3D12Resource_Release(read);
#endif
    for (UINT h = 0; h < NUM_HEAPS; ++h)
        ID3D12DescriptorHeap_Release(heaps[h]);
    ID3D12DescriptorHeap_Release(views);
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
#ifdef BLACK_LAB
    return 0xd1400000 | (events << 16) | frames;
#elif defined(BLACK_BENCH)
    uint64_t elapsed = (uint64_t)(finish.QuadPart - begin.QuadPart) * 1000000 / freq.QuadPart;
#ifdef BLACK_BENCH_SPLIT
    uint64_t record = (uint64_t)(recorded.QuadPart - begin.QuadPart) * 1000000 / freq.QuadPart;
    if (record > elapsed || elapsed >= (1u << 24))
        return 8;
    return (0xd313ull << 48) | (record << 24) | elapsed;
#else
    return (0xd312ull << 48) | elapsed;
#endif
#else
    return 0xe0000000 | (frames * W * W);
#endif
}

#ifdef BLACK_RENDER_THREAD
uint64_t entry(void) {
    HANDLE worker = CreateThread(NULL, 0, render_thread, NULL, 0, NULL);
    DWORD code = 0;
    if (!worker || WaitForSingleObject(worker, INFINITE) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(worker, &code))
        return 31;
    CloseHandle(worker);
    return code;
}
#endif
