#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_5.h>
#include "lab12.h"
#elif defined(BLACK_LINEAR)
#ifdef BLACK_BUNDLE
#include "lab12.h"
#else
#include "cs_linear.h"
#endif
#elif defined(BLACK_WINDOW)
#include "cs_window.h"
#elif defined(BLACK_REDUCE)
#include "cs_reduce.h"
#elif defined(BLACK_TYPED)
#include "cs_typed.h"
#elif defined(BLACK_GRID)
#include "cs_grid.h"
#elif defined(BLACK_MASKED)
#include "cs_masked.h"
#elif defined(BLACK_QUAD)
#include "cs_quad.h"
#elif defined(BLACK_WAVE)
#include "cs_wave.h"
#elif defined(BLACK_WAVE_HEAP)
#include "cs_wave_heap.h"
#elif defined(BLACK_CONDITIONAL)
#include "cs_conditional.h"
#elif defined(BLACK_GUARDED)
#include "cs_guarded.h"
#endif
#ifdef BLACK_LINEAR
#define BLACK_SAMPLE
#define BLACK_SCALAR
#define SHADER cs_linear66
#elif defined(BLACK_WINDOW)
#define BLACK_SCALAR
#define SHADER cs_window66
#elif defined(BLACK_TYPED)
#ifndef BLACK_PAIR_MISMATCH
#define BLACK_PAIR
#endif
#define SHADER cs_typed66
#elif defined(BLACK_REDUCE)
#define BLACK_SAMPLE
#define SHADER cs_reduce66
#elif defined(BLACK_GRID)
#define BLACK_SAMPLE
#define SHADER cs_grid66
#elif defined(BLACK_MASKED)
#define BLACK_SAMPLE
#define SHADER cs_masked66
#elif defined(BLACK_QUAD)
#define BLACK_SAMPLE
#define SHADER cs_quad66
#elif defined(BLACK_WAVE)
#define BLACK_STATIC
#define SHADER cs_wave66
#elif defined(BLACK_WAVE_HEAP)
#define SHADER cs_wave_heap66
#elif defined(BLACK_CONDITIONAL)
#define BLACK_SAMPLE
#define SHADER cs_conditional66
#elif defined(BLACK_GUARDED)
#define SHADER cs_guarded66
#elif defined(BLACK_PAIR) || defined(BLACK_PAIR_MISMATCH)
#include "cs_pair.h"
#define SHADER cs_pair66
#elif defined(BLACK_SPACE)
#define BLACK_STATIC
#define BLACK_SCALAR
#include "cs_space.h"
#define SHADER cs_space66
#elif defined(BLACK_STATIC60)
#define BLACK_STATIC
#include "cs_static60.h"
#define SHADER cs_static6066
#elif defined(BLACK_STATIC)
#include "cs_static.h"
#define SHADER cs_static66
#elif defined(BLACK_EXTENT)
#define BLACK_SAMPLE
#include "cs_extent.h"
#define SHADER cs_extent66
#elif defined(BLACK_GROUP)
#include "cs_group.h"
#define SHADER cs_group66
#elif defined(BLACK_BRANCH)
#define BLACK_SAMPLE
#include "cs_branch.h"
#define SHADER cs_branch66
#elif defined(BLACK_SAMPLE)
#include "cs_sample.h"
#define SHADER cs_sample66
#elif defined(BLACK_SCALAR) || defined(BLACK_SCALAR_MISMATCH)
#include "cs_scalar.h"
#define SHADER cs_scalar66
#else
#include "cs_main.h"
#define SHADER cs_main66
#endif
#ifdef BLACK_PAIR
#define OUTPUT DXGI_FORMAT_R32G32_FLOAT
#elif defined(BLACK_SCALAR) || defined(BLACK_PAIR_MISMATCH)
#define OUTPUT DXGI_FORMAT_R32_FLOAT
#else
#define OUTPUT RGBA
#endif

