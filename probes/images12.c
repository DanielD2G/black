// Shaders that index the heap for images while the views change: each frame
// replaces images that an older one used, and the last frames bind a larger
// heap that did not exist when the pipeline was made.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include "raw12.h"
#include "shaders12.h"

enum { WIDTH = 64, HEIGHT = 16, PITCH = 256, BYTES = PITCH * HEIGHT, FRAMES = 12, LATE = 8, SMALL = 6, LARGE = 200000 };
static const UINT texels[2][2] = {{0xff0000ff, 0xff00ff00}, {0xffff0000, 0xff00ffff}};
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 1, 1, 0};
static const D3D12_ROOT_PARAMETER parameters[] = {
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {1, &range},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
    {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 2},
     .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
};
static const D3D12_ROOT_SIGNATURE_DESC signature = {.NumParameters = 2, .pParameters = parameters,
    .Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT |
             D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
             D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED};
// Some devices know no vertex index, so the triangle comes from a buffer.
static const D3D12_INPUT_ELEMENT_DESC input[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"COLOR", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
static const float triangle[] = {-1, 1, 3, 1, -1, -3};
static D3D12_GRAPHICS_PIPELINE_STATE_DESC pipeline = {
    .InputLayout = {input, 2}, .VS = {vs12, sizeof(vs12)}, .PS = {raw_heap, sizeof(raw_heap)},
    .BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL, .SampleMask = UINT_MAX,
    .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE, .DepthClipEnable = TRUE},
    .PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
    .NumRenderTargets = 1, .RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};

static ID3D12Device *device;

static D3D12_CPU_DESCRIPTOR_HANDLE at(ID3D12DescriptorHeap *heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    h.ptr += (SIZE_T)i * ID3D12Device_GetDescriptorHandleIncrementSize(device, type);
    return h;
}

static ID3D12DescriptorHeap *heap(D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, D3D12_DESCRIPTOR_HEAP_FLAGS flags) {
    const D3D12_DESCRIPTOR_HEAP_DESC desc = {.Type = type, .NumDescriptors = count, .Flags = flags};
    ID3D12DescriptorHeap *out = NULL;
    ID3D12Device_CreateDescriptorHeap(device, &desc, &IID_ID3D12DescriptorHeap, (void **)&out);
    return out;
}

static ID3D12Resource *resource(D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *desc, D3D12_RESOURCE_STATES state) {
    const D3D12_HEAP_PROPERTIES where = {.Type = type};
    ID3D12Resource *out = NULL;
    ID3D12Device_CreateCommittedResource(device, &where, 0, desc, state, NULL, &IID_ID3D12Resource, (void **)&out);
    return out;
}

static void transition(ID3D12GraphicsCommandList *list, ID3D12Resource *image, D3D12_RESOURCE_STATES before,
                       D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
}

static void words(ID3D12Resource *upload, UINT pair, UINT late, D3D12_CPU_DESCRIPTOR_HANDLE to) {
    const D3D12_SHADER_RESOURCE_VIEW_DESC raw = {.Format = DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {.FirstElement = 64 * (2 * late + pair), .NumElements = 12, .Flags = D3D12_BUFFER_SRV_FLAG_RAW}};
    ID3D12Device_CreateShaderResourceView(device, upload, &raw, to);
}

