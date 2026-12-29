#if defined(BLACK_INVALID_INDEX) || defined(BLACK_IA_OOB)
// Direct3D 12 reads zero past the end of a vertex view, so the last index of a
// second triangle collapses it. The vertex that follows the view would show it.
#define BLACK_HIDDEN_VERTEX
enum { COUNT = 6 };
#else
enum { COUNT = 3 };
#endif
#include "pipeline12.h"
#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_4.h>
#endif
#ifdef BLACK_LOOPS
#include "count_ps.h"
#include "early_ps.h"
#elif defined(BLACK_HALF)
#include "half_vs.h"
#include "half_ps.h"
#elif defined(BLACK_MATH)
#include "math_ps.h"
#elif defined(BLACK_ANGLES)
#include "angles_ps.h"
#elif defined(BLACK_CAST)
#include "cast_vs.h"
#include "branch_ps.h"
#elif defined(BLACK_SELECT)
#include "choose_vs.h"
#include "choose_ps.h"
#elif defined(BLACK_CUTOUT)
#include "cutout.h"
#elif defined(BLACK_TABLE)
#include "table_ps.h"
#elif defined(BLACK_GRADIENTS)
#include "gradients.h"
#elif defined(BLACK_SCREEN)
#include "screen.h"
#endif

_Static_assert(sizeof(D3D12_GRAPHICS_PIPELINE_STATE_DESC) == 656 &&
                   offsetof(D3D12_GRAPHICS_PIPELINE_STATE_DESC, SampleMask) == 448 &&
                   offsetof(D3D12_GRAPHICS_PIPELINE_STATE_DESC, InputLayout) == 552 &&
                   offsetof(D3D12_GRAPHICS_PIPELINE_STATE_DESC, RTVFormats) == 580 &&
                   sizeof(D3D12_VERTEX_BUFFER_VIEW) == 16 && sizeof(D3D12_INDEX_BUFFER_VIEW) == 16,
               "D3D12 pipeline ABI");
_Static_assert(offsetof(ID3D12DeviceVtbl, CreateGraphicsPipelineState) == 10 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, DrawInstanced) == 12 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, DrawIndexedInstanced) == 13 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, IASetVertexBuffers) == 44 * 8,
               "D3D12 pipeline slots");

enum { WIDTH = 128, HEIGHT = 96, OFFSET = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT };
static const D3D12_RESOURCE_DESC target_desc = {
    .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    .Width = WIDTH,
    .Height = HEIGHT,
    .DepthOrArraySize = 1,
    .MipLevels = 1,
    .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
    .SampleDesc = {1, 0},
    .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
};
#ifndef BLACK_REMOTE_BLIT
static const D3D12_HEAP_PROPERTIES local = {
    .Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1};
#endif
#ifdef BLACK_DEFAULT_IA
#include "ia12.h"
#endif
static const D3D12_HEAP_PROPERTIES host = {
    .Type = D3D12_HEAP_TYPE_READBACK, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_HEAP_PROPERTIES writer = {
    .Type = D3D12_HEAP_TYPE_UPLOAD, .CreationNodeMask = 1, .VisibleNodeMask = 1};
static const D3D12_COMMAND_QUEUE_DESC queue_desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
static const D3D12_DESCRIPTOR_HEAP_DESC heap_desc = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                                     .NumDescriptors = 2};

static const D3D12_RECT scissors[] = {{0, 0, 51, HEIGHT}, {51, 0, 80, HEIGHT}, {80, 0, WIDTH, HEIGHT}};
static const D3D12_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
#ifdef BLACK_OOB
// No instance has this color, so a missing draw does not look like a black one.
static const float black[4] = {1, 0, 0, 1};
#else
static const float black[4] = {0, 0, 0, 1};
#endif

#ifdef BLACK_INDIRECT_DRAW
#ifdef BLACK_INDIRECT_INDEXED
typedef D3D12_DRAW_INDEXED_ARGUMENTS DrawArgs;
static const D3D12_INDIRECT_ARGUMENT_DESC draw = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED};
static const DrawArgs decoy = {3, 1, 1, -2, 0};
static const DrawArgs triangle = {3, 1, 1, -1, 0};
#else
typedef D3D12_DRAW_ARGUMENTS DrawArgs;
static const D3D12_INDIRECT_ARGUMENT_DESC draw = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
static const DrawArgs decoy = {3, 1, 0, 0};
static const DrawArgs triangle = {3, 1, 1, 0};
#endif
typedef struct {
    DrawArgs draw, padding;
} DrawRecord;
enum { ARG_OFFSET = 20, COUNT_OFFSET = 12 };