#define RGBA DXGI_FORMAT_R8G8B8A8_UNORM
#define UAV D3D12_RESOURCE_STATE_UNORDERED_ACCESS
#define READ D3D12_RESOURCE_STATE_COPY_SOURCE
#if defined(BLACK_MASKED) || defined(BLACK_GRID) || defined(BLACK_LINEAR)
enum { RAW_WORDS = 32 };
#elif defined(BLACK_WINDOW)
enum { RAW_WORDS = 24 };
#elif defined(BLACK_REDUCE)
enum { RAW_WORDS = 14 };
#elif defined(BLACK_QUAD)
enum { RAW_WORDS = 25 };
#else
enum { RAW_WORDS = 13 };
#endif
enum { WIDTH = 64, HEIGHT = 32, PIXELS = WIDTH * HEIGHT, BYTES = PIXELS * 4,
       OUTPUT_BYTES = OUTPUT == DXGI_FORMAT_R32G32_FLOAT ? 2 * BYTES : BYTES,
       RAW_SLOT = 5, PREFIX = 4, UPLOAD = 512 };
#ifdef FULL_HEAPS
enum { VIEWS = 1000000, SAMPLERS = 2048 };
#else
enum { VIEWS = RAW_SLOT + 1, SAMPLERS = 2 };
#endif
#ifdef BLACK_REDUCE
enum { PASSES = 2 };
#else
enum { PASSES = 5 };
static const struct { UINT src, dst; } pairs[] = {{0, 0}, {1, 1}, {1, 0}, {0, 1}};
#endif
#ifdef BLACK_STATIC
#include "cs_empty.h"
#ifdef BLACK_SPACE
static const D3D12_DESCRIPTOR_RANGE input = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 2, 0};
static const D3D12_DESCRIPTOR_RANGE output = {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 3, 3, 0};
#else
static const D3D12_DESCRIPTOR_RANGE input = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_DESCRIPTOR_RANGE output = {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, 0};
#endif
static const D3D12_ROOT_PARAMETER params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &input}},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &output}},
#ifdef BLACK_SPACE
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 1, 1}},
#endif
};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    .NumParameters = sizeof(params) / sizeof(params[0]), .pParameters = params,
};
#else
static const D3D12_DESCRIPTOR_RANGE raw = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
static const D3D12_ROOT_PARAMETER params[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &raw}},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 1}},
};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    .NumParameters = 2, .pParameters = params,
#if defined(BLACK_SAMPLE) && !defined(BLACK_NO_SAMPLER_FLAG)
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
             D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED,
#else
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
#endif
};
#endif
#include "compute12_submit.h"
static ID3D12RootSignature *root;
static ID3D12PipelineState *pipeline;
static ID3D12DescriptorHeap *heap;
#ifdef BLACK_SAMPLE
static ID3D12DescriptorHeap *samplers;
#endif
static ID3D12Resource *src[2], *dst[2], *upload, *readback;

static HRESULT buffer(ID3D12Resource **res, int input) {
    D3D12_HEAP_PROPERTIES props = {.Type = input ? D3D12_HEAP_TYPE_UPLOAD : D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = input ? UPLOAD + 2 * BYTES : PASSES * OUTPUT_BYTES, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        input ? D3D12_RESOURCE_STATE_GENERIC_READ : D3D12_RESOURCE_STATE_COPY_DEST,
        NULL, &IID_ID3D12Resource, (void **)res);
}

static HRESULT texture(ID3D12Resource **res, int input) {
    D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = WIDTH, .Height = HEIGHT, .DepthOrArraySize = 1, .MipLevels = 1,
        .Format = input ? RGBA : OUTPUT, .SampleDesc = {1, 0},
        .Flags = input ? 0 : D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
#ifdef HEAP_LOD
    if (input)
        desc.MipLevels = 2;
#endif
#if defined(BLACK_SCALAR) || defined(BLACK_PAIR)
#ifdef BLACK_LINEAR
    if (!input)
        desc = (D3D12_RESOURCE_DESC){.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
            .Width = BYTES + 256, .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1,
            .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
#else
    if (res == &dst[1])
        desc.Flags |= D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
#endif
#endif
    return ID3D12Device_CreateCommittedResource(dev, &props, 0, &desc,
        input ? D3D12_RESOURCE_STATE_COPY_DEST : UAV, NULL, &IID_ID3D12Resource, (void **)res);
}

static void copy(ID3D12Resource *image, UINT offset, int input) {
    D3D12_TEXTURE_COPY_LOCATION linear = {.pResource = input ? upload : readback,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {offset, {input ? RGBA : OUTPUT, WIDTH, HEIGHT, 1, input ? WIDTH * 4 : OUTPUT_BYTES / HEIGHT}}};
    D3D12_TEXTURE_COPY_LOCATION tex = {.pResource = image, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, input ? &tex : &linear, 0, 0, 0,
                                                 input ? &linear : &tex, NULL);
#ifdef HEAP_LOD
    if (input) {
        tex.SubresourceIndex = 1;
        linear.PlacedFootprint.Footprint.Width /= 2;
        linear.PlacedFootprint.Footprint.Height /= 2;
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &tex, 0, 0, 0, &linear, NULL);
    }
#endif
}