uint64_t entry(void) {
    const D3D12_DESCRIPTOR_HEAP_TYPE VIEWS = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, STATES = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;
    const D3D12_DESCRIPTOR_HEAP_FLAGS VISIBLE = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    ID3D12CommandQueue *queue;
    ID3D12Fence *fence;
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    // Slots 0 and 3 hold the words of each pair, and the images come next.
    ID3D12DescriptorHeap *views[2] = {heap(VIEWS, SMALL, VISIBLE)}, *states = heap(STATES, 2, VISIBLE),
                         *stage = heap(VIEWS, 2, 0), *rtvs = heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, 0);
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    if (!views[0] || !states || !stage || !rtvs ||
        FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob),
            ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature, (void **)&root)))
        return 2;
    pipeline.pRootSignature = root;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &pipeline, &IID_ID3D12PipelineState, (void **)&pso)))
        return 3;

    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = WIDTH, .Height = HEIGHT,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 2304, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *target = resource(D3D12_HEAP_TYPE_DEFAULT, &image, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12Resource *upload = resource(D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ);
    buffer.Width = FRAMES * BYTES;
    ID3D12Resource *readback = resource(D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST);
    image.Width = 2;
    image.Height = 1;
    image.Flags = 0;
    ID3D12Resource *textures[2];
    UINT *mapped;
    if (!target || !upload || !readback || FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&mapped)))
        return 4;
    for (UINT i = 0; i < 4; ++i) {
        const UINT first = (i & 2 ? LARGE - SMALL : 0) + (i & 1) * 3 + 1;
        for (UINT j = 0; j < 12; ++j)
            mapped[64 * i + j] = j < 4 ? first + (j & 1) : j < 8 ? 99 : (j - 8) / 2;
    }
    for (UINT i = 0; i < 6; ++i)
        ((float *)mapped)[512 + i] = triangle[i];
    const D3D12_VERTEX_BUFFER_VIEW vertices = {ID3D12Resource_GetGPUVirtualAddress(upload) + 2048, sizeof(triangle), 8};
    for (UINT i = 0; i < 2; ++i) {
        mapped[256 + 64 * 2 * i] = texels[i][0];
        mapped[256 + 64 * 2 * i + 1] = texels[i][1];
        if (!(textures[i] = resource(D3D12_HEAP_TYPE_DEFAULT, &image, D3D12_RESOURCE_STATE_COPY_DEST)))
            return 5;
        ID3D12Device_CreateShaderResourceView(device, textures[i], NULL, at(stage, VIEWS, i));
        const D3D12_SAMPLER_DESC sampler = {
            .AddressU = i ? D3D12_TEXTURE_ADDRESS_MODE_CLAMP : D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            .ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS, .MaxAnisotropy = 1, .MaxLOD = D3D12_FLOAT32_MAX};
        ID3D12Device_CreateSampler(device, &sampler, at(states, STATES, i));
    }
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = at(rtvs, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0);
    ID3D12Device_CreateRenderTargetView(device, target, NULL, rtv);

    ID3D12CommandAllocator *pools[FRAMES];
    ID3D12GraphicsCommandList *lists[FRAMES];
    for (UINT k = 0; k < FRAMES; ++k) {
        // The frame before this one may still run. It uses the other pair.
        if (k > 1 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, k - 1, NULL)))
            return 6;
        const UINT late = k >= LATE, pair = k & 1, swap = k >> 1 & 1, first = (late ? LARGE - SMALL : 0) + pair * 3;
        if (late && !views[1] && !(views[1] = heap(VIEWS, LARGE, VISIBLE)))
            return 7;
        ID3D12DescriptorHeap *heaps[] = {views[late], states};
        words(upload, pair, late, at(views[late], VIEWS, first));
        // An index can stop being an image and be one again before any draw.
        for (UINT i = 1; swap && i < 3; ++i)
            words(upload, pair, late, at(views[late], VIEWS, first + i));
        ID3D12Device_CopyDescriptorsSimple(device, 1, at(views[late], VIEWS, first + 1), at(stage, VIEWS, swap), VIEWS);
#ifdef BLACK_NULL_VIEW
        const D3D12_SHADER_RESOURCE_VIEW_DESC null = {.Format = DXGI_FORMAT_R8G8B8A8_UNORM,
            .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D.MipLevels = 1};
        if (swap)
            ID3D12Device_CreateShaderResourceView(device, NULL, &null, at(views[late], VIEWS, first + 2));
        else
#endif
            ID3D12Device_CreateShaderResourceView(device, textures[!swap], NULL, at(views[late], VIEWS, first + 2));

        if (FAILED(ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator,
                (void **)&pools[k])) ||
            FAILED(ID3D12Device_CreateCommandList(device, 0, direct.Type, pools[k], pso,
                &IID_ID3D12GraphicsCommandList, (void **)&lists[k])))
            return 8;
        ID3D12GraphicsCommandList *list = lists[k];
        for (UINT i = 0; !k && i < 2; ++i) {
            const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload,
                .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {1024 + 512 * i, {DXGI_FORMAT_R8G8B8A8_UNORM, 2, 1, 1, 256}}};
            const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = textures[i]};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
            transition(list, textures[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        }
        if (k)
            transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views[late]);
        table.ptr += (UINT64)first * ID3D12Device_GetDescriptorHandleIncrementSize(device, VIEWS);
        const D3D12_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
        const float clear[] = {1, 1, 1, 1};
        ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, table);
        ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices);
        // Four separate draws use each pair of constants. Every scissor
        // covers different pixels, so a missing draw is visible on readback.
        for (UINT x = 0; x < WIDTH; x += 4) {
            const UINT i = x / 16;
            const D3D12_RECT clip = {x, 0, x + 4, HEIGHT};
            const UINT values[] = {4 * i, 0xdeadbeef};
            ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
            ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 1, 2, values, 0);
            ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
        }
        transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target};
        const D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {k * BYTES, {DXGI_FORMAT_R8G8B8A8_UNORM, WIDTH, HEIGHT, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
        if (FAILED(ID3D12GraphicsCommandList_Close(list)))
            return 9;
        ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, k + 1)))
            return 10;
    }
    if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, FRAMES, NULL)) ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&mapped)))
        return 11;
    for (UINT i = 0; i < FRAMES * WIDTH * HEIGHT; ++i) {
        const UINT k = i / (WIDTH * HEIGHT), swap = k >> 1 & 1, column = i % WIDTH / 16, second = column & 1;
        UINT expected = texels[swap ^ second][column >> 1];
#ifdef BLACK_NULL_VIEW
        if (swap && second)
            expected = 0;
#endif
        if (mapped[i] != expected)
            return 0xee000000 | i;
    }
    for (UINT k = 0; k < FRAMES; ++k) {
        ID3D12GraphicsCommandList_Release(lists[k]);
        ID3D12CommandAllocator_Release(pools[k]);
    }
    ID3D12DescriptorHeap_Release(views[0]);
    ID3D12DescriptorHeap_Release(views[1]);
    return 0x494d4731;
}