static int write_draws(ID3D12Resource *args, ID3D12Resource *counts, UINT count) {
    const D3D12_RANGE none = {0, 0};
    const D3D12_RANGE records = {ARG_OFFSET, ARG_OFFSET + 4 * sizeof(DrawRecord)};
    const D3D12_RANGE numbers = {0, COUNT_OFFSET + sizeof(UINT)};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(args, 0, &none, &mapped)))
        return 0;
    DrawRecord *draws = (DrawRecord *)((BYTE *)mapped + ARG_OFFSET);
    // The second record must overwrite the first. The count must exclude the fourth.
    for (unsigned i = 0; i < 4; ++i) {
        draws[i].draw = count && (i == 1 || i == 2) ? triangle : decoy;
        draws[i].padding = decoy;
    }
    ID3D12Resource_Unmap(args, 0, &records);
    if (FAILED(ID3D12Resource_Map(counts, 0, &none, &mapped)))
        return 0;
    *(UINT *)mapped = 0;
    *(UINT *)((BYTE *)mapped + COUNT_OFFSET) = count;
    ID3D12Resource_Unmap(counts, 0, &numbers);
    return 1;
}
#endif

static inline int channel(int actual, int numerator, int instances) {
#ifdef BLACK_BLEND12
    int expected = (numerator * 255 + 4608) / 9216;
    if (instances == 2)
        expected = (numerator * 255 + expected * 4608 + 4608) / 9216;
#else
    (void)instances;
    int expected = (numerator * 255 + 2304) / 4608;
#endif
    return actual >= expected - 1 && actual <= expected + 1;
}

#ifdef BLACK_HALF
static int math_pixel(const BYTE *p, int r, int g, int b) {
    float z = b / 576.0f;
    int red = (int)(8 * __builtin_sqrtf((float)(r * r + g * g)) + 0.5f);
    int green = (int)(4608 / __builtin_sqrtf(1 + z * z) + 0.5f);
    return channel(p[0], red, 1) && channel(p[1], green, 1) && channel(p[2], 8 * b, 1);
}
#elif defined(BLACK_ANGLES)
static float arcsine(float x) {
    float t = x * x;
    return x * (1 + t * (1.0f/6 + t * (3.0f/40 + t * (5.0f/112 + t * 35.0f/1152))));
}

static int math_pixel(const BYTE *p, int r, int g, int b) {
    // All arguments are in [-0.5, 0.5]. The series error is below 0.05 UNORM8.
    float x = (r - b) / 1152.0f, y = g / 576.0f - 0.5f, z = b / 1152.0f;
    float t = x * x, u = z * z;
    float tan_x = x * (1 + t * (1.0f/3 + t * (2.0f/15 + t * 17.0f/315)));
    float tanh_x = x * (1 - t * (1.0f/3 - t * (2.0f/15 - t * 17.0f/315)));
    float sinh_x = x * (1 + t * (1.0f/6 + t/120));
    float cosh_z = 1 + u * (0.5f + u * (1.0f/24 + u/720));
    int red = (int)(2304.5f + 2304 * tan_x + 1152 * sinh_x);
    int green = (int)(0.5f + 1728 * (1.570796327f - arcsine(y)) + 576 * tanh_x);
    int blue = (int)(0.5f + 1728 * cosh_z + 2304 * arcsine(z));
    return channel(p[0], red, 1) && channel(p[1], green, 1) && channel(p[2], blue, 1);
}
#elif defined(BLACK_MATH)
static int math_pixel(const BYTE *p, int r, int g, int b) {
    // For angles in [-1, 1.5], the omitted sine terms contribute less than 0.001 UNORM8.
    float x = (-2 * r + g + 3 * b) / 1152.0f;
    float z = x * x;
    float s = x * (1 - z * (1.0f/6 - z * (1.0f/120 - z * (1.0f/5040 - z/362880))));
    int red = (int)(2304.5f + 3456 * s);
    int green = (16 * g + 3456) % 4608;
    int blue = 8 * (r < b ? b - r : r - b);
    return channel(p[0], red < 0 ? 0 : red > 4608 ? 4608 : red, 1) && channel(p[1], green, 1) &&
           channel(p[2], blue < 576 ? 576 : blue > 2880 ? 2880 : blue, 1);
}
#endif

