// What a game finds in the samples of an image after resolving them. Black may
// not store them when it expects a clear, see samples.rs, so here the clear comes
// many times in a row and then it does not.
#include "pipeline12.h"
#ifdef BLACK_HEAP
#include "raw12.h"
#endif

#ifdef BLACK_TILES
// A GPU that draws by tiles writes the first ones before it reads for the last.
enum { W = 1024, H = 768, PITCH = 8192, FORMATS = 1 };
#else
enum { W = 64, H = 48, PITCH = 512, FORMATS = 5 };
#endif
enum { SAVED = PITCH * H, HABIT = 20, SEEDS = 31, NONE = SEEDS };
static const D3D12_RESOURCE_STATES RT = D3D12_RESOURCE_STATE_RENDER_TARGET;
static const D3D12_RESOURCE_STATES READ = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
static const DXGI_FORMAT formats[] = {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
                                      DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R11G11B10_FLOAT};
static const float limits[] = {255, 255, 1, 1023, 1};

typedef struct {
    float at[4], color[4];
} Vertex;
typedef struct {
    Vertex paint[FORMATS][SEEDS][3], mirror[3];
    UINT64 granted;
    UINT first[9]; // Tells raw_heap to use the first image and the first sampler of the heaps.
} Upload;
static const float corners[3][2] = {{-0.9f, 0.85f}, {0.8f, 0.3f}, {-0.4f, -0.95f}};
static const float screen[3][2] = {{-1, 1}, {3, 1}, {-1, -3}};

static ID3D12Device *dev;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool, *pools[2];
static ID3D12GraphicsCommandList *list, *lists[2];
static ID3D12Fence *fence;
static ID3D12RootSignature *root;
static ID3D12DescriptorHeap *targets, *depths, *textures;
static ID3D12Resource *upload, *readback, *samples, *average, *other, *depth, *spare;
static ID3D12PipelineState *flat[FORMATS], *mirror[FORMATS], *slice_mirror, *deep, *single;
static BYTE cover[H][W]; // How many samples of each pixel the triangle covers.
static UINT f, slice, failed; // The average is this slice of an array, or a whole image.
static UINT rows[2] = {0, H}; // The first that is compared and the end.

static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {
    .ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
    .Filter = D3D12_FILTER_MIN_MAG_MIP_POINT,
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
static const D3D12_INPUT_ELEMENT_DESC textured[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};

// Every average of four samples is a whole number, which all the formats hold.
static int level(UINT seed) { return 4 * ((int)seed + 1); }

static int resource(D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                                          &IID_ID3D12Resource, (void **)out));
}

static int buffer(D3D12_HEAP_TYPE type, UINT bytes, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_RESOURCE_DESC info = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    return resource(type, &info, state, out);
}

