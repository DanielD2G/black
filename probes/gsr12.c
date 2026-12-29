#include "small12.h"

// A game that asks XeSS or FSR for an image twice as large, without having either library. With
// BLACK_GSR2=1 Black does the work. The scene has an edge in the middle of a pixel that the game
// drew, so only samples taken where the jitter says, and vectors that point back, put it in place.
enum { SMALL = 32, LARGE = 64, FRAMES = 40, TEXEL = 16, FRAME = SMALL * SMALL * TEXEL, ROW = LARGE * TEXEL };

typedef struct {
    UINT size[2];
    int quality;
    UINT flags, nodes[2];
    void *heaps[2];
    UINT64 offsets[2];
    void *library;
} XessInit;

typedef struct {
    ID3D12Resource *color, *velocity, *depth, *exposure, *mask, *output;
    float jitter[2], scale;
    UINT reset, width, height, bases[12];
    void *heap;
    UINT offset;
} XessFrame;

typedef struct {
    ID3D12Resource *resource;
    UINT description[8], state;
} FfxImage;

typedef struct {
    UINT64 type;
    void *next;
    UINT flags, most[2], size[2];
    void *message;
} FfxCreate;

typedef struct {
    UINT64 type;
    void *next;
    ID3D12GraphicsCommandList *list;
    FfxImage color, depth, motion, exposure, reactive, composition, output;
    float jitter[2], motion_scale[2];
    UINT render[2], size[2];
    UINT sharpen;
    float sharpness, time, before;
    UINT reset;
    float nearest, farthest, fov, meters;
    UINT flags;
} FfxFrame;
_Static_assert(sizeof(XessFrame) == 136 && sizeof(FfxFrame) == 432, "layouts of the libraries");

__declspec(dllimport) UINT xessD3D12Init(void *, const XessInit *);
__declspec(dllimport) UINT xessD3D12Execute(void *, ID3D12GraphicsCommandList *, const XessFrame *);
__declspec(dllimport) UINT xessSetExposureMultiplier(void *, float);
__declspec(dllimport) UINT xessDestroyContext(void *);
__declspec(dllimport) UINT ffxCreateContext(void **, const FfxCreate *, const void *);
__declspec(dllimport) UINT ffxDispatch(void **, const FfxFrame *);

int _fltused;

static HRESULT image(DXGI_FORMAT format, UINT side, D3D12_RESOURCE_FLAGS flags, D3D12_RESOURCE_STATES state,
                     ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = side, .Height = side,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0}, .Flags = flags};
    return ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, state, NULL, &IID_ID3D12Resource, (void **)out);
}

// The parts of the sequences of Halton that games use.
static float halton(UINT index, UINT base) {
    float part = 1, sum = 0;
    for (; index; index /= base) {
        part /= (float)base;
        sum += part * (float)(index % base);
    }
    return sum - 0.5f;
}

static void put(ID3D12Resource *from, UINT64 offset, DXGI_FORMAT format, UINT pitch, ID3D12Resource *to) {
    const D3D12_TEXTURE_COPY_LOCATION source = {from, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        {.PlacedFootprint = {offset, {format, SMALL, SMALL, 1, pitch}}}},
        target = {to, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}};
    transition(list, to, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &target, 0, 0, 0, &source, NULL);
    transition(list, to, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
}

UINT64 entry(void) {
    (void)desc;
    const D3D12_RESOURCE_STATES read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    const DXGI_FORMAT wide = DXGI_FORMAT_R32G32B32A32_FLOAT;
    ID3D12Resource *upload, *readback, *color, *velocity, *depth, *output;
    ID3D12DescriptorHeap *depths;
    void *mapped;
    // Two pixels of the large image in each frame, in the second half.
#ifdef MOVING
    const float speed = 2;
#else
    const float speed = 0;
#endif
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 2 * FRAMES * FRAME, &upload)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, LARGE * ROW, &readback)) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)) ||
        FAILED(heap_of(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, FALSE, &depths)))
        return 1;
    if (FAILED(image(wide, SMALL, 0, read, &color)) || FAILED(image(DXGI_FORMAT_R32G32_FLOAT, SMALL, 0, read, &velocity)) ||
        FAILED(image(DXGI_FORMAT_R32_TYPELESS, SMALL, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                     D3D12_RESOURCE_STATE_DEPTH_WRITE, &depth)) ||
#ifdef FSR
        FAILED(image(wide, LARGE, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, write, &output)))
#else
        FAILED(image(wide, LARGE, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, write, &output)))
#endif
        return 2;
    const D3D12_CPU_DESCRIPTOR_HANDLE dsv = slot_of(depths, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0);
    ID3D12Device_CreateDepthStencilView(dev, depth, &(D3D12_DEPTH_STENCIL_VIEW_DESC){.Format = DXGI_FORMAT_D32_FLOAT,
        .ViewDimension = D3D12_DSV_DIMENSION_TEXTURE2D}, dsv);
    ID3D12GraphicsCommandList_ClearDepthStencilView(list, dsv, D3D12_CLEAR_FLAG_DEPTH, 0.5f, 0, 0, NULL);
    transition(list, depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, read);

