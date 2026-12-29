// Direct3D 11 and 12 at once in one program, as when an overlay or a video player
// draws beside the game. Each has a device of its own. One goes on drawing in its
// thread while the other opens its device, draws and closes it again, and nothing
// that Black keeps for one of them may reach the other. With 11, the clears wait
// for the pass that draws and the copies are read later. With 12, the four samples
// of an image are resolved and then forgotten.
#include "pipeline12.h"
#include <d3d11.h>

#define RES(p) ((ID3D11Resource *)(p))
#define TRY(call) do { if (FAILED(call)) return __LINE__; } while (0)
enum { SIDE = 64, PITCH = 256, STAGES = 3, FRAMES = 40, VISITS = 3 };

// The left half of a target.
static const float corners[6][8] = {{-1, -1, .5f, 1, 0, 1, 0, 1}, {-1, 1, .5f, 1, 0, 1, 0, 1}, {0, 1, .5f, 1, 0, 1, 0, 1},
                                    {-1, -1, .5f, 1, 0, 1, 0, 1}, {0, 1, .5f, 1, 0, 1, 0, 1}, {0, -1, .5f, 1, 0, 1, 0, 1}};

// Neighbouring frames do not look the same.
static UINT shade(UINT i) { return 0xff000000u | (i * 0x2b5f35 & 0xffffff); }

static void color(UINT i, float out[4]) {
    for (UINT c = 0; c < 4; ++c)
        out[c] = (float)(shade(i) >> 8 * c & 255) / 255;
}

static int shows(const void *data, UINT pitch, UINT i) {
    for (UINT p = 0; p < SIDE * SIDE; ++p)
        if (((const UINT *)((const BYTE *)data + p / SIDE * pitch))[p % SIDE] !=
            (p % SIDE < SIDE / 2 ? 0xff00ff00 : shade(i)))
            return 0;
    return 1;
}

static ID3D11Device *dev11;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *image[2], *stage[STAGES];
static ID3D11RenderTargetView *view[2];
static ID3D11Buffer *mesh;
static ID3D11InputLayout *layout;
static ID3D11VertexShader *vertex;
static ID3D11PixelShader *pixel;

static UINT open11(void) {
    D3D11_TEXTURE2D_DESC info = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
    const D3D11_BUFFER_DESC buffer = {.ByteWidth = sizeof(corners), .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    const D3D11_SUBRESOURCE_DATA data = {corners, 0, 0};
    const D3D11_INPUT_ELEMENT_DESC elements[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0}};
    const D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    const UINT stride = sizeof(*corners), offset = 0;
    TRY(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev11, NULL, &ctx));
    for (UINT i = 0; i < 2; ++i) {
        TRY(ID3D11Device_CreateTexture2D(dev11, &info, NULL, &image[i]));
        TRY(ID3D11Device_CreateRenderTargetView(dev11, RES(image[i]), NULL, &view[i]));
    }
    info.BindFlags = 0;
    info.Usage = D3D11_USAGE_STAGING;
    info.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    for (UINT i = 0; i < STAGES; ++i)
        TRY(ID3D11Device_CreateTexture2D(dev11, &info, NULL, &stage[i]));
    TRY(ID3D11Device_CreateBuffer(dev11, &buffer, &data, &mesh));
    TRY(ID3D11Device_CreateInputLayout(dev11, elements, 2, vs12, sizeof(vs12), &layout));
    TRY(ID3D11Device_CreateVertexShader(dev11, vs12, sizeof(vs12), NULL, &vertex));
    TRY(ID3D11Device_CreatePixelShader(dev11, linear12, sizeof(linear12), NULL, &pixel));
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &mesh, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
    return 0;
}

static void clear11(UINT target, UINT i) {
    float value[4];
    color(i, value);
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view[target], NULL);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view[target], value);
}

static UINT frame11(UINT i) {
    const UINT old = i - (STAGES - 1);
    D3D11_MAPPED_SUBRESOURCE map;
    HRESULT hr;
    clear11(0, i);
    clear11(1, i + 1);
    for (UINT target = 0; target < 2; ++target) {
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view[target], NULL);
        ID3D11DeviceContext_Draw(ctx, 6, 0);
    }
    ID3D11DeviceContext_CopyResource(ctx, RES(stage[i % STAGES]), RES(image[i & 1]));
    if (i < STAGES - 1)
        return 0;
    do
        hr = ID3D11DeviceContext_Map(ctx, RES(stage[old % STAGES]), 0, D3D11_MAP_READ,
                                     old & 2 ? D3D11_MAP_FLAG_DO_NOT_WAIT : 0, &map);
    while (hr == DXGI_ERROR_WAS_STILL_DRAWING);
    TRY(hr);
    const int right = shows(map.pData, map.RowPitch, old + (old & 1));
    ID3D11DeviceContext_Unmap(ctx, RES(stage[old % STAGES]), 0);
    return right ? 0 : __LINE__;
}

static void close11(void) {
    // Nobody submits this one.
    clear11(0, 0);
    ID3D11DeviceContext_ClearState(ctx);
    ID3D11PixelShader_Release(pixel);
    ID3D11VertexShader_Release(vertex);
    ID3D11InputLayout_Release(layout);
    ID3D11Buffer_Release(mesh);
    for (UINT i = 0; i < STAGES; ++i)
        ID3D11Texture2D_Release(stage[i]);
    for (UINT i = 0; i < 2; ++i) {
        ID3D11RenderTargetView_Release(view[i]);
        ID3D11Texture2D_Release(image[i]);
    }
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(dev11);
}

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12PipelineState *pipeline;
static ID3D12DescriptorHeap *targets;
static ID3D12Resource *upload, *readback, *samples, *average;
static UINT64 value;