uint64_t entry(void) {
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *allocator;
    ID3D12GraphicsCommandList *list;
    ID3D12DescriptorHeap *heap;
    ID3D12Resource *target, *readback, *upload;
    ID3D12Fence *fence;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)))
        return 1;
    if (FAILED(ID3D12Device_CreateCommandQueue(device, &queue_desc, &IID_ID3D12CommandQueue,
                                               (void **)&queue)))
        return 2;
    if (FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   &IID_ID3D12CommandAllocator, (void **)&allocator)))
        return 3;
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *scaled, *linear;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 16;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
#ifdef BLACK_LOOPS
    desc.PS = (D3D12_SHADER_BYTECODE){count_ps66, sizeof(count_ps66)};
#endif
#ifdef BLACK_BLEND12
    D3D12_RENDER_TARGET_BLEND_DESC *rt = &desc.BlendState.RenderTarget[0];
    desc.BlendState.IndependentBlendEnable = TRUE;
    rt->BlendEnable = TRUE;
    rt->SrcBlend = D3D12_BLEND_SRC_ALPHA;
    rt->DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
    rt->SrcBlendAlpha = D3D12_BLEND_ZERO;
    rt->DestBlendAlpha = D3D12_BLEND_ONE;
#endif
    desc.InputLayout.NumElements = 1;
    scaled = (ID3D12PipelineState *)(uintptr_t)1;
    if (SUCCEEDED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                           (void **)&scaled)) ||
        scaled)
        return 17;
#ifdef BLACK_HALF
    D3D12_INPUT_ELEMENT_DESC packed[] = {input[0], input[1], input[1]};
    packed[1].Format = DXGI_FORMAT_R32G32_UINT;
    packed[2].SemanticName = "TEXCOORD";
    packed[2].Format = DXGI_FORMAT_R32_UINT;
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){packed, 3};
    desc.VS = (D3D12_SHADER_BYTECODE){half_vs66, sizeof(half_vs66)};
#else
    desc.InputLayout.NumElements = 2;
#endif
    if (ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState, NULL) !=
            S_FALSE ||
        FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&scaled)))
        return 18;
#ifdef BLACK_INSTANCES
    D3D12_INPUT_ELEMENT_DESC split[] = {input[0], input[1]};
    split[1].InputSlot = 1;
    split[1].AlignedByteOffset = 0;
    split[1].InputSlotClass = D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA;
#ifndef BLACK_STEP
#define BLACK_STEP 1
#endif
    split[1].InstanceDataStepRate = BLACK_STEP;
    desc.InputLayout.pInputElementDescs = split;
    desc.VS = (D3D12_SHADER_BYTECODE){instance_vs, sizeof(instance_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){instance_ps, sizeof(instance_ps)};
    D3D12_INPUT_ELEMENT_DESC saved = split[0];
    split[0].InputSlot = 1;
    split[0].InputSlotClass = D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA;
    split[0].InstanceDataStepRate = BLACK_STEP + 1;
    linear = scaled;
    if (ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                  (void **)&linear) != E_INVALIDARG || linear)
        return 40;
    split[0] = saved;
#elif defined(BLACK_REGISTERS66)
#include "registers_vs.h"
#include "registers_ps.h"
    D3D12_INPUT_ELEMENT_DESC attrs[31];
    attrs[0] = input[0];
    for (UINT i = 1; i < 31; ++i) {
        attrs[i] = input[1];
        attrs[i].SemanticIndex = i - 1;
        attrs[i].AlignedByteOffset = 16;
    }
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){attrs, 31};
    desc.VS = (D3D12_SHADER_BYTECODE){registers_vs66, sizeof(registers_vs66)};
    desc.PS = (D3D12_SHADER_BYTECODE){registers_ps66, sizeof(registers_ps66)};