static UINT pattern(UINT image, UINT pixel) {
    UINT x = pixel % WIDTH, y = pixel / WIDTH;
#ifdef BLACK_REDUCE
    if (image)
        return ((x * 3 + y * 7 + x * y) % 9 < 5) * 32;
    return (x + y) & 1;
#elif defined(BLACK_GRID)
    if (image)
        return ((x * y + x + 3 * y) & 7) * 32;
#endif
#if defined(BLACK_MASKED) || defined(BLACK_GRID)
    if (!image)
        return (x / 2 + y / 2) % 3 == 0 ? 0 : 1 + x + 4 * y;
#endif
    return (x * 3 + image * 59) | ((y * 5 + image * 83) << 8) |
           (((x * 7 + y * 3 + image * 13) & 255) << 16) | ((255 - x - y - image * 103) << 24);
}

#if defined(BLACK_GRID) || defined(BLACK_REDUCE)
static void gather(UINT taps[4], int left, int top, int wrap) {
    for (int i = 0; i < 16; i++) {
        int x = left + i % 4, y = top + i / 4;
        if (wrap)
            x = (x + WIDTH) % WIDTH;
        x = x < 0 ? 0 : x >= WIDTH ? WIDTH - 1 : x;
        y = y < 0 ? 0 : y >= HEIGHT ? HEIGHT - 1 : y;
        int lane = i & 4 ? (i & 1) : 3 - (i & 1);
        taps[lane] += pattern(1, x + y * WIDTH);
    }
}

static UINT grid_expected(UINT pass, UINT pixel) {
    int x = pixel % WIDTH, y = pixel / WIDTH;
    UINT taps[4] = {0};
#ifdef BLACK_REDUCE
    if (!pattern(0, pixel))
        return pass ? 0xff00ff00 : 0x00ff00ff;
    for (int lane = 0; lane < 4; lane++)
        gather(taps, x - 2 + (lane & 1), y - 2 + (lane >> 1), 0);
#else
    if (!pattern(0, pixel))
        return 0x00ff00ff;
    gather(taps, x - 1 + 2 * pass, y - 1, pass & 1);
#endif
    UINT result = 0;
    for (UINT j = 0; j < 4; j++) {
        UINT sum = taps[j] + taps[(j + 1) % 4] + 2 * taps[(j + 2) % 4] + 4 * taps[(j + 3) % 4];
        UINT channel = j;
#ifdef BLACK_REDUCE
        if (pass)
            channel = 3 - channel;
#endif
        result |= (sum / 32) << (8 * channel);
    }
    return result;
}
#endif

#ifdef BLACK_WINDOW
static const UINT extents[4][2] = {{64, 32}, {32, 16}, {16, 8}, {96, 48}};
static float window_expected(UINT pass, UINT pixel) {
    UINT x = pixel % WIDTH, y = pixel / WIDTH;
    UINT w = extents[pass][0], h = extents[pass][1], best = 0;
    for (UINT u = x * w / WIDTH; u <= ((x + 1) * w + WIDTH - 1) / WIDTH && u < WIDTH; ++u) {
        for (UINT v = y * h / HEIGHT; v <= ((y + 1) * h + HEIGHT - 1) / HEIGHT && v < HEIGHT; ++v) {
            UINT value = pattern(pairs[pass].src, v * WIDTH + u) & 255;
            if (value > best) best = value;
        }
    }
    return best / 255.0f;
}
#endif

