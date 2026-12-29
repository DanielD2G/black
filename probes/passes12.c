// Draws several passes on the same images for some hundred frames, for the choice
// between tiles and none of native/tuner12.h. One comes now and then, and those after
// it move one place on. One has another number of draws in each of three frames, one
// goes on in the next list, one draws on images of four sizes in turns, and now and
// then the queue waits for a signal that comes after the frame was presented. Some draws
// come from a bundle or from arguments that only the GPU knows. Each rectangle covers
// whole cells with a color of its own, so every pixel is known.
#include "pipeline12.h"
#include <dxgi1_4.h>

enum { FRAMES = 420, LATE = 3, CELLS = 16, RECTS = 64, SIDE = 128, SIZES = 4, BACKS = 3, ROW = 1024,
       PICTURE = 256 * ROW, INDIRECT = 40, RUN = 3 };
enum { MAIN, SECOND, SIZED, PICTURES }; // The images that are looked at.

typedef struct {
    UINT side;
    uint32_t color[CELLS * CELLS];
    float depth[CELLS * CELLS];
} Picture;
typedef struct { UINT x, y, w, h, color; float z; } Rect;

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12Fence *fence, *gate;
static ID3D12PipelineState *plain, *deep, *only;
static ID3D12RootSignature *root;
static ID3D12DescriptorHeap *colors, *depths;
static ID3D12CommandSignature *signature;
static ID3D12Resource *buffer, *arguments, *images[SIZED + SIZES], *read[LATE], *backs[BACKS];
static ID3D12CommandAllocator *pools[2][LATE];
static ID3D12GraphicsCommandList *lists[2], *bundle;
static D3D12_VERTEX_BUFFER_VIEW vertices;
static Picture now[PICTURES], known[LATE][PICTURES];

void *memcpy(void *to, const void *from, size_t size) {
    for (size_t i = 0; i < size; ++i)
        ((volatile uint8_t *)to)[i] = ((const uint8_t *)from)[i];
    return to;
}

static Rect rect(UINT i) {
    const UINT color = 0xff000000 | i * 4 | (255 - i * 3) << 8 | (i * 29 & 255) << 16;
    return (Rect){i * 7 % 13, i * 5 % 13, 2 + i % 3, 2 + i / 3 % 3, color, (float)(i * 37 % RECTS) / RECTS};
}

// What the draws leave behind.
static void paint(Picture *p, UINT first, UINT count, int tested, int colored) {
    for (UINT i = first; i < first + count; ++i) {
        const Rect r = rect(i);
        for (UINT y = r.y; y < r.y + r.h; ++y)
            for (UINT x = r.x; x < r.x + r.w; ++x) {
                const UINT at = y * CELLS + x;
                if (tested && r.z > p->depth[at])
                    continue;
                if (tested)
                    p->depth[at] = r.z;
                if (colored)
                    p->color[at] = r.color;
            }
    }
}

static void draw(ID3D12GraphicsCommandList *l, UINT first, UINT count) {
    for (UINT i = first; i < first + count; ++i)
        ID3D12GraphicsCommandList_DrawInstanced(l, 6, 1, 6 * i, 0);
}

static D3D12_CPU_DESCRIPTOR_HANDLE view(ID3D12DescriptorHeap *heap, D3D12_DESCRIPTOR_HEAP_TYPE type, UINT i) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    at.ptr += (UINT64)i * ID3D12Device_GetDescriptorHandleIncrementSize(dev, type);
    return at;
}

static D3D12_CPU_DESCRIPTOR_HANDLE color_view(UINT i) { return view(colors, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, i); }
static D3D12_CPU_DESCRIPTOR_HANDLE depth_view(void) { return view(depths, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0); }