#elif defined(BLACK_REGISTERS)
    desc.VS = (D3D12_SHADER_BYTECODE){registers_vs, sizeof(registers_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){registers_ps, sizeof(registers_ps)};
#elif defined(BLACK_SPARSE)
    desc.VS = (D3D12_SHADER_BYTECODE){sparse_vs, sizeof(sparse_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){sparse_ps, sizeof(sparse_ps)};
#elif defined(BLACK_LOOPS)
    desc.PS = (D3D12_SHADER_BYTECODE){early_ps66, sizeof(early_ps66)};
#elif defined(BLACK_HALF)
    desc.PS = (D3D12_SHADER_BYTECODE){half_ps66, sizeof(half_ps66)};
#elif defined(BLACK_MATH)
    desc.PS = (D3D12_SHADER_BYTECODE){math_ps66, sizeof(math_ps66)};
#elif defined(BLACK_ANGLES)
    desc.PS = (D3D12_SHADER_BYTECODE){angles_ps66, sizeof(angles_ps66)};
#elif defined(BLACK_CAST)
    desc.VS = (D3D12_SHADER_BYTECODE){cast_vs66, sizeof(cast_vs66)};
    desc.PS = (D3D12_SHADER_BYTECODE){branch_ps66, sizeof(branch_ps66)};
#elif defined(BLACK_SELECT)
    desc.VS = (D3D12_SHADER_BYTECODE){choose_vs66, sizeof(choose_vs66)};
    desc.PS = (D3D12_SHADER_BYTECODE){choose_ps66, sizeof(choose_ps66)};
#elif defined(BLACK_CUTOUT)
    desc.PS = (D3D12_SHADER_BYTECODE){cutout66, sizeof(cutout66)};
#elif defined(BLACK_TABLE)
    desc.PS = (D3D12_SHADER_BYTECODE){table_ps66, sizeof(table_ps66)};
#elif defined(BLACK_GRADIENTS)
    desc.PS = (D3D12_SHADER_BYTECODE){gradients66, sizeof(gradients66)};
#elif defined(BLACK_SCREEN)
    desc.PS = (D3D12_SHADER_BYTECODE){screen66, sizeof(screen66)};
#else
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
#endif
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState,
                                                        (void **)&linear)))
        return 19;
    ID3D12Pageable *pageable;
    ID3D12Device *owner;
    if (FAILED(ID3D12PipelineState_QueryInterface(linear, &IID_ID3D12Pageable, (void **)&pageable)) ||
        FAILED(ID3D12Pageable_GetDevice(pageable, &IID_ID3D12Device, (void **)&owner)) ||
        owner != device)
        return 20;
    ID3D12Device_Release(owner);
    ID3D12Pageable_Release(pageable);
    if (FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator,
                                              scaled, &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 4;
    if (FAILED(ID3D12Device_CreateFence(device, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence,
                                        (void **)&fence)))
        return 5;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &heap_desc, &IID_ID3D12DescriptorHeap,
                                                 (void **)&heap)))
        return 6;
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = WIDTH, .Height = HEIGHT, .Format = target_desc.Format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&target)))
        return 7;
#else
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &local, D3D12_HEAP_FLAG_NONE, &target_desc,
                                                    D3D12_RESOURCE_STATE_RENDER_TARGET, NULL,
                                                    &IID_ID3D12Resource, (void **)&target)))
        return 7;
#endif
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    rtv.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);

    UINT rows;
    UINT64 row_size, total;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout;
    ID3D12Device_GetCopyableFootprints(device, &target_desc, 0, 1, 0, &layout, &rows, &row_size,
                                       &total);
    if (rows != HEIGHT || row_size != WIDTH * 4 || layout.Offset || layout.Footprint.RowPitch != 512 ||
        total < (HEIGHT - 1) * 512 + WIDTH * 4 || total > HEIGHT * 512)
        return 8;
    D3D12_RESOURCE_DESC buffer = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = OFFSET + total,
        .Height = 1,
        .DepthOrArraySize = 1,
        .MipLevels = 1,
        .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    };
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &host, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_COPY_DEST, NULL,
                                                    &IID_ID3D12Resource, (void **)&readback)))
        return 9;
    layout.Offset = OFFSET;
    D3D12_TEXTURE_COPY_LOCATION src = {
        .pResource = target, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, .SubresourceIndex = 0};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback,
                                       .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                       .PlacedFootprint = layout};

    enum { START = 32 };
#ifdef BLACK_LARGE_VIEW
    buffer.Width = 48ull << 20;
#else
    buffer.Width = 1024;
#endif
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&upload)))
        return 15;
    D3D12_GPU_VIRTUAL_ADDRESS address = ID3D12Resource_GetGPUVirtualAddress(upload) + START;
    D3D12_VERTEX_BUFFER_VIEW vb = {address, sizeof(geometry.vertex), sizeof(geometry.vertex[0])};