static int image(UINT count, DXGI_FORMAT format, D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_RESOURCE_DESC info = {
        .Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = W, .Height = H, .DepthOrArraySize = (UINT16)(slice + 1),
        .MipLevels = 1, .Format = format, .SampleDesc = {count, 0},
        .Flags = state == D3D12_RESOURCE_STATE_DEPTH_WRITE ? D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
                                                           : D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    return resource(D3D12_HEAP_TYPE_DEFAULT, &info, state, out);
}

static int heap(D3D12_DESCRIPTOR_HEAP_TYPE type, UINT count, ID3D12DescriptorHeap **out) {
    const D3D12_DESCRIPTOR_HEAP_DESC info = {
        .Type = type, .NumDescriptors = count,
        .Flags = type <= D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER ? D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE : 0};
    return SUCCEEDED(ID3D12Device_CreateDescriptorHeap(dev, &info, &IID_ID3D12DescriptorHeap, (void **)out));
}

static D3D12_CPU_DESCRIPTOR_HANDLE target(UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(targets);
    at.ptr += index * ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    return at;
}

static D3D12_CPU_DESCRIPTOR_HANDLE behind(UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(depths);
    at.ptr += index * ID3D12Device_GetDescriptorHandleIncrementSize(dev, D3D12_DESCRIPTOR_HEAP_TYPE_DSV);
    return at;
}

static int open(int with_depth) {
    if (!image(4, formats[f], RT, &samples) || !image(1, formats[f], READ, &average) || !image(1, formats[f], READ, &other))
        return 0;
    ID3D12Device_CreateRenderTargetView(dev, samples, NULL, target(0));
    ID3D12Device_CreateRenderTargetView(dev, average, NULL, target(1));
    ID3D12Device_CreateRenderTargetView(dev, other, NULL, target(2));
    ID3D12Device_CreateShaderResourceView(dev, average, NULL, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(textures));
    if (!with_depth)
        return 1;
    if (!image(4, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth) ||
        !image(4, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_STATE_DEPTH_WRITE, &spare))
        return 0;
    ID3D12Device_CreateDepthStencilView(dev, depth, NULL, behind(0));
    ID3D12Device_CreateDepthStencilView(dev, spare, NULL, behind(1));
    return 1;
}

static void drop(ID3D12Resource **image) {
    if (*image)
        ID3D12Resource_Release(*image);
    *image = NULL;
}

static void close(void) {
    drop(&average);
    drop(&samples);
    drop(&other);
    drop(&depth);
    drop(&spare);
    slice = 0;
}

// From now on the average is the second slice of an array.
static int layered(void) {
    const D3D12_SHADER_RESOURCE_VIEW_DESC view = {
        .Format = formats[f], .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Texture2DArray = {.MipLevels = 1, .FirstArraySlice = 1, .ArraySize = 1}};
    drop(&average);
    slice = 1;
    if (!image(1, formats[f], READ, &average))
        return 0;
    ID3D12Device_CreateShaderResourceView(dev, average, &view, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(textures));
    return 1;
}

static void begin(void) {
    static const D3D12_RECT all = {0, 0, W, H};
    const D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(Upload), sizeof(Vertex)};
    failed |= FAILED(ID3D12CommandAllocator_Reset(pool)) || FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &textures);
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(textures));
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &all);
}

static void run(UINT count, ID3D12GraphicsCommandList *const *these) {
    static UINT64 value;
    for (UINT i = 0; i < count; ++i)
        failed |= FAILED(ID3D12GraphicsCommandList_Close(these[i]));
    ID3D12CommandQueue_ExecuteCommandLists(queue, count, (ID3D12CommandList *const *)these);
    failed |= FAILED(ID3D12CommandQueue_Signal(queue, fence, ++value)) ||
              FAILED(ID3D12Fence_SetEventOnCompletion(fence, value, NULL));
}

static void end(void) { run(1, &list); }

static void use_list(UINT index) { list = lists[index], pool = pools[index]; }

static void clear(UINT seed, UINT index, const D3D12_RECT *part) {
    const float color[] = {(float)(124 - level(seed)) / limits[f], (float)level(seed) / limits[f], 0, 1};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, target(index), color, part != NULL, part);
}

static void clear_depth(UINT index) {
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, behind(index), D3D12_CLEAR_FLAG_DEPTH, 1, 0, 0, NULL);
}

static void draw(ID3D12PipelineState *pipeline, UINT first, float z) {
    const D3D12_VIEWPORT view = {0, 0, W, H, z, z};
    const D3D12_CPU_DESCRIPTOR_HANDLE color = target(0), own = behind(0);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &color, FALSE, depth ? &own : NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &view);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, first, 0);
}

// The predicate always skips it, so it says nothing about the pass that is open.
static void skipped_draw(ID3D12PipelineState *pipeline, UINT color, UINT with_depth) {
    const D3D12_CPU_DESCRIPTOR_HANDLE at = target(color), z = behind(1);
    ID3D12GraphicsCommandList_SetPredication(list, upload, offsetof(Upload, granted), D3D12_PREDICATION_OP_NOT_EQUAL_ZERO);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &at, FALSE, with_depth ? &z : NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    ID3D12GraphicsCommandList_SetPredication(list, NULL, 0, D3D12_PREDICATION_OP_EQUAL_ZERO);
}

