// A recorded D3D12 frame, shared by the library that records it (record.c)
// and by the program that repeats it (repeat.c). docs/frame12.md describes the
// files. Both run as x64 guest code, so the structures of the API keep their
// layout and go to disk as the program passed them, with their pointers and
// handles turned into references.
#pragma once
#define COBJMACROS
#define WIDL_EXPLICIT_AGGREGATE_RETURNS
#define INITGUID
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_5.h>
#include <stdint.h>
#include <string.h>

enum { MAGIC = 0x32315246, VERSION = 1 };

typedef uint32_t u32;
typedef uint64_t u64;
typedef uint8_t u8;

typedef enum {
    K_NONE, K_QUEUE, K_ALLOC, K_LIST, K_HEAP, K_RES, K_DHEAP, K_ROOT, K_PSO, K_SIG, K_QUERY, K_FENCE, K_COUNT
} Kind;

// List methods use their slot in the COM table.
enum {
    L_CLOSE = 9, L_RESET, L_CLEAR_STATE, L_DRAW, L_DRAW_INDEXED, L_DISPATCH, L_COPY_BUFFER, L_COPY_TEXTURE,
    L_COPY_RESOURCE, L_COPY_TILES, L_RESOLVE, L_TOPOLOGY, L_VIEWPORTS, L_SCISSORS, L_BLEND, L_STENCIL,
    L_PIPELINE, L_BARRIER, L_BUNDLE, L_HEAPS, L_C_ROOT, L_G_ROOT, L_C_TABLE, L_G_TABLE, L_C_CONST, L_G_CONST,
    L_C_CONSTS, L_G_CONSTS, L_C_CBV, L_G_CBV, L_C_SRV, L_G_SRV, L_C_UAV, L_G_UAV, L_INDEX, L_VERTEX, L_SO,
    L_TARGETS, L_CLEAR_DSV, L_CLEAR_RTV, L_CLEAR_UAV_UINT, L_CLEAR_UAV_FLOAT, L_DISCARD, L_BEGIN_QUERY,
    L_END_QUERY, L_RESOLVE_QUERY, L_PREDICATION, L_MARKER, L_BEGIN_EVENT, L_END_EVENT, L_INDIRECT,
    L_BOUNDS = 62, L_RESOLVE_REGION = 64, L_IMMEDIATE = 66, L_BEGIN_PASS = 68, L_END_PASS,
    Q_EXECUTE = 200, Q_SIGNAL, Q_WAIT, Q_PRESENT,
    A_RESET = 210,
    D_VIEW = 220, D_COPY,
    F_SIGNAL = 230, F_SEEN,
    M_WRITE = 240, M_EXPECT,
    X_BOUNDARY = 250, X_END,
};

typedef struct {
    uint16_t op, thread;
    u32 bytes; // Whole event, a multiple of eight.
    u32 obj, seq;
} Event;

// A GPU address as a buffer and an offset. Without a buffer, the raw value.
typedef struct {
    u32 res, zero;
    u64 offset;
} Address;

// A descriptor as its heap and its index. Zero stays zero.
typedef struct {
    u32 heap, index;
} Slot;

typedef enum { V_EMPTY, V_CBV, V_SRV, V_UAV, V_RTV, V_DSV, V_SAMPLER } ViewKind;
typedef struct {
    u32 kind, has, res, counter; // For a CBV, desc holds an Address and the size.
    u32 desc[13], pad;
} View;
_Static_assert(sizeof(View) == 72, "view");

typedef struct {
    u32 kind, res, sub, second, before, after;
} Barrier;

typedef struct {
    u32 res, kind;
    union {
        u32 sub;
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT placed;
    };
} Place;

// What follows an Object, by kind:
//   K_QUEUE, K_HEAP, K_DHEAP, K_QUERY  the description
//   K_ALLOC, K_LIST                    the type
//   K_RES                              Resource12 and a state per subresource
//   K_ROOT                             Block
//   K_PSO                              Pipeline and the description
//   K_SIG                              Signature and its arguments
//   K_FENCE                            the value when the frame starts, as u64
typedef struct {
    u32 kind, id, bytes, dead;
} Object;