#ifdef FSR
    // Colors with range, depth that goes down, vectors in parts of the image.
    void *context = NULL;
    const FfxCreate create = {.type = 0x10000, .flags = 1 | 8, .most = {SMALL, SMALL}, .size = {LARGE, LARGE}};
    ffxCreateContext(&context, &create, NULL);
#else
    int context;
    // Depth that goes down and vectors in clip space.
    const XessInit init = {.size = {LARGE, LARGE}, .flags = 2 | 0x10};
    xessD3D12Init(&context, &init);
    xessSetExposureMultiplier(&context, 2);
#endif
    float edge = 21;
    for (UINT frame = 0; frame < FRAMES; ++frame) {
        const float x = halton(frame % 32 + 1, 2), y = halton(frame % 32 + 1, 3);
        const float step = frame >= FRAMES - 8 ? speed : 0;
        volatile float *texels = (volatile float *)((char *)mapped + 2 * frame * FRAME);
        volatile float *moved = (volatile float *)((char *)mapped + (2 * frame + 1) * FRAME);
        edge += step;
        for (UINT i = 0; i < SMALL * SMALL; ++i) {
            const float at = ((float)(i % SMALL) + 0.5f - x) * LARGE / SMALL, down = ((float)(i / SMALL) + 0.5f - y) * LARGE / SMALL;
            texels[4 * i] = at < edge ? 0.25f : 3;
            texels[4 * i + 1] = down < 41 ? 0.25f : 3;
            // Lines closer to each other than the pixels that the game drew.
            texels[4 * i + 2] = (UINT)(down + 3) % 3 ? 1 : 2;
            texels[4 * i + 3] = 0;
#ifdef FSR
            const float back = -step / LARGE;
#else
            const float back = -step / LARGE * 2;
#endif
            moved[i / SMALL * 64 + i % SMALL * 2] = back;
            moved[i / SMALL * 64 + i % SMALL * 2 + 1] = 0;
        }
        put(upload, 2 * frame * FRAME, wide, SMALL * TEXEL, color);
        put(upload, (2 * frame + 1) * FRAME, DXGI_FORMAT_R32G32_FLOAT, 256, velocity);
#ifdef FSR
        static FfxFrame call = {.type = 0x10001, .motion_scale = {SMALL, SMALL}, .render = {SMALL, SMALL},
            .size = {LARGE, LARGE}, .before = 2, .fov = 1};
        call.list = list;
        call.color.resource = color;
        call.depth.resource = depth;
        call.motion.resource = velocity;
        call.output.resource = output;
        call.jitter[0] = x;
        call.jitter[1] = y;
        call.reset = !frame;
        if (ffxDispatch(&context, &call))
            return 3;
#else
        const XessFrame call = {.color = color, .velocity = velocity, .depth = depth, .output = output, .jitter = {x, y},
            .scale = 0.25f, .reset = !frame, .width = SMALL, .height = SMALL};
        if (xessD3D12Execute(&context, list, &call))
            return 3;
#endif
    }
    transition(list, output, write, D3D12_RESOURCE_STATE_COPY_SOURCE);
    const D3D12_TEXTURE_COPY_LOCATION from = {output, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, {.SubresourceIndex = 0}},
        to = {readback, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, {.PlacedFootprint = {0, {wide, LARGE, LARGE, 1, ROW}}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    const float *result = (const float *)finish(readback);
    if (!result)
        return 4;
    // Where each edge is and how much of it is neither side, on average, in hundredths of a pixel.
    int places[2], blurs[2], lines;
    float on = 0, between = 0;
    for (UINT axis = 0; axis < 2; ++axis) {
        float place = 0, blur = 0;
        for (UINT along = 24; along < LARGE - 4; ++along)
            for (UINT i = 20 * (speed && !axis); i < LARGE; ++i) {
                const float *t = result + 4 * (axis ? i * LARGE + along : along * LARGE + i);
                const float high = (t[axis] - 0.25f) / 2.75f, low = 1 - high;
                const float off = high < low ? high : low;
                place += low;
                blur += off < 0 ? -off : off;
                if (axis && i >= 6 && i < 36) {
                    on += i % 3 ? 0 : t[2];
                    between += i % 3 ? t[2] : 0;
                }
            }
        places[axis] = (int)(place / (LARGE - 28) * 100) + 2000 * (speed && !axis);
        blurs[axis] = (int)(blur / (LARGE - 28) * 100);
    }
    lines = (int)((on - between / 2) / (LARGE - 28) * 10);
    const int wanted[] = {(int)edge * 100, 4100};
    for (UINT axis = 0; axis < 2; ++axis)
        if (places[axis] < wanted[axis] - 25 || places[axis] > wanted[axis] + 25 || blurs[axis] > 60)
            return UINT64_C(0xbad) << 48 | (UINT64)axis << 32 | (UINT64)(UINT)places[axis] << 16 | (UINT)blurs[axis];
    // A jitter with the other sign leaves less than nothing of them.
    if (lines < 50)
        return UINT64_C(0xbad2) << 32 | (UINT)lines;
#ifndef FSR
    xessDestroyContext(&context);
#endif
    return 0x51201021;
}