static void paint(ID3D12PipelineState *pipeline, UINT seed, float z) { draw(pipeline, 3 * (f * SEEDS + seed), z); }

static void resolve(ID3D12Resource *to) {
    transition(list, samples, RT, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    transition(list, to, READ, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    ID3D12GraphicsCommandList_ResolveSubresource(list, to, to == average ? slice : 0, samples, 0, formats[f]);
    transition(list, to, D3D12_RESOURCE_STATE_RESOLVE_DEST, READ);
    transition(list, samples, D3D12_RESOURCE_STATE_RESOLVE_SOURCE, RT);
}

static void save(ID3D12Resource *from, UINT slot) {
    const D3D12_TEXTURE_COPY_LOCATION source = {.pResource = from, .SubresourceIndex = from == average ? slice : 0};
    const D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {slot * SAVED, {formats[f], W, H, 1, PITCH}}};
    transition(list, from, READ, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &source, NULL);
    transition(list, from, D3D12_RESOURCE_STATE_COPY_SOURCE, READ);
}

static void frame(UINT seed) {
    clear(seed, 0, NULL);
    paint(flat[f], seed, 0);
    resolve(average);
}

// The last frame has this seed. No two of them look the same.
static void habit(UINT last) {
    for (UINT i = HABIT; i--;) {
        begin();
        frame((last + i) % SEEDS);
        end();
    }
}

// A resolve on its own shows what the samples were.
static void reveal(void) {
    begin();
    resolve(other);
    save(other, 0);
    end();
}

// The whole number that a float without sign holds, or -1.
static int whole(UINT bits, int mantissa) {
    const int value = 1 << mantissa | (bits & ((1 << mantissa) - 1));
    const int shift = 15 + mantissa - (int)(bits >> mantissa);
    if (!bits)
        return 0;
    if (shift < 0 || shift > mantissa || value & ((1 << shift) - 1))
        return -1;
    return value >> shift;
}

static void read_levels(const BYTE *row, UINT x, int level[2]) {
    const UINT v = ((const UINT *)row)[x];
    const uint16_t *half = (const uint16_t *)row + 4 * x;
    switch (formats[f]) {
    case DXGI_FORMAT_R16G16B16A16_FLOAT: level[0] = whole(half[0], 10), level[1] = whole(half[1], 10); break;
    case DXGI_FORMAT_R11G11B10_FLOAT: level[0] = whole(v & 2047, 6), level[1] = whole(v >> 11 & 2047, 6); break;
    case DXGI_FORMAT_R10G10B10A2_UNORM: level[0] = v & 1023, level[1] = v >> 10 & 1023; break;
    case DXGI_FORMAT_B8G8R8A8_UNORM: level[0] = v >> 16 & 255, level[1] = v >> 8 & 255; break;
    default: level[0] = v & 255, level[1] = v >> 8 & 255;
    }
}

typedef struct {
    UINT front, back; // The seeds of the triangle and of what is behind it.
    UINT start, end;  // Columns.
    int flipped, inside; // Mirrored, and only the pixels that the triangle covers whole or not at all.
} View;

static UINT differs(UINT slot, View view) {
    const D3D12_RANGE read = {slot * SAVED, (slot + 1) * SAVED}, none = {0, 0};
    UINT found = 0;
    BYTE *data;
    if (failed || FAILED(ID3D12Resource_Map(readback, 0, &read, (void **)&data)))
        return 1;
    for (UINT y = rows[0]; y < rows[1] && !found; ++y)
        for (UINT x = view.start; x < view.end; ++x) {
            const int count = cover[y][view.flipped ? W - 1 - x : x], k = view.front == NONE ? 0 : count;
            int got[2];
            if (view.inside && count & 3)
                continue;
            read_levels(data + slot * SAVED + y * PITCH, x, got);
            const int front = view.front == NONE ? 0 : level(view.front), back = level(view.back);
            if (got[0] != (k * front + (4 - k) * (124 - back)) / 4 || got[1] != (k * (124 - front) + (4 - k) * back) / 4) {
                found = 0x80000000u | y << 24 | x << 16 | (got[0] & 255) << 8 | (got[1] & 255);
                break;
            }
        }
    ID3D12Resource_Unmap(readback, 0, &none);
    return found;
}

static UINT shows(UINT slot, UINT front, UINT back) { return differs(slot, (View){front, back, 0, W, 0, 0}); }

// The first image tells how many samples of every pixel are inside.
static int learn(void) {
    BYTE *data;
    UINT seen = 0;
    begin();
    frame(0);
    save(average, 0);
    end();
    if (failed || FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&data)))
        return 0;
    for (UINT y = 0; y < H; ++y)
        for (UINT x = 0; x < W; ++x) {
            int got[2];
            read_levels(data + y * PITCH, x, got);
            const int k = (120 - got[0]) / 29;
            cover[y][x] = (BYTE)k;
            seen |= 1u << (k & 31);
        }
    const D3D12_RANGE none = {0, 0};
    ID3D12Resource_Unmap(readback, 0, &none);
    return seen == 31 && !shows(0, 0, 0);
}