#ifdef BLACK_LARGE_VIEW
    vb.SizeInBytes = (UINT)buffer.Width - START;
#endif
    D3D12_INDEX_BUFFER_VIEW ib = {address + offsetof(Geometry, index), sizeof(geometry.index),
                                  sizeof(geometry.index[0]) == 2 ? DXGI_FORMAT_R16_UINT
                                                                 : DXGI_FORMAT_R32_UINT};
#ifdef BLACK_INDIRECT_DRAW
    ID3D12CommandSignature *signature;
    ID3D12Resource *args, *counts;
    const D3D12_COMMAND_SIGNATURE_DESC sig = {sizeof(DrawRecord), 1, &draw, 0};
    if (FAILED(ID3D12Device_CreateCommandSignature(device, &sig, NULL, &IID_ID3D12CommandSignature,
                                                   (void **)&signature)))
        return 31;
    if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&args)) ||
        FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                    D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&counts)))
        return 32;
#endif
#ifdef BLACK_DEFAULT_IA
    if (!place_geometry(device, &buffer, &vb, &ib))
        return 25;
#endif
    unsigned verified = 0;
    const D3D12_RANGE none = {0, 0};
    for (unsigned frame = 0; frame < 3; ++frame) {
        if (frame) {
            if (FAILED(ID3D12CommandAllocator_Reset(allocator)) ||
                FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, scaled)))
                return 10;
#ifdef BLACK_REMOTE_BLIT
            ID3D12Resource_Release(target);
            if (FAILED(IDXGISwapChain1_GetBuffer(swap, frame % display.BufferCount, &IID_ID3D12Resource,
                                                  (void **)&target)))
                return 7;
            ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);
            src.pResource = target;
#else
            transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE,
                       D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
        }
#ifdef BLACK_REMOTE_BLIT
        transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
#endif
#ifdef BLACK_DEFAULT_IA
        upload_geometry(list, upload, START, frame);
#endif
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, black, 0, NULL);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
        ID3D12GraphicsCommandList_IASetIndexBuffer(list, &ib);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissors[0]);
#ifdef BLACK_INDIRECT_DRAW
        if (!write_draws(args, counts, 0))
            return 33;
#ifdef BLACK_INDIRECT_OOB
        ID3D12GraphicsCommandList_ExecuteIndirect(list, signature, 2, args, 1008, NULL, 0);
#else
        ID3D12GraphicsCommandList_ExecuteIndirect(list, signature, 2, args, ARG_OFFSET, NULL, 0);
#endif
#else
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 1, 0);
#endif
        ID3D12GraphicsCommandList_SetPipelineState(list, linear);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissors[1]);
#ifdef BLACK_INDIRECT_DRAW
        ID3D12GraphicsCommandList_ExecuteIndirect(list, signature, frame == 2 ? 1 : 2, args,
                                                 ARG_OFFSET + 2 * sizeof(DrawRecord), counts,
                                                 COUNT_OFFSET);
#elif defined(BLACK_INSTANCES)
        D3D12_VERTEX_BUFFER_VIEW colors = {address + 16, sizeof(geometry.vertex) - 16, vb.StrideInBytes};
#ifdef BLACK_OOB
        colors.SizeInBytes = 2 * vb.StrideInBytes;
#endif
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 1, 1, &colors);
        const UINT count = frame ? 1 : (BLACK_STEP ? BLACK_STEP + 1 : 3);
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 3, count, 1, -1, frame ? 2 : 1);
#else
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, COUNT, 1, 1, -1, 0);
#endif
        ID3D12GraphicsCommandList_SetPipelineState(list, scaled);
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissors[2]);
#ifdef BLACK_REMOTE_BLIT
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, COUNT, 1, 1, -1, 0);
#else
        ID3D12GraphicsCommandList_DrawIndexedInstanced(list, COUNT, 2, 1, -1, 4);
#endif
        transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_REMOTE_BLIT
        transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#endif
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 11;
#ifdef BLACK_INDIRECT_DRAW
        if (!write_draws(args, counts, frame == 2 ? 2 : 1))
            return 34;