static int prepare(void) {
    if (FAILED(buffer(&upload, 1)) || FAILED(buffer(&readback, 0)))
        return 0;
    UINT *data;
    const D3D12_RANGE empty = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &empty, (void **)&data)))
        return 0;
    for (UINT i = 0; i < UPLOAD / 4; i++)
        data[i] = 99;
    UINT *indices = data + PREFIX;
#ifdef BLACK_LINEAR
    for (UINT i = 0; i < 4; ++i) {
        UINT *record = indices + 8 * i;
        record[0] = 1 + pairs[i].src;
        record[1] = i & 1;
        record[2] = 3 + pairs[i].dst;
        record[4] = WIDTH;
        record[5] = HEIGHT;
        record[6] = 0x3c800000;
        record[7] = 0x3d000000;
    }
#ifdef BLACK_OVERRUN
    indices[5] = HEIGHT + 1;
#endif
#elif defined(BLACK_WINDOW)
    for (UINT i = 0; i < 4; ++i) {
        UINT *record = indices + 6 * i;
        record[0] = 1 + pairs[i].src;
        record[1] = 3 + pairs[i].dst;
        record[2] = 0x3c800000;
        record[3] = 0x3d000000;
        for (int axis = 0; axis < 2; ++axis) {
            union { UINT u; float f; } value = {.f = (float)extents[i][axis]};
            record[4 + axis] = value.u;
        }
#ifdef BLACK_WINDOW_BAD
        if (i == 3) record[4] = 0x44800000;
#endif
    }
#elif defined(BLACK_REDUCE)
    indices[0] = 1;
    indices[1] = 2;
    indices[2] = 0;
    indices[4] = 0x3c000000; // 1 / 128
    indices[5] = 0x3c800000; // 1 / 64
    indices[8] = indices[10] = 0x3f800000;
    indices[9] = indices[11] = 0;
    indices[12] = 3;
    indices[13] = 4;
#else
    for (UINT i = 0; i < 4; i++) {
#if defined(BLACK_MASKED) || defined(BLACK_GRID)
        union { float f; UINT u; } bias = {.f = 2.0f * i / WIDTH};
        UINT *record = indices + i * 8;
        record[0] = 1;
        record[1] = 2;
        record[2] = 3 + pairs[i].dst;
        record[3] = i & 1;
        record[4] = 0x3c800000; // 1 / 64
        record[5] = 0x3d000000; // 1 / 32
        record[6] = bias.u;
        record[7] = 0;
#ifdef BLACK_BAD_TEXTURE
        if (i == 3)
            record[1] = RAW_SLOT + 1;
#endif
#else
#ifdef FULL_HEAPS
        indices[i + 1] = pairs[i].src * (VIEWS - 1);
#else
        indices[i + 1] = 1 + pairs[i].src;
#endif
#ifdef BLACK_SAMPLE
        indices[i + 5] = (i & 1) * (SAMPLERS - 1);
#ifdef BLACK_BAD_SAMPLER
        if (i == 3)
            indices[i + 5] = 2;
#endif
#endif
        indices[i + 9] = 3 + pairs[i].dst;
#ifdef BLACK_QUAD
        indices[i + 13] = 2 - pairs[i].src;
        indices[i + 17] = 1 + (i & 1);
#ifdef BLACK_BAD_TEXTURE
        if (i == 3)
            indices[i + 17] = RAW_SLOT + 1;
#endif
        indices[i + 21] = 7 + i;
#endif
#endif
    }
#ifdef BLACK_HEAP_OFFSET
    indices[5] = 1;
    indices[RAW_WORDS] = 4; // Valid descriptor index just outside the raw view.
#elif defined(BLACK_HEAP_VIEW)
    indices[12] = 1;
#elif defined(BLACK_HEAP_INDEX)
    indices[12] = RAW_SLOT + 1;