static UINT always_cleared(void) {
    UINT found;
    habit(3);
    begin();
    save(average, 0);
    end();
    if ((found = shows(0, 3, 3)))
        return found;
    reveal();
    if ((found = shows(0, 3, 3)))
        return found;
    // From now on Black should not take the samples for granted.
    habit(9);
    reveal();
    return shows(0, 9, 9);
}

static UINT drawn_on_top(void) {
    habit(5);
    begin();
    paint(flat[f], 17, 0);
    resolve(other);
    save(other, 0);
    end();
    return differs(0, (View){17, 5, 0, W, 0, 1});
}

static UINT average_overwritten(void) {
    habit(7);
    begin();
    transition(list, average, READ, RT);
    clear(20, 1, NULL);
    transition(list, average, RT, READ);
    resolve(other);
    save(other, 0);
    end();
    return shows(0, 7, 7);
}

static UINT average_overwritten_early(void) {
    habit(8);
    begin();
    frame(11);
    transition(list, average, READ, RT);
    clear(20, 1, NULL);
    transition(list, average, RT, READ);
    end();
    reveal();
    return shows(0, 11, 11);
}

static UINT average_released(void) {
    ID3D12Resource *later = NULL;
    habit(12);
    drop(&average);
    if (!image(1, formats[f], RT, &later))
        return 1;
    ID3D12Device_CreateRenderTargetView(dev, later, NULL, target(1));
    begin();
    clear(21, 1, NULL);
    end();
    reveal();
    drop(&later);
    return shows(0, 12, 12);
}

static UINT layer_released(void) {
    if (!layered())
        return 1;
    habit(12);
    drop(&average);
    reveal();
    return shows(0, 12, 12);
}

// Black cannot tell in time that the predicate lets this clear happen.
static UINT clear_predicated(void) {
    habit(13);
    begin();
    ID3D12GraphicsCommandList_SetPredication(list, upload, offsetof(Upload, granted), D3D12_PREDICATION_OP_EQUAL_ZERO);
    clear(22, 0, NULL);
    ID3D12GraphicsCommandList_SetPredication(list, NULL, 0, D3D12_PREDICATION_OP_EQUAL_ZERO);
    resolve(other);
    save(other, 0);
    end();
    return shows(0, NONE, 22);
}