// The next pass. Without an image it only has the depth, which goes with the first one.
static void target(ID3D12GraphicsCommandList *l, int image, UINT side) {
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = color_view(image < 0 ? 0 : (UINT)image), dsv = depth_view();
    const D3D12_VIEWPORT port = {0, 0, (float)side, (float)side, 0, 1};
    const D3D12_RECT clip = {0, 0, (LONG)side, (LONG)side};
    ID3D12GraphicsCommandList_SetPipelineState(l, image < 0 ? only : image == MAIN ? deep : plain);
    ID3D12GraphicsCommandList_RSSetViewports(l, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(l, 1, &clip);
    ID3D12GraphicsCommandList_OMSetRenderTargets(l, image >= 0, image < 0 ? NULL : &rtv, FALSE, image <= MAIN ? &dsv : NULL);
}

static void clear(ID3D12GraphicsCommandList *l, UINT image, Picture *p, UINT i) {
    const UINT value = i * 5 % 256;
    const float color[] = {(float)value / 255, 0, 1, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(l, color_view(image), color, 0, NULL);
    for (UINT c = 0; p && c < CELLS * CELLS; ++c)
        p->color[c] = 0xffff0000 | value;
}

static void prepare(ID3D12GraphicsCommandList *l) {
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(l, root);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(l, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(l, 0, 1, &vertices);
}

static int open_list(UINT which, UINT i) {
    if (FAILED(ID3D12CommandAllocator_Reset(pools[which][i % LATE])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(lists[which], pools[which][i % LATE], NULL)))
        return 0;
    prepare(lists[which]);
    return 1;
}

static int record(UINT i, UINT back) {
    static const UINT turns[] = {7, 24, 41};
    const UINT sized = i / 8 % SIZES;
    Picture *first = &now[MAIN], *second = &now[SECOND], *third = &now[SIZED];
    ID3D12GraphicsCommandList *l = lists[0];
    if (!open_list(0, i) || !open_list(1, i))
        return 0;
    ID3D12GraphicsCommandList_CopyBufferRegion(l, arguments, 0, buffer, 0, RUN * sizeof(D3D12_DRAW_ARGUMENTS));
    transition(l, arguments, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    target(l, -1, SIDE);
    ID3D12GraphicsCommandList_ClearDepthStencilView(l, depth_view(), D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
    for (UINT c = 0; c < CELLS * CELLS; ++c)
        first->depth[c] = 1;
    draw(l, 0, 20), paint(first, 0, 20, 1, 0);
    if (i % 7 == 2) {
        target(l, SECOND, SIDE);
        draw(l, 60, 2), paint(second, 60, 2, 0, 1);
        target(l, MAIN, SIDE);
        draw(l, 40, 3), paint(first, 40, 3, 1, 1);
        target(l, SECOND, SIDE);
        draw(l, 50, 2), paint(second, 50, 2, 0, 1);
    }
    target(l, MAIN, SIDE);
    clear(l, MAIN, first, i);
    draw(l, 0, 21), paint(first, 0, 21, 1, 1);
    target(l, SECOND, SIDE);
    if (i % 5 == 0)
        clear(l, SECOND, second, i);
    draw(l, 11 * (i % 3), turns[i % 3]), paint(second, 11 * (i % 3), turns[i % 3], 0, 1);
    target(l, MAIN, SIDE);
    ID3D12GraphicsCommandList_ExecuteBundle(l, bundle);
    draw(l, 24 + RUN, 12 - RUN), paint(first, 24, 12, 1, 1);
    // The next list goes on with this pass.
    l = lists[1];
    target(l, MAIN, SIDE);
    draw(l, 36, 5), paint(first, 36, 5, 1, 1);
    third->side = 64 * (sized + 1);
    target(l, SIZED + (int)sized, third->side);
    clear(l, SIZED + sized, third, i + 7);
    draw(l, i % 40, 14), paint(third, i % 40, 14, 0, 1);
    ID3D12GraphicsCommandList_ExecuteIndirect(l, signature, RUN, arguments, 0, NULL, 0);
    ID3D12GraphicsCommandList_ExecuteIndirect(l, signature, RUN, buffer, RUN * sizeof(D3D12_DRAW_ARGUMENTS), NULL, 0);
    paint(third, INDIRECT, 2 * RUN, 0, 1);
    target(l, SECOND, SIDE);
    draw(l, 63, 1), paint(second, 63, 1, 0, 1);
    transition(l, backs[back], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    target(l, SIZED + SIZES + (int)back, 64);
    clear(l, SIZED + SIZES + back, NULL, i);
    draw(l, 0, 2);
    transition(l, backs[back], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    transition(l, arguments, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COPY_DEST);
    for (UINT p = 0; p < PICTURES; ++p) {
        ID3D12Resource *image = images[p == SIZED ? SIZED + sized : p];
        const UINT side = now[p].side;
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = image, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX},
            to = {.pResource = read[i % LATE], .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, .PlacedFootprint = {
                (UINT64)p * PICTURE, {DXGI_FORMAT_R8G8B8A8_UNORM, side, side, 1, ROW}}};
        transition(l, image, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyTextureRegion(l, &to, 0, 0, 0, &from, NULL);
        transition(l, image, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        known[i % LATE][p] = now[p];
    }
    return SUCCEEDED(ID3D12GraphicsCommandList_Close(lists[0])) && SUCCEEDED(ID3D12GraphicsCommandList_Close(lists[1]));
}

static uint64_t compare(UINT i) {
    void *mapped;
    if (FAILED(ID3D12Fence_SetEventOnCompletion(fence, i + 1, NULL)) ||
        FAILED(ID3D12Resource_Map(read[i % LATE], 0, NULL, &mapped)))
        return 20;
    uint64_t error = 0;
    for (UINT p = 0; p < PICTURES; ++p) {
        const Picture *k = &known[i % LATE][p];
        const UINT cell = k->side / CELLS;
        for (UINT y = 0; y < k->side && !error; ++y) {
            const uint32_t *row = (const uint32_t *)((const uint8_t *)mapped + p * PICTURE + y * ROW);
            for (UINT x = 0; x < k->side && !error; ++x)
                if (row[x] != k->color[y / cell * CELLS + x / cell])
                    error = 0xeeull << 56 | (uint64_t)i << 32 | (uint64_t)p << 24 | y << 12 | x;
        }
    }
    ID3D12Resource_Unmap(read[i % LATE], 0, NULL);
    return error;
}

static int memory(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC d = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &d, state, NULL, &IID_ID3D12Resource, (void **)out));
}

static int image(UINT side, DXGI_FORMAT format, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC d = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = side, .Height = side,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &d, state, NULL, &IID_ID3D12Resource, (void **)out));
}

static int pipelines(void) {
    ID3DBlob *blob;
    if (FAILED(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root)))
        return 0;
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&plain)))
        return 0;
    desc.DepthStencilState.DepthEnable = TRUE;
    desc.DepthStencilState.DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL;
    desc.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS_EQUAL;
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&deep)))
        return 0;
    desc.NumRenderTargets = 0;
    desc.RTVFormats[0] = DXGI_FORMAT_UNKNOWN;
    desc.PS = (D3D12_SHADER_BYTECODE){NULL, 0};
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = 0;
    return SUCCEEDED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&only));
}

