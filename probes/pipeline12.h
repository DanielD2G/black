#pragma once
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include <stddef.h>
#include "shaders12.h"

static const D3D12_ROOT_SIGNATURE_DESC root_desc = {
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static const D3D12_INPUT_ELEMENT_DESC input[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
     0},
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, D3D12_APPEND_ALIGNED_ELEMENT,
     D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
};
static D3D12_GRAPHICS_PIPELINE_STATE_DESC desc = {
    .VS = {vs12, sizeof(vs12)},
    .PS = {ps12, sizeof(ps12)},
    .BlendState.RenderTarget[0] = {.SrcBlend = D3D12_BLEND_ONE,
                                   .DestBlend = D3D12_BLEND_ZERO,
                                   .BlendOp = D3D12_BLEND_OP_ADD,
                                   .SrcBlendAlpha = D3D12_BLEND_ONE,
                                   .DestBlendAlpha = D3D12_BLEND_ZERO,
                                   .BlendOpAlpha = D3D12_BLEND_OP_ADD,
                                   .LogicOp = D3D12_LOGIC_OP_NOOP,
                                   .RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL},
    .SampleMask = UINT_MAX,
    .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID,
                        .CullMode = D3D12_CULL_MODE_BACK,
                        .DepthClipEnable = TRUE},
    .InputLayout = {input, 2},
    .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
    .NumRenderTargets = 1,
    .RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM,
    .SampleDesc = {1, 0}};
typedef struct {
    float vertex[4][8];
#ifdef BLACK_HIDDEN_VERTEX
    float hidden[8]; // After the end of the view.
    uint16_t index[8];
#elif defined(BLACK_IA_R32)
    uint32_t index[4];
#else
    uint16_t index[4];
#endif
} Geometry;
static const Geometry geometry = {
    .vertex =
        {
            {0},
            {-0.75f, 0.75f, 0, 1, 1, 0, 0, 1},
            {0.75f, 0.75f, 0, 1, 0, 1, 0, 1},
            {0, -0.75f, 0, 1, 0, 0, 1, 1},
        },
#ifdef BLACK_HIDDEN_VERTEX
    .hidden = {0, -0.9f, 0, 1, 1, 1, 1, 1},
    .index = {0, 2, 3, 4, 2, 3, 5},
#else
    .index = {0, 2, 3, 4},
#endif
};

static inline void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *resource,
                              D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {
        .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}