static UINT part_cleared(void) {
    const D3D12_RECT left = {0, 0, W / 2, H};
    UINT found;
    habit(14);
    begin();
    clear(23, 0, &left);
    resolve(other);
    save(other, 0);
    end();
    if ((found = differs(0, (View){NONE, 23, 0, W / 2, 0, 0})))
        return found;
    return differs(0, (View){14, 14, W / 2, W, 0, 0});
}

static UINT twice_a_list(void) {
    UINT found;
    for (UINT i = 0; i < HABIT; ++i) {
        begin();
        frame(i);
        save(average, 0);
        frame(i + 7);
        save(average, 1);
        end();
        if ((found = shows(0, i, i)) || (found = shows(1, i + 7, i + 7)))
            return found;
    }
    reveal();
    if ((found = shows(0, HABIT + 6, HABIT + 6)))
        return found;
    begin();
    frame(2);
    resolve(other);
    save(average, 0);
    save(other, 1);
    end();
    return (found = shows(0, 2, 2)) ? found : shows(1, 2, 2);
}

// The pass that ends in the resolve reads the image that takes its result.
static void read_average(ID3D12PipelineState *pipeline) {
    begin();
    frame(15);
    clear(4, 0, NULL);
    paint(flat[f], 4, 0);
    draw(pipeline, offsetof(Upload, mirror) / sizeof(Vertex), 0);
}

static UINT mirrored(void) {
    resolve(average);
    save(average, 0);
    end();
    return differs(0, (View){15, 15, 0, W, 1, 0});
}

static UINT average_read(void) {
    read_average(mirror[f]);
    return mirrored();
}

static UINT layer_read(void) {
    if (!layered())
        return 1;
    read_average(slice_mirror);
    return mirrored();
}

static UINT average_read_before_skipped(void) {
    read_average(mirror[f]);
    transition(list, other, READ, RT);
    skipped_draw(single, 2, 0);
    transition(list, other, RT, READ);
    return mirrored();
}

// The pass stays open from one list to the next, which only resolves, or draws a
// little more first.
static UINT average_read_by_last_list(UINT more) {
    static const D3D12_RECT nothing = {0, 0, 1, 1};
    UINT found;
    read_average(mirror[f]);
    use_list(1);
    begin();
    if (more) {
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &nothing);
        paint(flat[f], 0, 0);
    }
    resolve(average);
    save(average, 0);
    run(2, lists);
    found = differs(0, (View){15, 15, 0, W, 1, 0});
    use_list(0);
    return found;
}

static UINT next_list_resolves(void) { return average_read_by_last_list(0); }
static UINT next_list_draws(void) { return average_read_by_last_list(1); }

static int pipeline(ID3D12PipelineState **out) {
    return SUCCEEDED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)out));
}

#ifdef BLACK_HEAP
static ID3D12RootSignature *direct_root;
static ID3D12DescriptorHeap *samplers;
static ID3D12PipelineState *texel; // Fills the target with one texel of an image.

static int heap_pipeline(void) {
    static const D3D12_ROOT_PARAMETER parameters[] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {1, 1}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {14, 0, 2},
         .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL}};
    static const D3D12_ROOT_SIGNATURE_DESC direct = {
        2, parameters, 0, NULL, D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED |
                                D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED};
    static const D3D12_SAMPLER_DESC wrap = {
        .AddressU = D3D12_TEXTURE_ADDRESS_MODE_WRAP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1, .MaxLOD = D3D12_FLOAT32_MAX};
    ID3DBlob *blob;
    if (FAILED(D3D12SerializeRootSignature(&direct, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&direct_root)) ||
        !heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, 1, &samplers))
        return 0;
    ID3D12Device_CreateSampler(dev, &wrap, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(samplers));
    desc.pRootSignature = direct_root;
    desc.VS = (D3D12_SHADER_BYTECODE){raw_vs, sizeof(raw_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){raw_heap, sizeof(raw_heap)};
    desc.InputLayout.NumElements = 0;
    return pipeline(&texel);
}