typedef struct {
    u64 at, bytes; // Position in blobs.bin
} Block;

typedef enum { P_GRAPHICS, P_COMPUTE, P_STREAM } PipelineKind;
typedef struct {
    u32 kind, bytes;
} Pipeline;

typedef struct {
    u32 root, stride, count, zero;
} Signature;

// Q_EXECUTE: count, lists. Q_SIGNAL, Q_WAIT: Point. F_SIGNAL, F_SEEN: value.
typedef struct {
    u32 fence, zero;
    u64 value;
} Point;

// M_WRITE and M_EXPECT
typedef struct {
    u64 offset, bytes, data;
} Chunk;

// D_COPY: type, destination ranges, source ranges, zero, then the ranges.
typedef struct {
    Slot at;
    u32 count, zero;
} Range;

typedef struct {
    u32 index, zero;
    View view;
} SlotWrite;

typedef struct {
    D3D12_RESOURCE_DESC desc;
    D3D12_HEAP_PROPERTIES props;
    u32 flags, has_clear, heap, subs;
    D3D12_CLEAR_VALUE clear;
    u64 offset, address;
    u32 swap; // One more than the index of the buffer in the swap chain.
    u32 stale; // Another resource owned this memory when the frame started.
} Resource12;

typedef struct {
    u32 res, sub;
    u64 offset, bytes, data; // data: position in data.bin, or all ones for zeros
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT placed;
} Content;

typedef struct {
    u32 heap, index;
    View view;
} HeapSlot;

// The last bytes of frame.bin. A recording that did not finish has none.
typedef struct {
    u32 magic, version, threads, whole;
    u32 objects, contents, slots, skipped; // skipped: resources without their contents
    u64 objects_at, contents_at, slots_at, events_bytes;
    u32 lost, unsupported; // Lists without their start, calls that the format does not hold.
    u32 swap_width, swap_height, swap_format, swap_count, swap_flags, swap_index;
    u64 image; // Position of the final image in data.bin plus one.
    u32 image_pitch, needs_addresses;
} Header;

static inline u32 planes(DXGI_FORMAT f) {
    return (f >= DXGI_FORMAT_R32G8X24_TYPELESS && f <= DXGI_FORMAT_X32_TYPELESS_G8X24_UINT) ||
                   (f >= DXGI_FORMAT_R24G8_TYPELESS && f <= DXGI_FORMAT_X24_TYPELESS_G8_UINT)
               ? 2 : 1;
}

static inline u32 subresources(const D3D12_RESOURCE_DESC *d) {
    if (d->Dimension == D3D12_RESOURCE_DIMENSION_BUFFER)
        return 1;
    u32 mips = d->MipLevels;
    if (!mips) {
        u64 n = d->Width > d->Height ? d->Width : d->Height;
        if (d->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D && d->DepthOrArraySize > n)
            n = d->DepthOrArraySize;
        for (; n; n >>= 1)
            ++mips;
    }
    return mips * (d->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D ? 1 : d->DepthOrArraySize) * planes(d->Format);
}

// Pipelines. The same walk stores and restores every pointer of a description.
// `blob` replaces a pointer to bytes and `object` a pointer to a COM object.
static void blob(const void **p, size_t bytes);
static void object(void **p, Kind kind);
static const int restoring;

static void text_blob(const char **p) {
    if (!*p)
        return;
    if (restoring) {
        blob((const void **)p, 64);
    } else {
        char name[64] = {0};
        for (int i = 0; i < 63 && (*p)[i]; ++i)
            name[i] = (*p)[i];
        const void *q = name;
        blob(&q, 64);
        *p = q;
    }
}

static void code_blob(D3D12_SHADER_BYTECODE *c) {
    if (!c->BytecodeLength)
        c->pShaderBytecode = NULL;
    if (c->pShaderBytecode)
        blob(&c->pShaderBytecode, c->BytecodeLength);
}