// The arguments of the indirect draws, then all rectangles, and the bundle that draws some.
static int contents(void) {
    enum { START = 256 };
    void *mapped;
    ID3D12CommandAllocator *pool;
    if (!memory(D3D12_HEAP_TYPE_DEFAULT, START, D3D12_RESOURCE_STATE_COPY_DEST, &arguments) ||
        !memory(D3D12_HEAP_TYPE_UPLOAD, START + RECTS * 6 * 32, D3D12_RESOURCE_STATE_GENERIC_READ, &buffer) ||
        FAILED(ID3D12Resource_Map(buffer, 0, NULL, &mapped)))
        return 0;
    for (UINT i = 0; i < 2 * RUN; ++i)
        ((volatile D3D12_DRAW_ARGUMENTS *)mapped)[i] = (D3D12_DRAW_ARGUMENTS){6, 1, 6 * (INDIRECT + i), 0};
    volatile float *out = (volatile float *)((uint8_t *)mapped + START);
    for (UINT i = 0; i < RECTS; ++i) {
        static const uint8_t corners[6][2] = {{0, 0}, {1, 0}, {0, 1}, {0, 1}, {1, 0}, {1, 1}};
        const Rect r = rect(i);
        for (UINT k = 0; k < 6; ++k) {
            *out++ = (float)(r.x + corners[k][0] * r.w) / (CELLS / 2) - 1;
            *out++ = 1 - (float)(r.y + corners[k][1] * r.h) / (CELLS / 2);
            *out++ = r.z;
            *out++ = 1;
            for (UINT c = 0; c < 4; ++c)
                *out++ = (float)(r.color >> 8 * c & 255) / 255;
        }
    }
    vertices = (D3D12_VERTEX_BUFFER_VIEW){ID3D12Resource_GetGPUVirtualAddress(buffer) + START, RECTS * 6 * 32, 32};
    const D3D12_COMMAND_LIST_TYPE type = D3D12_COMMAND_LIST_TYPE_BUNDLE;
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, type, pool, deep, &IID_ID3D12GraphicsCommandList, (void **)&bundle)))
        return 0;
    prepare(bundle);
    draw(bundle, 24, RUN);
    return SUCCEEDED(ID3D12GraphicsCommandList_Close(bundle));
}