#endif
#endif
    for (UINT i = 0; i < 2 * PIXELS; i++)
        data[UPLOAD / 4 + i] = pattern(i / PIXELS, i % PIXELS);
    ID3D12Resource_Unmap(upload, 0, NULL);

    UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CPU_DESCRIPTOR_HANDLE base = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    for (UINT i = 0; i < 2; i++) {
        if (FAILED(texture(&src[i], 1)) || FAILED(texture(&dst[i], 0)))
            return 0;
        copy(src[i], UPLOAD + i * BYTES, 1);
        transition(src[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        D3D12_CPU_DESCRIPTOR_HANDLE slot = {base.ptr + (1 + i) * stride};
#ifdef HEAP_LOD
        D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = RGBA, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Texture2D = {.MipLevels = 2, .ResourceMinLODClamp = (float)i}};
        ID3D12Device_CreateShaderResourceView(dev, src[i], &view, slot);
#else
        ID3D12Device_CreateShaderResourceView(dev, src[i], NULL, slot);
#endif
        slot.ptr += 2 * stride;
#ifdef BLACK_LINEAR
        D3D12_UNORDERED_ACCESS_VIEW_DESC typed = {.Format = OUTPUT,
            .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer = {.FirstElement = 64, .NumElements = PIXELS}};
#ifdef BLACK_WRONG_VIEW
        typed.Format = DXGI_FORMAT_UNKNOWN;
        typed.Buffer.StructureByteStride = 4;
#endif
#ifdef BLACK_HALF_VIEW
        // A RWBuffer<float> takes any float format and the view converts.
        typed.Format = DXGI_FORMAT_R16_FLOAT;
        typed.Buffer.FirstElement = 128;
#endif
        ID3D12Device_CreateUnorderedAccessView(dev, dst[i], NULL, &typed, slot);
#else
        ID3D12Device_CreateUnorderedAccessView(dev, dst[i], NULL, NULL, slot);
#endif
    }
#ifdef FULL_HEAPS
    for (UINT i = 0; i < VIEWS; i++) {
        if (i >= 3 && i <= RAW_SLOT)
            continue;
        D3D12_CPU_DESCRIPTOR_HANDLE slot = {base.ptr + i * stride};
        ID3D12Device_CreateShaderResourceView(dev, src[i == VIEWS - 1], NULL, slot);
    }
#endif
#ifdef BLACK_HEAP_OFFSET
    // A load outside the raw view reads zero, so the last write goes to this null view.
    D3D12_UNORDERED_ACCESS_VIEW_DESC none = {.Format = OUTPUT, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D};
    ID3D12Device_CreateUnorderedAccessView(dev, NULL, NULL, &none, base);
#endif
#ifndef BLACK_STATIC
    D3D12_SHADER_RESOURCE_VIEW_DESC view = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = PREFIX, .NumElements = RAW_WORDS, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    base.ptr += RAW_SLOT * stride;
    ID3D12Device_CreateShaderResourceView(dev, upload, &view, base);
    D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
    table.ptr += RAW_SLOT * stride;
#endif
#ifdef BLACK_SAMPLE
    D3D12_DESCRIPTOR_HEAP_DESC states = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
        .NumDescriptors = SAMPLERS, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &states, &IID_ID3D12DescriptorHeap,
                                                 (void **)&samplers)))
        return 0;
    D3D12_CPU_DESCRIPTOR_HANDLE sampler = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(samplers);
    for (UINT i = 0; i < SAMPLERS; ++i) {
        D3D12_SAMPLER_DESC desc = {.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT,
            .AddressU = i == SAMPLERS - 1 ? D3D12_TEXTURE_ADDRESS_MODE_WRAP : D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = D3D12_FLOAT32_MAX};
        ID3D12Device_CreateSampler(dev, &desc, sampler);
        sampler.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, states.Type);
    }
#ifdef BLACK_SPLIT_LINEAR
    if (!submit(1) || FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, pipeline)))
        return 0;
    ID3D12Fence_Release(fence);
    if (FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 0;
#endif
    ID3D12DescriptorHeap *heaps[] = {heap, samplers};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
#else
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heap);
#endif
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
#ifndef BLACK_STATIC
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, table);
#endif
    return 1;
}

static UINT run(void) {
#ifdef BLACK_REDUCE
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, 0, 0);
    ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 4, HEIGHT / 4, 1);
    for (UINT i = 0; i < PASSES; i++) {
        ID3D12Resource *result = dst[i];
#else
    for (UINT i = 0; i < PASSES; i++) {
#ifdef BLACK_STATIC
        UINT stride = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        D3D12_GPU_DESCRIPTOR_HANDLE base = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap);
        D3D12_GPU_DESCRIPTOR_HANDLE in = {base.ptr + (1 + pairs[i % 4].src) * stride};
        D3D12_GPU_DESCRIPTOR_HANDLE out = {base.ptr + (3 + pairs[i % 4].dst) * stride};
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, in);
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 1, out);
#ifdef BLACK_SPACE
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 2, 0x40800000, 0);
#endif
#else
#if defined(BLACK_MASKED) || defined(BLACK_GRID) || defined(BLACK_LINEAR)
        UINT offset = (i % 4) * 32;