static int use_heaps(void) {
    static const UINT none[2];
    if (!texel && !heap_pipeline())
        return 0;
    ID3D12DescriptorHeap *both[] = {textures, samplers};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, both);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, direct_root);
    ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(
        list, 0, ID3D12Resource_GetGPUVirtualAddress(upload) + offsetof(Upload, first));
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 1, 2, none, 0);
    return 1;
}

// No binding names the average: only the heap does. A band takes the color of one
// texel above it, which has to be there until the pass ends. When it is not, that
// shows in most of the passes that are long enough.
static UINT average_read_by_index(void) {
    static const D3D12_RECT band = {0, H * 9 / 16, W, H * 3 / 4};
    UINT found = 0;
    rows[0] = band.top, rows[1] = band.bottom;
    for (UINT i = 0; i < 10 && !found; ++i) {
        begin();
        frame(15);
        end();
        begin();
        clear(4, 0, NULL);
        paint(flat[f], 4, 0);
        failed |= !use_heaps();
        ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &band);
        for (UINT j = 0; j < 600; ++j)
            draw(texel, 0, 0);
        resolve(average);
        save(average, 0);
        end();
        // The texel is inside of the triangle, whose color these two seeds share.
        found = shows(0, 15, 14);
    }
    rows[0] = 0, rows[1] = H;
    return found;
}

// A barrier that finds the pass open waits when it ends, which here is the resolve.
// No pixel tells whether it did: tools/check-tiles12 looks at the call before the
// only copy between buffers.
static UINT waits_after_resolve(void) {
    ID3D12Resource *words = NULL, *out = NULL;
    if (!buffer(D3D12_HEAP_TYPE_DEFAULT, 256, READ, &words) ||
        !buffer(D3D12_HEAP_TYPE_READBACK, 256, D3D12_RESOURCE_STATE_COPY_DEST, &out))
        return 1;
    begin();
    transition(list, other, READ, D3D12_RESOURCE_STATE_RESOLVE_DEST);
    clear(4, 0, NULL);
    failed |= !use_heaps();
    draw(texel, 0, 0);
    transition(list, words, READ, D3D12_RESOURCE_STATE_COPY_DEST);
    transition(list, samples, RT, D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    ID3D12GraphicsCommandList_ResolveSubresource(list, other, 0, samples, 0, formats[f]);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, out, 0, upload, 0, 256);
    end();
    drop(&words);
    drop(&out);
    return 0;
}
#endif

// The second triangle is behind the first, whose depth has to be there.
static UINT depth_kept(void) {
    UINT found;
    begin();
    clear_depth(0);
    clear(16, 0, NULL);
    paint(deep, 16, 0.25f);
    resolve(average);
    clear(18, 0, NULL);
    paint(deep, 19, 0.75f);
    resolve(other);
    save(other, 0);
    clear_depth(0);
    clear(24, 0, NULL);
    paint(deep, 25, 0.75f);
    resolve(other);
    save(other, 1);
    end();
    return (found = shows(0, NONE, 18)) ? found : shows(1, 25, 24);
}

// The depth that a clear follows is not the one of the pass.
static UINT depth_skipped(void) {
    begin();
    clear_depth(0);
    clear(16, 0, NULL);
    paint(deep, 16, 0.25f);
    skipped_draw(deep, 0, 1);
    resolve(average);
    clear_depth(1);
    clear(18, 0, NULL);
    paint(deep, 19, 0.75f);
    resolve(other);
    save(other, 0);
    end();
    return shows(0, NONE, 18);
}