uint64_t entry(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const DXGI_SWAP_CHAIN_DESC1 display = {.Width = 64, .Height = 64, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = BACKS, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    const D3D12_INDIRECT_ARGUMENT_DESC argument = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW};
    const D3D12_COMMAND_SIGNATURE_DESC draws = {sizeof(D3D12_DRAW_ARGUMENTS), 1, &argument, 0};
    const D3D12_DESCRIPTOR_HEAP_DESC rtvs = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                                             .NumDescriptors = SIZED + SIZES + BACKS};
    const D3D12_DESCRIPTOR_HEAP_DESC dsvs = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_DSV, .NumDescriptors = 1};
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    IDXGISwapChain3 *swap;
    ID3D12Resource *depth;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&gate)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &display, NULL, NULL,
                                                    &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)))
        return 1;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &rtvs, &IID_ID3D12DescriptorHeap, (void **)&colors)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &dsvs, &IID_ID3D12DescriptorHeap, (void **)&depths)) ||
        FAILED(ID3D12Device_CreateCommandSignature(dev, &draws, NULL, &IID_ID3D12CommandSignature, (void **)&signature)) ||
        !pipelines() || !contents())
        return 2;
    for (UINT i = 0; i < SIZED + SIZES; ++i) {
        if (!image(i < SIZED ? SIDE : 64 * (i - SIZED + 1), DXGI_FORMAT_R8G8B8A8_UNORM,
                   D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET, &images[i]))
            return 3;
        ID3D12Device_CreateRenderTargetView(dev, images[i], NULL, color_view(i));
    }
    if (!image(SIDE, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth))
        return 4;
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, depth_view());
    for (UINT i = 0; i < BACKS; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(swap, i, &IID_ID3D12Resource, (void **)&backs[i])))
            return 5;
        ID3D12Device_CreateRenderTargetView(dev, backs[i], NULL, color_view(SIZED + SIZES + i));
    }
    for (UINT i = 0; i < 2 * LATE; ++i)
        if ((i < LATE && !memory(D3D12_HEAP_TYPE_READBACK, PICTURES * PICTURE, D3D12_RESOURCE_STATE_COPY_DEST, &read[i])) ||
            FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)&pools[i / LATE][i % LATE])))
            return 6;
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[i][0], NULL, &IID_ID3D12GraphicsCommandList,
                                                  (void **)&lists[i])) ||
            FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
            return 7;
    now[MAIN].side = now[SECOND].side = SIDE;
    // A frame is looked at when the GPU is done with it, some frames later.
    for (UINT i = 0; i < FRAMES + LATE; ++i) {
        const uint64_t error = i < LATE ? 0 : compare(i - LATE);
        if (error)
            return error;
        if (i >= FRAMES)
            continue;
        const int waits = i % 16 == 9;
        if (!record(i, IDXGISwapChain3_GetCurrentBackBufferIndex(swap)) ||
            (waits && FAILED(ID3D12CommandQueue_Wait(queue, gate, i))))
            return 8;
        ID3D12CommandList *both[] = {(ID3D12CommandList *)lists[0], (ID3D12CommandList *)lists[1]};
        ID3D12CommandQueue_ExecuteCommandLists(queue, 2, both);
        if (FAILED(ID3D12CommandQueue_Signal(queue, fence, i + 1)) || FAILED(IDXGISwapChain3_Present(swap, 0, 0)) ||
            (waits && FAILED(ID3D12Fence_Signal(gate, i))))
            return 9;
    }
    return 0x50415312;
}