#ifdef BLACK_MASKED
        ID3D12Resource *target = dst[pairs[i % 4].dst];
        transition(target, UAV, D3D12_RESOURCE_STATE_COPY_DEST);
        copy(target, UPLOAD + (i % 4 != 3) * BYTES, 1);
        transition(target, D3D12_RESOURCE_STATE_COPY_DEST, UAV);
#endif
#else
#ifdef BLACK_WINDOW
        UINT offset = (i % 4) * 24;
#else
        UINT offset = (i % 4) * 4;
#endif
#endif
#ifdef BLACK_HEAP_OFFSET
        if (i == 3) offset = 16;
#elif defined(BLACK_HEAP_ALIGNMENT)
        if (i == 3) offset = 2;
#endif
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstant(list, 1, offset, 0);
#endif
#ifdef BLACK_LINEAR
#ifdef BLACK_SPLIT_LINEAR
        if (i == 3) {
            transition(src[0], D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
            copy(src[0], UPLOAD + BYTES, 1);
            transition(src[0], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        }
#endif
        ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8 + 1, HEIGHT / 4 + 1, 1);
#elif defined(BLACK_TYPED)
        ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8 + 1, HEIGHT / 8 + 1, 1);
        D3D12_RESOURCE_BARRIER order = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &order);
        ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8 + 1, HEIGHT / 8 + 1, 1);
#elif defined(BLACK_QUAD)
        ID3D12GraphicsCommandList_Dispatch(list, (WIDTH + BLACK_QUAD_X - 1) / BLACK_QUAD_X, HEIGHT / BLACK_QUAD_Y, 1);
#elif defined(BLACK_EXTENT) || defined(BLACK_GUARDED) || defined(BLACK_CONDITIONAL)
        ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8 + 1, HEIGHT / 8 + 1, 1);
#else
        ID3D12GraphicsCommandList_Dispatch(list, WIDTH / 8, HEIGHT / 8, 1);
#endif
        ID3D12Resource *result = dst[pairs[i % 4].dst];
#endif
        transition(result, UAV, READ);
#ifdef BLACK_LINEAR
        ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, i * BYTES, result, 256, BYTES);
#else
        copy(result, i * OUTPUT_BYTES, 0);