// Without dynamic rendering a pass of its own clears an image with mips, once something
// has been drawn in that format. The second clear finds that pass before it starts.
static UINT mips_cleared_twice(void) {
    const D3D12_CPU_DESCRIPTOR_HANDLE color = target(2);
    const D3D12_VIEWPORT view = {0, 0, W, H, 0, 0};
    D3D12_RESOURCE_DESC info = ID3D12Resource_GetDesc(other);
    info.MipLevels = 2;
    drop(&other);
    if (!resource(D3D12_HEAP_TYPE_DEFAULT, &info, RT, &other))
        return 1;
    ID3D12Device_CreateRenderTargetView(dev, other, NULL, color);
    ID3D12Device_CreateShaderResourceView(dev, other, NULL, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(textures));
    begin();
    clear(3, 2, NULL);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &color, FALSE, NULL);
    ID3D12GraphicsCommandList_SetPipelineState(list, single);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &view);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    frame(15);
    clear(5, 2, NULL);
    clear(8, 2, NULL);
    transition(list, other, RT, READ);
    save(other, 0);
    end();
    return shows(0, NONE, 8);
}

// The samples that pass are counted while they are drawn and resolved.
static UINT counted(void) {
    const D3D12_QUERY_HEAP_DESC info = {.Type = D3D12_QUERY_HEAP_TYPE_OCCLUSION, .Count = 1};
    const D3D12_RANGE read = {SAVED, SAVED + sizeof(UINT64)}, none = {0, 0};
    ID3D12QueryHeap *queries;
    UINT64 passed = 0;
    BYTE *data;
    if (FAILED(ID3D12Device_CreateQueryHeap(dev, &info, &IID_ID3D12QueryHeap, (void **)&queries)))
        return 1;
    begin();
    ID3D12GraphicsCommandList_BeginQuery(list, queries, D3D12_QUERY_TYPE_OCCLUSION, 0);
    frame(9);
    ID3D12GraphicsCommandList_EndQuery(list, queries, D3D12_QUERY_TYPE_OCCLUSION, 0);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, D3D12_QUERY_TYPE_OCCLUSION, 0, 1, readback, SAVED);
    save(average, 0);
    end();
    ID3D12QueryHeap_Release(queries);
    if (failed || FAILED(ID3D12Resource_Map(readback, 0, &read, (void **)&data)))
        return 2;
    for (UINT i = 0; i < W * H; ++i)
        passed += cover[i / W][i % W];
    const int exact = *(const UINT64 *)(data + SAVED) == passed;
    ID3D12Resource_Unmap(readback, 0, &none);
    return exact ? shows(0, 9, 9) : 3;
}

static int pipelines(void) {
    desc.pRootSignature = root;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.RasterizerState.MultisampleEnable = TRUE;
    desc.SampleDesc.Count = 4;
    desc.PS = (D3D12_SHADER_BYTECODE){linear12, sizeof(linear12)};
    for (UINT i = 0; i < FORMATS; ++i) {
        desc.RTVFormats[0] = formats[i];
        if (!pipeline(&flat[i]))
            return 0;
    }
    desc.RTVFormats[0] = formats[0];
    desc.DSVFormat = DXGI_FORMAT_D32_FLOAT;
    desc.DepthStencilState = (D3D12_DEPTH_STENCIL_DESC){
        .DepthEnable = TRUE, .DepthWriteMask = D3D12_DEPTH_WRITE_MASK_ALL, .DepthFunc = D3D12_COMPARISON_FUNC_LESS};
    if (!pipeline(&deep))
        return 0;
    desc.DSVFormat = DXGI_FORMAT_UNKNOWN;
    desc.DepthStencilState.DepthEnable = FALSE;
    desc.SampleDesc.Count = 1;
    if (!pipeline(&single))
        return 0;
    desc.SampleDesc.Count = 4;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){textured, 2};
    for (UINT i = 0; i < FORMATS; ++i) {
        desc.RTVFormats[0] = formats[i];
        if (!pipeline(&mirror[i]))
            return 0;
    }
    desc.RTVFormats[0] = formats[0];
    desc.PS = (D3D12_SHADER_BYTECODE){slice_ps, sizeof(slice_ps)};
    return pipeline(&slice_mirror);
}

