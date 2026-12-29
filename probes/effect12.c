// Effects rendered to another image in the middle of the draws of a scene.
// The scene has a depth, the composition does not, and some draws read what
// the effect held before. Every order of passes must give the same pixels.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "dxil/sample_vs.h"
#include "dxil/sample_ps.h"

enum { SIDE = 64, PITCH = 256, FRAMES = 12 };
#ifdef BLACK_STRIDES
// Each draw reads the same triangle with another distance between its vertices.
static const UINT strides[] = {24, 40, 64, 28};
#else
static const UINT strides[] = {24};
#endif
enum { STRIDES = sizeof(strides) / sizeof(*strides) };
static D3D12_VERTEX_BUFFER_VIEW vertices[STRIDES];
enum { RED, GREEN, BLUE, YELLOW, EFFECT, SCENE, TEXTURES };
enum { WRITE, TEST, EQUAL, FLAT, PIPELINES };
static const float colors[][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}, {0, 0, 1, 1}, {1, 1, 0, 1}, {0, 0, 0, 1}};
static const UINT texels[] = {0xff0000ff, 0xff00ff00, 0xffff0000, 0xff00ffff, 0xff000000};
static const D3D12_INPUT_ELEMENT_DESC inputs[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
// A viewport puts every pixel at its MaxDepth.
static const float triangle[3][6] = {{-1, 1, 1, 1}, {3, 1, 1, 1}, {-1, -3, 1, 1}};

static ID3D12Device *dev;
static ID3D12GraphicsCommandList *list;
static ID3D12Resource *images[TEXTURES], *depth;
static ID3D12PipelineState *pipelines[PIPELINES];
static D3D12_CPU_DESCRIPTOR_HANDLE targets[TEXTURES], dsv;
static D3D12_GPU_DESCRIPTOR_HANDLE views;
static UINT view_size;

static HRESULT resource(D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info, D3D12_RESOURCE_STATES state,
                        ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                              &IID_ID3D12Resource, (void **)out);
}

static void transition(UINT image, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER barrier = {.Transition = {images[image], 0, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void output(UINT target, int depths) {
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &targets[target], FALSE, depths ? &dsv : NULL);
}

static void draw(UINT pipeline, UINT texture, float z, D3D12_RECT rect) {
    D3D12_VIEWPORT viewport = {0, 0, SIDE, SIDE, 0, z};
    D3D12_GPU_DESCRIPTOR_HANDLE view = {views.ptr + texture * view_size};
#ifdef BLACK_STRIDES
    static UINT turn;
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices[turn++ % STRIDES]);
#endif
    ID3D12GraphicsCommandList_SetPipelineState(list, pipelines[pipeline]);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &rect);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, view);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
}

static void effect(UINT color) {
    transition(EFFECT, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
    output(EFFECT, 0);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, targets[EFFECT], colors[EFFECT], 0, NULL);
    draw(FLAT, color, 1, (D3D12_RECT){0, 0, SIDE, SIDE});
    transition(EFFECT, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
}

static void scene(UINT frame) {
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    output(SCENE, 1);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, targets[SCENE], colors[GREEN], 0, NULL);
    // Only its depth survives the clear below. The effect ends the pass.
    draw(WRITE, YELLOW, 0.5f, (D3D12_RECT){0, 0, 32, SIDE});
    if (frame % 4 > 1)
        effect(RED);
    output(SCENE, 1);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, targets[SCENE], colors[EFFECT], 0, NULL);
    draw(EQUAL, RED, 0.5f, (D3D12_RECT){0, 0, 32, SIDE});
    draw(TEST, GREEN, 0.4f, (D3D12_RECT){0, 0, 8, SIDE});
    draw(TEST, GREEN, 0.6f, (D3D12_RECT){8, 0, 16, SIDE});
    // On odd frames, the effect holds RED or what the last frame left there.
    if (frame & 1)
        draw(TEST, EFFECT, 0.6f, (D3D12_RECT){32, 0, 40, SIDE});
    effect(frame % 3 ? BLUE : YELLOW);
    output(SCENE, 0);
    draw(FLAT, EFFECT, 1, (D3D12_RECT){48, 0, SIDE, 32});
    output(SCENE, 1);
    draw(TEST, GREEN, 0.6f, (D3D12_RECT){16, 0, 24, SIDE});
    draw(TEST, GREEN, 0.6f, (D3D12_RECT){40, 0, 48, SIDE});
    // The composition above has read the image that this one replaces.
    effect(frame & 1 ? YELLOW : GREEN);
    output(SCENE, 0);
    draw(FLAT, EFFECT, 1, (D3D12_RECT){48, 32, SIDE, SIDE});
}