#endif
        transition(result, READ, UAV);
    }
    UINT *data;
    if (!submit(1) || FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&data)))
        return 6;
    UINT result = (OUTPUT == RGBA ? 0xc5660000u : 0xc5410000u) | (PASSES * PIXELS);
    for (UINT i = 0; i < PASSES * PIXELS; i++) {
        UINT pixel = i % PIXELS;
#ifdef BLACK_GROUP
        UINT x = pixel % WIDTH, y = pixel / WIDTH;
        pixel = (y / 8 * 8 + x % 8) * WIDTH + (x / 8 * 8 + y % 8);
#endif
#if defined(BLACK_SAMPLE) && !defined(BLACK_QUAD) && !defined(BLACK_MASKED) && !defined(BLACK_GRID) && !defined(BLACK_REDUCE) && !defined(BLACK_LINEAR)
        if (pixel % WIDTH != WIDTH - 1)
            ++pixel;
        else if ((i / PIXELS) & 1)
            pixel -= WIDTH - 1;
#endif
#if defined(BLACK_GRID) || defined(BLACK_REDUCE)
        if (data[i] != grid_expected((i / PIXELS) % 4, pixel)) {
#elif defined(BLACK_WINDOW)
        float expected = window_expected((i / PIXELS) % 4, pixel);
        union { UINT bits; float value; } got = {.bits = data[i]};
        if (!(got.value >= expected - 0.00001f && got.value <= expected + 0.00001f)) {
#elif defined(BLACK_MASKED)
        UINT pass = (i / PIXELS) % 4;
        UINT x = (pixel % WIDTH & ~1u) + 2 * pass, y = (pixel / WIDTH | 1);
        if (x >= WIDTH)
            x = pass & 1 ? x % WIDTH : WIDTH - 1;
        UINT mask = pattern(0, x + WIDTH * y);
        UINT other = PIXELS - 1 - pixel;
        UINT expected = mask ? (pattern(1, other ^ 1) & 255) |
                               (pattern(1, other ^ WIDTH) & 0xff00) |
                               (pattern(1, other ^ WIDTH ^ 1) & 0xff0000) | (mask << 24)
                             : pattern(pass != 3, pixel);
        if (data[i] != expected) {
#elif defined(BLACK_QUAD)
        UINT pass = (i / PIXELS) % 4, row = BLACK_QUAD_Y == 1 ? 2 : WIDTH, diagonal = pixel ^ row ^ 1;
        UINT alpha = (diagonal + 7 + pass + (pass < 3 ? 8 + pass : 0)) & 255;
        UINT expected = (pattern(pairs[pass].src, pixel ^ 1) & 255) |
                        ((pattern(1 - pairs[pass].src, (pixel ^ row) / WIDTH) & 255) << 8) |
                        (pattern(pass & 1, diagonal) & 0xff0000) | (alpha << 24);
        if (data[i] != expected) {
#else
#ifdef BLACK_GUARDED
        UINT pass = (i / PIXELS) % 4, delta = 0;
        for (UINT k = pass; k < 4; ++k)
            delta += (3 + pairs[k].dst) << (k - pass);
        UINT v = pixel < WIDTH || pixel % WIDTH + delta >= WIDTH ? 0 :
                 pattern(pairs[pass].src, pixel - WIDTH + delta);
#else
        UINT image = pairs[(i / PIXELS) % 4].src;
#ifdef BLACK_HEAP_OFFSET
        if (i / PIXELS == 3)
            image = pairs[1].src; // What the second pass left there.
#elif defined(BLACK_HEAP_ALIGNMENT) || defined(BLACK_HEAP_INDEX) || defined(BLACK_HEAP_VIEW) || defined(BLACK_BAD_SAMPLER)
        // Direct3D does not say what this pass writes. It must not disturb the others.
        if (i / PIXELS == 3)
            continue;
#endif
        UINT v = pattern(image, pixel);
#ifdef HEAP_LOD
        // Mip one holds the top left quarter of the upload, with the same pitch.
        if (image)
            v = pattern(image, pixel % WIDTH / 2 + pixel / WIDTH / 2 * WIDTH);
#endif
#ifdef BLACK_SPLIT_LINEAR
        if (i / PIXELS >= 3)
            v = pattern(1, pixel);
#endif
#endif
#ifdef BLACK_PAIR
#ifdef BLACK_TYPED
        UINT x = pixel % WIDTH, y = pixel / WIDTH, pass = i / PIXELS;
        float red = 0, green = 0;
        for (UINT k = 0; k <= pass; ++k) {
            UINT j = k % 4;
            if (pairs[j].dst != pairs[pass % 4].dst)
                continue;
            for (UINT n = 0; n < 2; ++n) {
                if (x < 3 + pairs[j].dst || y < (j < 3 ? 3 + pairs[j + 1].dst : 0) || x >= 62 || y >= 30) {
                    red = green = 0;
                    continue;
                }
                if (x >= 60)
                    red = green = 0;
                if (red < 2) {
                    UINT color = k == pass ? v : pattern(pairs[j].src, pixel);
                    red += 1.0f + (color & 255) / 255.0f;
                    green += 1.0f;
                }
            }
        }
#else
        float red = (v & 255) * (4.0f / 255) - 2.0f;
        float green = 3.0f - ((v >> 8) & 255) * (8.0f / 255);
#endif
        union { UINT bits; float value; } r = {.bits = data[2 * i]}, g = {.bits = data[2 * i + 1]};
        if (!(r.value >= red - 0.00001f && r.value <= red + 0.00001f &&
              g.value >= green - 0.00001f && g.value <= green + 0.00001f)) {
#elif defined(BLACK_SCALAR)
#ifdef BLACK_LINEAR
        float expected = 1.0f - (v & 255) * (2.0f / 255);
#else
        float expected = (v & 255) * (4.0f / 255) - 2.0f;
#endif
#ifdef BLACK_HALF_VIEW
        const UINT half = ((const USHORT *)(data + i / PIXELS * PIXELS))[pixel];
        union { UINT bits; float value; } got = {.bits = (half & 0x8000) << 16 | ((half & 0x7fff) + (112 << 10)) << 13};
        if (!(got.value >= expected - 0.001f && got.value <= expected + 0.001f)) {
#else
        union { UINT bits; float value; } got = {.bits = data[i]};
        if (!(got.value >= expected - 0.00001f && got.value <= expected + 0.00001f)) {
#endif
#elif defined(BLACK_PAIR_MISMATCH) && !defined(BLACK_TYPED)
        // The view keeps the component that it has.
        float expected = (v & 255) * (4.0f / 255) - 2.0f;
        union { UINT bits; float value; } got = {.bits = data[i]};
        if (!(got.value >= expected - 0.00001f && got.value <= expected + 0.00001f)) {
#elif defined(BLACK_SCALAR_MISMATCH)
        // A typed store repeats a scalar in every component, and UNORM saturates it.
        int level = (int)(v & 255) * 4 - 510;
        UINT expected = (level < 0 ? 0 : level > 255 ? 255 : (UINT)level) * 0x01010101u;
        if (data[i] != expected) {
#else
        UINT expected = (v & 0xff00ff00u) | ((v & 255) << 16) | ((v >> 16) & 255);
#ifdef BLACK_CONDITIONAL
        if ((i / PIXELS) % 4 >= 2)
            expected = v;
#endif
#ifdef BLACK_BRANCH
        UINT original = i % PIXELS;
        if (original % WIDTH < 32) {
            UINT image = pairs[(i / PIXELS) % 4].src;
            UINT red = pattern(image, 2 * (original / WIDTH) + 1) & 255;
            expected = (pattern(image, original) & ~0xff00u) | (red << 8);
        }
#endif
        if (data[i] != expected) {
#endif
#endif
            result = 0xee000000u | i;
            break;
        }
    }
    const D3D12_RANGE empty = {0, 0};
    ID3D12Resource_Unmap(readback, 0, &empty);
    return result;
}

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC q = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3DBlob *blob;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &q, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, q.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    ID3D10Blob_Release(blob);
#ifdef BLACK_REMOTE_BLIT
    if (!open_display())
        return 3;
#endif
    D3D12_COMPUTE_PIPELINE_STATE_DESC state = {.pRootSignature = root, .CS = {SHADER, sizeof(SHADER)}};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        .NumDescriptors = VIEWS, .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &state, &IID_ID3D12PipelineState,
                                                       (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, q.Type, pool, pipeline,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
        return 4;
    if (!prepare())
        return 5;
#ifdef BLACK_STATIC
    ID3D12PipelineState *empty;
    state.CS = (D3D12_SHADER_BYTECODE){cs_empty66, sizeof(cs_empty66)};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &state, &IID_ID3D12PipelineState,
                                                       (void **)&empty)))
        return 8;
    ID3D12GraphicsCommandList_SetPipelineState(list, empty);
    ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
#endif
    UINT result = run();
#ifdef FULL_HEAPS
    D3D12_FEATURE_DATA_D3D12_OPTIONS options;
    if (result == 0xc5662800 && (FAILED(ID3D12Device_CheckFeatureSupport(dev,
        D3D12_FEATURE_D3D12_OPTIONS, &options, sizeof(options))) ||
        options.ResourceBindingTier < D3D12_RESOURCE_BINDING_TIER_2))
        return 9;
#endif
#ifdef BLACK_STATIC
    ID3D12PipelineState_Release(empty);
#endif
#ifdef BLACK_REMOTE_BLIT
    if (!present())
        return 7;
#endif
    ID3D12GraphicsCommandList_Release(list);
#ifdef BLACK_SAMPLE
    ID3D12DescriptorHeap_Release(samplers);
#endif
    ID3D12DescriptorHeap_Release(heap);
    for (UINT i = 0; i < 2; i++) {
        ID3D12Resource_Release(src[i]);
        ID3D12Resource_Release(dst[i]);
    }
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