static int listing(UINT index) {
    const D3D12_COMMAND_LIST_TYPE type = D3D12_COMMAND_LIST_TYPE_DIRECT;
    return SUCCEEDED(ID3D12Device_CreateCommandAllocator(dev, type, &IID_ID3D12CommandAllocator, (void **)&pools[index])) &&
           SUCCEEDED(ID3D12Device_CreateCommandList(dev, 0, type, pools[index], NULL, &IID_ID3D12GraphicsCommandList,
                                                    (void **)&lists[index])) &&
           SUCCEEDED(ID3D12GraphicsCommandList_Close(lists[index]));
}

static void place(Vertex *v, const float at[2], float r, float g, float b, float a) {
    v->at[0] = at[0], v->at[1] = at[1], v->at[2] = 0, v->at[3] = 1;
    v->color[0] = r, v->color[1] = g, v->color[2] = b, v->color[3] = a;
}

static int fill(void) {
    const D3D12_RANGE none = {0, 0};
    Upload *data;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, (void **)&data)))
        return 0;
    for (UINT i = 0; i < 3; ++i) {
        for (UINT j = 0; j < FORMATS; ++j)
            for (UINT seed = 0; seed < SEEDS; ++seed)
                place(&data->paint[j][seed][i], corners[i], (float)level(seed) / limits[j],
                      (float)(124 - level(seed)) / limits[j], 0, 1);
        place(&data->mirror[i], screen[i], (1 - screen[i][0]) / 2, (1 - screen[i][1]) / 2, 0, 0);
    }
    data->granted = 1;
    ID3D12Resource_Unmap(upload, 0, NULL);
    return 1;
}

static int start(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3DBlob *blob;
    return SUCCEEDED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) &&
           SUCCEEDED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) &&
           SUCCEEDED(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)) &&
           SUCCEEDED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) &&
           SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                      &IID_ID3D12RootSignature, (void **)&root)) &&
           listing(0) && listing(1) && heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 3, &targets) &&
           heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 2, &depths) && heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1, &textures) &&
           buffer(D3D12_HEAP_TYPE_UPLOAD, sizeof(Upload), D3D12_RESOURCE_STATE_GENERIC_READ, &upload) &&
           buffer(D3D12_HEAP_TYPE_READBACK, 2 * SAVED, D3D12_RESOURCE_STATE_COPY_DEST, &readback) && pipelines() && fill();
}

typedef struct {
    UINT (*run)(void);
    int depth;
    UINT formats;
} Case;
static const Case cases[] = {
    {always_cleared, 0, FORMATS}, {drawn_on_top, 0, FORMATS}, {average_overwritten, 0, 1}, {average_overwritten_early, 0, 1},
    {average_released, 0, 1}, {clear_predicated, 0, 1}, {part_cleared, 0, 1}, {twice_a_list, 0, FORMATS}, {average_read, 0, FORMATS},
    {depth_kept, 1, 1}, {layer_released, 0, 1}, {layer_read, 0, 1}, {average_read_before_skipped, 0, 1},
    {next_list_resolves, 0, 1}, {next_list_draws, 0, 1}, {depth_skipped, 1, 1}, {mips_cleared_twice, 0, 1},
    {counted, 0, 1},
#ifdef BLACK_HEAP
    {average_read_by_index, 0, 1}, {waits_after_resolve, 0, 1},
#endif
};

uint64_t entry(void) {
    if (!start())
        return 0xbad00001;
    use_list(0);
    if (!open(0) || !learn())
        return 0xbad00002;
    close();
    for (UINT i = 0; i < ARRAYSIZE(cases); ++i)
        for (f = 0; f < cases[i].formats; ++f) {
            const UINT found = open(cases[i].depth) ? cases[i].run() : 1;
            if (found || failed)
                return (uint64_t)(0xbad10000u | i << 8 | f) << 32 | found;
            close();
        }
    return 0x5a3d1e50;
}