static UINT verify(const UINT *pixels, UINT frame) {
    UINT matched = 0;
    for (UINT y = 0; y < SIDE; ++y)
        for (UINT x = 0; x < SIDE; ++x) {
            UINT color = RED;
            if (x < 8 || (x >= 40 && x < 48))
                color = GREEN;
            else if (x >= 48)
                color = y < 32 ? (frame % 3 ? BLUE : YELLOW) : frame & 1 ? YELLOW : GREEN;
            else if (x >= 32 && frame == 5)
                color = BLUE;
            else if (x >= 32)
                color = frame & 1 ? (frame % 4 > 1 ? RED : GREEN) : EFFECT;
            matched += pixels[y * PITCH / 4 + x] == texels[color];
        }
    return matched;
}

static HRESULT pipeline(ID3D12RootSignature *root, UINT index) {
    static D3D12_GRAPHICS_PIPELINE_STATE_DESC desc = {
        .VS = {sample_vs66, sizeof(sample_vs66)}, .PS = {sample_ps66, sizeof(sample_ps66)},
        .BlendState.RenderTarget[0] = {.SrcBlend = D3D12_BLEND_ONE, .DestBlend = D3D12_BLEND_ZERO,
            .BlendOp = D3D12_BLEND_OP_ADD, .SrcBlendAlpha = D3D12_BLEND_ONE,
            .DestBlendAlpha = D3D12_BLEND_ZERO, .BlendOpAlpha = D3D12_BLEND_OP_ADD,
            .LogicOp = D3D12_LOGIC_OP_NOOP, .RenderTargetWriteMask = 15},
        .SampleMask = UINT_MAX,
        .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE,
            .DepthClipEnable = TRUE},
        .InputLayout = {inputs, 2}, .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        .NumRenderTargets = 1, .RTVFormats = {DXGI_FORMAT_R8G8B8A8_UNORM}, .SampleDesc = {1, 0}};
    desc.pRootSignature = root;
    desc.DSVFormat = index == FLAT ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState.DepthEnable = index != FLAT;
    desc.DepthStencilState.DepthWriteMask = index == WRITE ? D3D12_DEPTH_WRITE_MASK_ALL
                                                           : D3D12_DEPTH_WRITE_MASK_ZERO;
    desc.DepthStencilState.DepthFunc = index == EQUAL ? D3D12_COMPARISON_FUNC_EQUAL
                                                      : D3D12_COMPARISON_FUNC_LESS;
    return ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState,
                                                    (void **)&pipelines[index]);
}

static HRESULT signature(ID3D12RootSignature **out) {
    static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 1, 0};
    static const D3D12_STATIC_SAMPLER_DESC point = {
        .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
        .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .RegisterSpace = 1,
        .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
    static const D3D12_ROOT_PARAMETER parameters[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range},
         .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 0},
         .ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV, .Descriptor = {0, 1},
         .ShaderVisibility = D3D12_SHADER_VISIBILITY_VERTEX}};
    static const D3D12_ROOT_SIGNATURE_DESC desc = {3, parameters, 1, &point,
        D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    ID3DBlob *blob;
    HRESULT rc = D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL);
    return FAILED(rc) ? rc : ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
        ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)out);
}