static void layout_blob(D3D12_INPUT_LAYOUT_DESC *l) {
    D3D12_INPUT_ELEMENT_DESC copy[32];
    u32 n = l->NumElements;
    if (!n || !l->pInputElementDescs) {
        l->pInputElementDescs = NULL;
        l->NumElements = 0;
        return;
    }
    if (n > 32)
        n = l->NumElements = 32;
    if (restoring) {
        blob((const void **)&l->pInputElementDescs, n * sizeof(*copy));
        for (u32 i = 0; i < n; ++i)
            text_blob((const char **)&l->pInputElementDescs[i].SemanticName);
    } else {
        memcpy(copy, l->pInputElementDescs, n * sizeof(*copy));
        for (u32 i = 0; i < n; ++i)
            text_blob(&copy[i].SemanticName);
        const void *p = copy;
        blob(&p, n * sizeof(*copy));
        l->pInputElementDescs = p;
    }
}

static void output_blob(D3D12_STREAM_OUTPUT_DESC *s) {
    D3D12_SO_DECLARATION_ENTRY copy[64];
    u32 n = s->NumEntries > 64 ? 64 : s->NumEntries;
    s->NumEntries = n;
    if (!n)
        s->pSODeclaration = NULL;
    if (!s->NumStrides)
        s->pBufferStrides = NULL;
    if (s->pBufferStrides)
        blob((const void **)&s->pBufferStrides, s->NumStrides * 4);
    if (!s->pSODeclaration)
        return;
    if (restoring) {
        blob((const void **)&s->pSODeclaration, n * sizeof(*copy));
        for (u32 i = 0; i < n; ++i)
            text_blob((const char **)&s->pSODeclaration[i].SemanticName);
    } else {
        memcpy(copy, s->pSODeclaration, n * sizeof(*copy));
        for (u32 i = 0; i < n; ++i)
            text_blob(&copy[i].SemanticName);
        const void *p = copy;
        blob(&p, n * sizeof(*copy));
        s->pSODeclaration = p;
    }
}

static void graphics_blobs(D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    object((void **)&d->pRootSignature, K_ROOT);
    code_blob(&d->VS);
    code_blob(&d->PS);
    code_blob(&d->DS);
    code_blob(&d->HS);
    code_blob(&d->GS);
    output_blob(&d->StreamOutput);
    layout_blob(&d->InputLayout);
    d->CachedPSO.pCachedBlob = NULL;
    d->CachedPSO.CachedBlobSizeInBytes = 0;
}

static void compute_blobs(D3D12_COMPUTE_PIPELINE_STATE_DESC *d) {
    object((void **)&d->pRootSignature, K_ROOT);
    code_blob(&d->CS);
    d->CachedPSO.pCachedBlob = NULL;
    d->CachedPSO.CachedBlobSizeInBytes = 0;
}

// Returns whether every part of a pipeline stream is known.
static int stream_blobs(uint8_t *p, size_t bytes) {
    static const uint8_t size[] = {8, 16, 16, 16, 16, 16, 16, sizeof(D3D12_STREAM_OUTPUT_DESC) / 1, 0, 4,
        sizeof(D3D12_RASTERIZER_DESC), sizeof(D3D12_DEPTH_STENCIL_DESC), sizeof(D3D12_INPUT_LAYOUT_DESC), 4, 4,
        36, 4, 8, 4, 16, 4, sizeof(D3D12_DEPTH_STENCIL_DESC1), 24};
    size_t at = 0;
    while (at + 8 <= bytes) {
        u32 type = *(u32 *)(p + at);
        size_t n = type == 8 ? sizeof(D3D12_BLEND_DESC) : type < sizeof(size) ? size[type] : 0;
        if (!n)
            return 0;
        size_t align = type <= 7 || type == 12 || type == 19 || type == 22 ? 8 : 4;
        uint8_t *q = p + ((at + 4 + align - 1) & ~(align - 1));
        if (type == 0)
            object((void **)q, K_ROOT);
        else if (type <= 6)
            code_blob((D3D12_SHADER_BYTECODE *)q);
        else if (type == 7)
            output_blob((D3D12_STREAM_OUTPUT_DESC *)q);
        else if (type == 12)
            layout_blob((D3D12_INPUT_LAYOUT_DESC *)q);
        else if (type == 19 || type == 22)
            memset(q, 0, n);
        at = (size_t)(q - p) + n;
        at = (at + 7) & ~(size_t)7;
    }
    return 1;
}