#endif
        void *mapped;
        if (frame < 2) {
            if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
                return 21;
            Geometry *data = (Geometry *)((BYTE *)mapped + START);
            *data = geometry;
#ifdef BLACK_INDIRECT_DRAW
            // Vertex zero completes a triangle with the same coverage but a white bottom corner.
            data->vertex[0][1] = -0.75f;
            for (int i = 3; i <= 7; ++i)
                data->vertex[0][i] = 1;
#endif
#ifdef BLACK_BLEND12
            for (int i = 1; i <= 3; ++i)
                data->vertex[i][7] = 0.5f;
#endif
            if (frame) {
                data->vertex[1][4] = data->vertex[3][6] = 0;
                data->vertex[1][6] = data->vertex[3][4] = 1;
            }
#ifdef BLACK_HALF
            for (int i = 1; i <= 3; ++i) {
                float *color = &data->vertex[i][4];
                UINT bits[] = {color[0] ? 0x38003c00 : 0x38000000, color[1] ? 0x38003c00 : 0x38000000,
                               color[2] ? 0x23c00 : color[0] ? 0x13c00 : 0x03c00};
                __builtin_memcpy(color, bits, sizeof(bits));
            }
#endif
#ifdef BLACK_IA_NEGATIVE
            data->index[1] = 0;
#endif
            const D3D12_RANGE written = {START, START + sizeof(geometry)};
            ID3D12Resource_Unmap(upload, 0, &written);
        }
        ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
#ifdef BLACK_IA_STALE
        if (frame == 2)
            ID3D12Resource_Release(indices);
#endif
#ifdef BLACK_INDIRECT_STALE
        if (frame == 2) {
            ID3D12Resource_Release(args);
            if (FAILED(ID3D12Device_CreateCommittedResource(device, &writer, D3D12_HEAP_FLAG_NONE, &buffer,
                                                            D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                            &IID_ID3D12Resource, (void **)&args)))
                return 35;
        }
#endif
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
        if (FAILED(IDXGISwapChain1_Present(swap, 1, 0)))
            return 36;