uint64_t entry(void) {
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12Fence *fence;
    ID3D12RootSignature *root;
    ID3D12DescriptorHeap *colors_heap, *depth_heap, *views_heap;
    ID3D12Resource *upload, *readback;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                   (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    if (FAILED(signature(&root)))
        return 2;
    for (UINT i = 0; i < PIPELINES; ++i)
        if (FAILED(pipeline(root, i)))
            return 3;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {D3D12_DESCRIPTOR_HEAP_TYPE_RTV, TEXTURES, 0, 0};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&colors_heap)))
        return 4;
    heap = (D3D12_DESCRIPTOR_HEAP_DESC){D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, 0, 0};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&depth_heap)))
        return 4;
    heap = (D3D12_DESCRIPTOR_HEAP_DESC){D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, TEXTURES,
                                        D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 0};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&views_heap)))
        return 4;
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE,
        .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_D32_FLOAT,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, &image, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)))
        return 5;
    dsv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depth_heap);
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, dsv);
    image.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    image.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    views = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views_heap);
    view_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    const UINT target_size = ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    // Black presents the first target of a program without a swap chain.
    ID3D12Resource *presented;
    if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, &image, D3D12_RESOURCE_STATE_RENDER_TARGET, &presented)))
        return 6;
    for (UINT i = 0; i < TEXTURES; ++i) {
        if (FAILED(resource(D3D12_HEAP_TYPE_DEFAULT, &image, D3D12_RESOURCE_STATE_RENDER_TARGET, &images[i])))
            return 6;
        targets[i] = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(colors_heap);
        targets[i].ptr += i * target_size;
        ID3D12Device_CreateRenderTargetView(dev, images[i], NULL, targets[i]);
        D3D12_CPU_DESCRIPTOR_HANDLE view = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views_heap);
        view.ptr += i * view_size;
        ID3D12Device_CreateShaderResourceView(dev, images[i], NULL, view);
        if (i == SCENE)
            continue;
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, targets[i], colors[i], 0, NULL);
        transition(i, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = SIDE * PITCH,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    BYTE *data;
    if (FAILED(resource(D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        FAILED(resource(D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, &readback)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&data)))
        return 7;
    // Zero scales and offsets sample the first texel everywhere.
    for (UINT i = 0; i < 1024; ++i)
        data[i] = 0;
    const D3D12_GPU_VIRTUAL_ADDRESS address = ID3D12Resource_GetGPUVirtualAddress(upload);
    for (UINT i = 0; i < STRIDES; ++i) {
        const UINT at = 1024 + 256 * i;
        for (UINT n = 0; n < sizeof(triangle); ++n)
            data[at + n / sizeof(triangle[0]) * strides[i] + n % sizeof(triangle[0])] = ((const BYTE *)triangle)[n];
        vertices[i] = (D3D12_VERTEX_BUFFER_VIEW){address + at, 2 * strides[i] + sizeof(triangle[0]), strides[i]};
    }
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = images[SCENE],
        .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION to = {readback, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        {.PlacedFootprint = {0, {image.Format, SIDE, SIDE, 1, PITCH}}}};
    UINT matched = 0;
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        if (frame && (FAILED(ID3D12CommandAllocator_Reset(pool)) ||
                      FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL))))
            return 8;
        if (frame == 5) {
            // Start a new batch before the barrier. The first draw to sample
            // the previous batch's effect comes partway through the scene.
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
            transition(EFFECT, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
        if (frame)
            transition(SCENE, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views_heap);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, vertices);
        ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, 1, address);
        ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, 2, address + 512);
        scene(frame);
        transition(SCENE, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
        if (frame == 4) {
            // Leave the new color in render-target state across the fence.
            transition(EFFECT, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
            output(EFFECT, 0);
            draw(FLAT, BLUE, 1, (D3D12_RECT){0, 0, SIDE, SIDE});
        }
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 9;
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&list);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, frame + 1)) ||
            FAILED(ID3D12Fence_SetEventOnCompletion(fence, frame + 1, NULL)))
            return 10;
        const UINT *pixels;
        if (FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&pixels)))
            return 11;
        matched += verify(pixels, frame);
        ID3D12Resource_Unmap(readback, 0, NULL);
        // A worker may still be compiling what joins the passes.
        Sleep(2);
    }
    return 0xef000000u | matched;
}