static HRESULT resource(D3D12_HEAP_TYPE type, UINT count, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC texture = {
        .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE, .DepthOrArraySize = 1,
        .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {count, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    const D3D12_RESOURCE_DESC buffer = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = PITCH * SIDE, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return ID3D12Device_CreateCommittedResource(dev, &heap, 0, count ? &texture : &buffer, state, NULL,
                                                &IID_ID3D12Resource, (void **)out);
}

static UINT open12(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    const D3D12_DESCRIPTOR_HEAP_DESC one = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    ID3DBlob *blob;
    void *data;
    TRY(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev));
    TRY(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue));
    TRY(ID3D12Device_CreateFence(dev, value = 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence));
    TRY(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool));
    TRY(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list));
    TRY(ID3D12GraphicsCommandList_Close(list));
    TRY(D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL));
    TRY(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                         &IID_ID3D12RootSignature, (void **)&root));
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    desc.RasterizerState.MultisampleEnable = TRUE;
    desc.SampleDesc.Count = 4;
    TRY(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pipeline));
    TRY(resource(D3D12_HEAP_TYPE_UPLOAD, 0, D3D12_RESOURCE_STATE_GENERIC_READ, &upload));
    TRY(resource(D3D12_HEAP_TYPE_READBACK, 0, D3D12_RESOURCE_STATE_COPY_DEST, &readback));
    TRY(resource(D3D12_HEAP_TYPE_DEFAULT, 4, D3D12_RESOURCE_STATE_RENDER_TARGET, &samples));
    TRY(resource(D3D12_HEAP_TYPE_DEFAULT, 1, D3D12_RESOURCE_STATE_COPY_SOURCE, &average));
    TRY(ID3D12Device_CreateDescriptorHeap(dev, &one, &IID_ID3D12DescriptorHeap, (void **)&targets));
    ID3D12Device_CreateRenderTargetView(dev, samples, NULL, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(targets));
    TRY(ID3D12Resource_Map(upload, 0, NULL, &data));
    __builtin_memcpy(data, corners, sizeof(corners));
    ID3D12Resource_Unmap(upload, 0, NULL);
    return 0;
}

static void draw12(UINT i) {
    const D3D12_VERTEX_BUFFER_VIEW vertices = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(corners), sizeof(*corners)};
    const D3D12_CPU_DESCRIPTOR_HANDLE target = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(targets);
    const D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT all = {0, 0, SIDE, SIDE};
    float clear[4];
    color(i, clear);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target, clear, 0, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &target, FALSE, NULL);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &all);
    ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
}

static UINT frame12(UINT i) {
    const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = average};
    const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, PITCH}}};
    const D3D12_RANGE none = {0, 0};
    // Now and then the samples have to show again what the frame before drew.
    const UINT again = i % 32 == 31;
    void *data;
    TRY(ID3D12CommandAllocator_Reset(pool));
    TRY(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
    if (!again)
        draw12(i);
    transition(list, samples, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    transition(list, average, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, average, 0, samples, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    transition(list, average, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    transition(list, samples, D3D12_RESOURCE_STATE_RESOLVE_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    TRY(ID3D12GraphicsCommandList_Close(list));
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList *const *)&list);
    TRY(ID3D12CommandQueue_Signal(queue, fence, ++value));
    TRY(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
    TRY(ID3D12Resource_Map(readback, 0, NULL, &data));
    const int right = shows(data, PITCH, i - again);
    ID3D12Resource_Unmap(readback, 0, &none);
    return right ? 0 : __LINE__;
}

static void close12(void) {
    ID3D12DescriptorHeap_Release(targets);
    ID3D12Resource_Release(average);
    ID3D12Resource_Release(samples);
    ID3D12Resource_Release(readback);
    ID3D12Resource_Release(upload);
    ID3D12PipelineState_Release(pipeline);
    ID3D12RootSignature_Release(root);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12CommandAllocator_Release(pool);
    ID3D12Fence_Release(fence);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
}

typedef struct {
    UINT (*open)(void), (*frame)(UINT);
    void (*close)(void);
} Api;
static const Api apis[2] = {{open11, frame11, close11}, {open12, frame12, close12}};
static volatile LONG over;

static DWORD WINAPI stay(void *arg) {
    const Api *api = arg;
    UINT found = 0;
    for (UINT i = 0; !found && !over; ++i)
        found = api->frame(i);
    return found;
}

// The line that failed, or 0.
static DWORD together(const Api *stays, const Api *visits) {
    DWORD found = stays->open(), other;
    if (found)
        return found;
    over = 0;
    HANDLE thread = CreateThread(NULL, 0, stay, (void *)stays, 0, NULL);
    for (UINT visit = 0; !found && visit < VISITS; ++visit) {
        found = visits->open();
        for (UINT i = 0; !found && i < FRAMES; ++i)
            found = visits->frame(i);
        if (!found)
            visits->close();
    }
    over = 1;
    if (WaitForSingleObject(thread, INFINITE) || !GetExitCodeThread(thread, &other))
        return __LINE__;
    CloseHandle(thread);
    stays->close();
    return found ? found : other;
}

uint64_t entry(void) {
    for (UINT i = 0; i < 2; ++i) {
        const DWORD found = together(&apis[i], &apis[!i]);
        if (found)
            return 0xbad0000 | i << 12 | found;
    }
    return 0xa9150b07;
}