#endif
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 1, NULL)) ||
            ID3D12Fence_GetCompletedValue(fence) != frame + 1)
            return 12;
        D3D12_RANGE range = {OFFSET, OFFSET + total};
        if (FAILED(ID3D12Resource_Map(readback, 0, &range, &mapped)))
            return 13;
        for (int y = 0; y < HEIGHT; ++y) {
            const BYTE *row = (const BYTE *)mapped + layout.Offset + y * layout.Footprint.RowPitch;
            for (int x = 0; x < WIDTH; ++x) {
                // Barycentric weights at pixel centers for (16,12), (112,12), (64,84).
                int bottom = 4 * (2 * y - 23);
                int right = 3 * (2 * x - 31) - bottom / 2;
                int left = 576 - right - bottom;
                const BYTE *p = row + 4 * x;
#ifdef BLACK_OOB
                // The four components of the format read zero, alpha included.
                int inside = x >= scissors[1].left && x < scissors[1].right && left >= 0 && right >= 0 && bottom >= 0;
                if (p[3] != (inside ? 0 : 255))
                    return 22;
#else
                if (p[3] != 255)
                    return 22;
#endif
                if (left < 0 || right < 0 || bottom < 0) {
                    if (p[0] != 255 * (int)black[0] || p[1] || p[2])
                        return 23;
                } else {
                    int r = frame ? bottom : left;
                    int b = frame ? left : bottom;
                    int middle = x >= scissors[1].left && x < scissors[1].right;
#ifdef BLACK_LOOPS
                    int red = (r + 63 * right + 4) / 8;
                    int green = (right + 63 * b + 4) / 8;
                    int blue = (b + 63 * r + 4) / 8;
                    if (middle) {
                        int i = 8 * r > 3308 ? 0 : (3308 - 8 * r) / 9 + 1;
                        red = i < 256 ? 8 * right - 18 * i : 4608;
                        if (red < 0)
                            red = -red;
                        green = 8 * right;
                        blue = 8 * b;
                    }
                    if (!channel(p[0], red, 1) || !channel(p[1], green, 1) || !channel(p[2], blue, 1))
                        return 27;
                    ++verified;
                    continue;
#endif
#if defined(BLACK_MATH) || defined(BLACK_HALF) || defined(BLACK_ANGLES)
                    if (middle) {
                        if (!math_pixel(p, r, right, b))
                            return 0xee00000000000000ULL | ((uint64_t)frame << 48) | ((uint64_t)x << 40) |
                                   ((uint64_t)y << 32) | ((unsigned)p[2] << 16) | ((unsigned)p[1] << 8) | p[0];
                        ++verified;
                        continue;
                    }
#endif
#ifdef BLACK_INSTANCES
                    if (middle) {
#ifdef BLACK_OOB
                        // The view has two elements and the last instance reads a later
                        // one. It keeps its place and the blue of its SV_InstanceID.
                        if (p[0] || p[1] || p[2] != (frame ? 0 : 255))
                            return 26;
                        ++verified;
                        continue;
#endif
                        int red = !frame && BLACK_STEP == 0;
                        if (p[0] != (red ? 255 : 0) || p[1] != (red ? 0 : 255) || p[2] != (frame ? 0 : 255))
                            return 26;
                        ++verified;
                        continue;
                    }
#endif
#ifdef BLACK_CAST
                    if (middle) {
                        int k = x < 64 ? 4 : -8;
                        int offset = x < 64 ? 1152 : 4608;
                        if (!channel(p[0], k * r + offset, 1) ||
                            !channel(p[1], k * right + offset, 1) ||
                            !channel(p[2], k * b + offset, 1))
                            return 30;
                        ++verified;
                        continue;
                    }
#endif
#ifdef BLACK_SELECT
                    if (middle) {
                        int mask = x < 64 ? y < 48 : y < 64;
                        int flip = (x < 64 && y < 48) || y >= 64;
                        if (!channel(p[0], mask ? 4 * r + 1152 : 8 * right, 1) ||
                            !channel(p[1], flip ? 1152 : 3456, 1) ||
                            !channel(p[2], mask != flip ? 8 * b : 4608, 1))
                            return 29;
                        ++verified;
                        continue;
                    }
#endif
#ifdef BLACK_TABLE
                    if (middle) {
                        static const BYTE values[8] = {255, 64, 0, 191, 32, 223, 128, 96};
                        static const BYTE finite[8] = {0, 0, 255, 255, 0, 255, 0, 255};
                        int lane = x & 7;
                        if (p[0] != values[lane == 4 ? 0 : lane] || p[1] != finite[lane] ||
                            p[2] != values[lane])
                            return 44;
                        ++verified;
                        continue;
                    }
#endif
#ifdef BLACK_SCREEN
                    if (middle) {
#ifdef BLACK_CUTOUT
                        if (y < HEIGHT / 2) {
                            if (p[0] || p[1] || p[2])
                                return 28;
                            ++verified;
                            continue;
                        }
#endif
                        if (!channel(p[0], (2 * x + 1) * 18, 1) ||
                            !channel(p[1], (2 * y + 1) * 24, 1) ||
                            !channel(p[2], 8 * b, 1))
                            return 27;
                        ++verified;
                        continue;
                    }
#endif
                    int instances = x >= scissors[2].left ? 2 : 1;
                    if (!channel(p[0], middle ? 8 * r : 6 * r + 576, instances) ||
                        !channel(p[1], middle ? 8 * right : 4 * right + 1152, instances) ||
                        !channel(p[2], 8 * b, instances))
#ifdef BLACK_BLEND12
                        return 0xee00000000000000ULL | ((uint64_t)frame<<48) | ((uint64_t)x<<40) |
                            ((uint64_t)y<<32) | ((unsigned)p[2]<<16) | ((unsigned)p[1]<<8) | p[0];
#else
                        return 24;
#endif
                }
                ++verified;
            }
        }
        ID3D12Resource_Unmap(readback, 0, &none);
    }
    ID3D12PipelineState_Release(linear);
    ID3D12PipelineState_Release(scaled);
    ID3D12RootSignature_Release(root);
#ifdef BLACK_INDIRECT_DRAW
    ID3D12CommandSignature_Release(signature);
    ID3D12Resource_Release(counts);
    ID3D12Resource_Release(args);
#endif
#ifdef BLACK_DEFAULT_IA
    ID3D12Resource_Release(vertices);
#ifndef BLACK_IA_STALE
    ID3D12Resource_Release(indices);
#endif
#endif
    ID3D12Resource_Release(upload);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 1, 0)))
        return 37;
#endif
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(target);
#ifdef BLACK_REMOTE_BLIT
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    ID3D12DescriptorHeap_Release(heap);
    ID3D12Fence_Release(fence);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(allocator);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(device);
    return verified;
}
