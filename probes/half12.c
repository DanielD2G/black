// Shaders that calculate, load, store and pass on numbers of 16 bits. The
// program has the same inputs and compares the bits that Direct3D promises. It
// returns the first difference, and BLACK_GUEST_DEBUG=1 lists more of them.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include "dxil/half.h"
#include "shaders12.h"

enum { PAGE = 65536, COUNT = 24, NARROWS = 32, WHOLES = 16, SIDE = 32,
       VIEW_END = 1024, THREES = 2106, THREE_COUNT = 20, RECORDS = 4010, RECORD_COUNT = 24, ROOTS = 1028,
       ONES = 6002, ONE_COUNT = 64, COPIES = 8010, COPY_COUNT = 24, ROWS = 32768, VERTICES = 36864,
       CELLS = 24, WHOLE_CELLS = 2068,
       FLOATS_AT = 0, NARROW_AT = 40960, WHOLES_AT = 45056, MEMORY_AT = 65536, CONSTANTS_AT = 73728,
       WAVES_AT = 77824, LOOK_AT = 81920, MINIMUM_AT = 86016, LENGTHS_AT = 90112, ALONE_AT = 94208, WORK_AT = 131072,
       COLOR_AT = 196608, WHOLE_COLOR_AT = 212992, RESULTS = 262144 };
typedef unsigned short U16;

static const U16 halves[COUNT] = {
    0x0000, 0x8000, 0x0001, 0x8001, 0x03ff, 0x0200, 0x0400, 0x8400, 0x1400, 0x3555, 0x3800, 0x3c00,
    0x3c01, 0xbc00, 0xc100, 0x4248, 0x4900, 0x5640, 0x6800, 0x7bff, 0xfbff, 0x7c00, 0xfc00, 0x7e00};
// Ties, neighbors of ties, the ends of each range and what has no half.
static const UINT narrows[NARROWS] = {
    0x3f800000, 0x3f801000, 0x3f803000, 0x3f801001, 0x3f800fff, 0xbf803000, 0x477fe000, 0x477fefff,
    0x477ff000, 0x47800000, 0xc7800000, 0x7f800000, 0xff800000, 0x7fc00000, 0x7f7fffff, 0x33800000,
    0x33000000, 0x33000001, 0x33c00000, 0x387fc000, 0x387fe000, 0x38800000, 0xb3c00000, 0x00000001,
    0x80000000, 0x40490fdb, 0xc2f6e979, 2049, 2051, 65503, 0xfffff7fd, 0xffffffff};
static const U16 wholes[WHOLES] = {
    0, 1, 2, 3, 7, 0x10, 0xff, 0x100, 0x1234, 0x7fff, 0x8000, 0x8001, 0xfffe, 0xffff, 0x5555, 0xaaaa};

static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12GraphicsCommandList *list;
static ID3D12Fence *fence;
static ID3D12Resource *upload, *data, *work, *results, *cells, *picture, *whole_picture, *single_picture, *readback;
static ID3D12RootSignature *roots;
static ID3D12DescriptorHeap *heaps[2];
static U16 input[PAGE / 2];
static UINT64 failure;
static UINT serial, listed;

static void check(int good, UINT place, UINT index, UINT got, UINT want) {
    if (good)
        return;
    if (!failure)
        failure = (UINT64)place << 56 | (UINT64)(index & 0xffffff) << 32 | (got & 0xffff) << 16 | (want & 0xffff);
    if (listed++ < 256) {
        char text[96];
        sprintf(text, "place %u index %#x got %#x want %#x", place, index, got, want);
        OutputDebugStringA(text);
    }
}

static double number(U16 h) {
    const UINT e = h >> 10 & 31, m = h & 1023;
    union { UINT64 bits; double value; } scale = {.bits = (UINT64)(1023 - 25 + (e ? e : 1)) << 52};
    if (e == 31)
        scale.bits = (UINT64)(h >> 15) << 63 | 0x7ff0000000000000 | (UINT64)m << 42;
    else {
        scale.value *= e ? 1024 + m : m;
        scale.bits |= (UINT64)(h >> 15) << 63;
    }
    return scale.value;
}

// The nearest half, to even in a tie, or the one toward zero.
static U16 half_of(double value, int chop) {
    union { double value; UINT64 bits; } x = {value};
    const U16 sign = x.bits >> 63 << 15;
    const int e = (int)(x.bits >> 52 & 2047) - 1023;
    UINT64 m = x.bits & (((UINT64)1 << 52) - 1);
    if (e == 1024)
        return sign | (m ? 0x7e00 : 0x7c00);
    if (e < -25)
        return sign;
    m |= (UINT64)1 << 52;
    const int shift = e < -14 ? 28 - e : 42;
    UINT64 units = m >> shift;
    const UINT64 rest = m & (((UINT64)1 << shift) - 1), tie = (UINT64)1 << (shift - 1);
    units += !chop && (rest > tie || (rest == tie && units & 1));
    const UINT bits = (UINT)units + (e < -14 ? 0 : (e + 14) << 10);
    return sign | (bits < 0x7c00 ? bits : chop ? 0x7bff : 0x7c00);
}

static UINT float_bits(double value) {
    union { float value; UINT bits; } x = {(float)value};
    return x.bits;
}

static double float_number(UINT bits) {
    union { UINT bits; float value; } x = {bits};
    return x.value;
}

static int not_number(U16 h) { return (h & 0x7fff) > 0x7c00; }
static int same(U16 a, U16 b) { return a == b || (not_number(a) && not_number(b)); }
static int same_value(U16 a, U16 b) { return same(a, b) || !((a | b) & 0x7fff); }

static int within(U16 a, U16 b, int steps) {
    const int x = a & 0x8000 ? -(a & 0x7fff) : a, y = b & 0x8000 ? -(b & 0x7fff) : b;
    if (not_number(a) || not_number(b))
        return same(a, b);
    return x - y <= steps && y - x <= steps;
}

static double down(double v) {
    const INT64 t = (INT64)v;
    return (double)(t > v ? t - 1 : t);
}

static double root(double v) {
    __asm__("sqrtsd %1, %0" : "=x"(v) : "x"(v));
    return v;
}

static void check_floats(const U16 *out) {
    for (UINT id = 0; id < COUNT * COUNT; ++id, out += 32) {
        const U16 x = halves[id % COUNT], y = halves[id / COUNT];
        const double a = number(x), b = number(y);
        const int finite = (x & 0x7c00) != 0x7c00, odd_a = not_number(x), odd_b = not_number(y);
        const U16 least = odd_a ? y : odd_b ? x : a < b ? x : y, most = odd_a ? y : odd_b ? x : a > b ? x : y;
        const UINT at = id << 8;
#define SAME(slot, want) check(same(out[slot], want), 1, at | (slot), out[slot], want)
#define VALUE(slot, want) check(same_value(out[slot], want), 1, at | (slot), out[slot], want)
#define CLOSE(slot, want, steps) check(within(out[slot], want, steps), 1, at | (slot), out[slot], want)
        SAME(0, half_of(a + b, 0));
        SAME(1, half_of(a - b, 0));
        SAME(2, half_of(a * b, 0));
        // Vulkan promises no more than two steps and a half, and nothing about
        // a divisor whose inverse has no half: Adreno multiplies by 65504.
        if (odd_b || !b || (y & 0x7fff) > 0x100)
            CLOSE(3, half_of(a / b, 0), 3);
        VALUE(4, least);
        VALUE(5, most);
        SAME(6, a < b ? x : y);
        VALUE(7, odd_a || a <= 0 ? 0 : a >= 1 ? 0x3c00 : x);
        SAME(8, x & 0x7fff);
        SAME(9, x ^ 0x8000);
        const double floor = finite ? down(a) : a, ceil = finite ? -down(-a) : a;
        const double rest = a - floor;
        VALUE(10, half_of(floor, 0));
        VALUE(11, half_of(ceil, 0));
        VALUE(12, half_of(a < 0 ? ceil : floor, 0));
        VALUE(13, half_of(!finite || rest < 0.5 || (rest == 0.5 && !((INT64)floor & 1)) ? floor : ceil, 0));
        if (finite)
            CLOSE(14, half_of(rest, 0), 1);
        CLOSE(15, half_of(root(a), 0), 3);
        CLOSE(16, half_of(1 / a, 0), 3);
        // Less exact functions agree with the same ones at 32 bits.
        const U16 *wide = out + 20;
        CLOSE(16, wide[0], 3);
        for (UINT i = 1; i < 4; ++i)
            if ((i < 3 || (a < 64 && a > -64)) && !within(out[16 + i], wide[i], 8)) {
                const double gap = number(out[16 + i]) - number(wide[i]);
                check(gap < 0.004 && gap > -0.004, 1, at | (16 + i), out[16 + i], wide[i]);
            }
        const UINT tests = (a < b) | (a <= b) << 1 | (a == b) << 2 | (a != b) << 3 | (a > b) << 4 | (a >= b) << 5 |
            odd_a << 6 | ((x & 0x7fff) == 0x7c00) << 7 | finite << 8;
        check(out[24] == tests && !out[25], 1, at | 24, out[24], tests);
        for (UINT i = 26; i < 30; i += 2) {
            const UINT bits = out[i] | out[i + 1] << 16;
            check(odd_a ? (bits & 0x7fffffff) > 0x7f800000 : bits == float_bits(a), 1, at | i, out[i + 1],
                  float_bits(a) >> 16);
        }
        SAME(30, half_of(a * b, 0));
    }
}

static void check_narrow(const U16 *out) {
    for (UINT i = 0; i < NARROWS; ++i, out += 8) {
        const double f = float_number(narrows[i]);
        const U16 chopped = half_of(f, 1), from_int = half_of((INT)narrows[i], 0), from_uint = half_of(narrows[i], 0);
        check(same(out[0], half_of(f, 0)) && !out[1], 2, i << 8, out[0], half_of(f, 0));
        check(same(out[2], chopped) && !out[3], 2, i << 8 | 2, out[2], chopped);
        // An integer past the largest half can also stay there.
        check(within(out[4], from_int, (from_int & 0x7fff) == 0x7c00), 2, i << 8 | 4, out[4], from_int);
        check(within(out[6], from_uint, from_uint == 0x7c00), 2, i << 8 | 6, out[6], from_uint);
    }
}

static UINT low_bit(UINT v) {
    for (UINT i = 0; i < 16; ++i)
        if (v >> i & 1)
            return i;
    return 255;
}

static UINT high_bit(UINT v) {
    for (UINT i = 16; i-- > 0;)
        if (v >> i & 1)
            return i;
    return 255;
}

static void check_wholes(const U16 *out) {
    for (UINT id = 0; id < WHOLES * WHOLES; ++id, out += 32) {
        const U16 a = wholes[id % WHOLES], b = wholes[id / WHOLES];
        const int s = (short)a, t = (short)b, divides = b && t != -1;
        UINT count = 0, turned = 0;
        for (UINT i = 0; i < 16; ++i) {
            count += a >> i & 1;
            turned |= (a >> i & 1) << (15 - i);
        }
        const U16 want[32] = {
            a + b, a - b, a * b, b ? a / b : 0, b ? a % b : 0, divides ? s / t : 0, divides ? s % t : 0, a & b,
            a | b, a ^ b, ~a, a << (b & 15), a >> (b & 15), s >> (b & 15), a < b ? a : b, a > b ? a : b,
            s < t ? a : b, s > t ? a : b, -s, s < 0 ? -s : s,
            (a < b) | (s < t) << 1 | (a >= b) << 2 | (s >= t) << 3 | (a == b) << 4, 0, a, 0,
            a, s < 0 ? 0xffff : 0, count, 0, turned, 0, low_bit(a) | high_bit(a) << 8, high_bit(s < 0 ? (U16)~a : a)};
        for (UINT i = 0; i < 32; ++i)
            check(out[i] == want[i], 3, id << 8 | i, out[i], want[i]);
    }
}

static void check_memory(const U16 *out, const U16 *changed) {
    const U16 *more = out + 64 * 32;
    for (UINT id = 0; id < 64; ++id, out += 32, more += 8) {
        const U16 *three = input + THREES / 2 + 3 * id, *record = input + RECORDS / 2 + 5 * id;
        const UINT lane = id % 32, next = (lane + 1) % 32;
        const U16 *kept = input + RECORDS / 2 + 5 * (next % 8);
        const int in = id < THREE_COUNT, has = id < RECORD_COUNT;
        const U16 want[32] = {
            input[id], input[id + 1], input[id + 2], input[id + 3], input[id], input[id + 1], input[id + 2], input[id],
            id < 8 ? input[504 + id] : 0, id < 7 ? input[505 + id] : 0,
            id < 6 ? input[506 + id] : 0, id < 5 ? input[507 + id] : 0,
            in ? three[0] : 0, in ? three[1] : 0, in ? three[2] : 0, 0,
            has ? record[0] : 0, has ? record[1] : 0, has ? record[2] : 0, has ? record[4] : 0,
            input[ROOTS / 2 + id + 1], input[ROOTS / 2 + id + 2], input[2 * id], input[2 * id + 1],
            6, THREE_COUNT, 2, ONE_COUNT, input[2 * id], input[2 * id + 1], 0, 0};
        for (UINT i = 0; i < 32; ++i)
            check(out[i] == want[i], 4, id << 8 | i, out[i], want[i]);
        const U16 after[8] = {half_of(next * 0.25, 0), -next, 1000 + next, kept[3],
                              0x8001 + 3 * (id ^ 1), kept[2], kept[0], 7};
        for (UINT i = 0; i < 8; ++i)
            check(more[i] == after[i], 5, id << 8 | i, more[i], after[i]);
    }
    // Nothing changes next to a write.
    for (UINT i = 0; i < PAGE / 2; ++i) {
        const UINT one = i - ONES / 2, copy = i - COPIES / 2;
        const U16 want = one < ONE_COUNT ? 0x8001 + 3 * one : copy < 100 ? input[RECORDS / 2 + copy] : input[i];
        check(changed[i] == want, 6, i, changed[i], want);
    }
}

static void check_lengths(const UINT *out) {
    static const UINT want[9] = {THREE_COUNT, 6, RECORD_COUNT, 10, ONE_COUNT, 2, COPY_COUNT, 10, VIEW_END};
    for (UINT i = 0; i < 9; ++i)
        check(out[i] == want[i], 11, i, out[i], want[i]);
}

static void check_constants(const U16 *out) {
    static const U16 want[32] = {0, 1, 2, 3, 24, 25, 26, 27, 8, 9, 10, 11, 17, 32, 40, 48,
                                 28, 29, 30, 31, 50, 51, 52, 53, 54, 55};
    static const U16 root[6] = {0x0001, 0xfbff, 0x8000, 0x7fff, 1, 0};
    for (UINT i = 0; i < 32; ++i) {
        const U16 v = i < 26 ? 0x3c00 + want[i] : root[i - 26];
        check(out[i] == v, 7, i, out[i], v);
    }
}

// Constants that a shader loads one by one.
static void check_alone(const U16 *out) {
    for (UINT i = 0; i < 4; ++i, out += 12) {
        const U16 one = 0x3c08 + 8 * i;
        const U16 want[12] = {0x3c00, 0x3c01, one, one + 1, one + 2, one + 3, one + 4, one + 5,
                              0x0001, 0xfbff, 0x8000, 0x7fff};
        for (UINT k = 0; k < 12; ++k)
            check(out[k] == want[k], 12, i << 8 | k, out[k], want[k]);
    }
}

static void check_look(const U16 *out) {
    for (UINT i = 0; i < 64; ++i, out += 32) {
        const UINT x = i % 8, y = i / 8;
        const U16 want[16] = {half_of(i * 0.125, 0), half_of(x, 0) | 0x8000, i + 1, 0x7bff, i, 0xffff - i, 0x8000, y,
                              half_of(i, 0), 0x2e66, 0x7c00, half_of(x, 0) | 0x8000, -i, 32767 - i, half_of(i + 0.5, 0), 0};
        for (UINT k = 0; k < 16; ++k)
            check(out[k] == want[k], 9, i << 8 | k, out[k], want[k]);
        for (UINT k = 16; k < 32; ++k)
            if (k < 20 || (k >= 24 && k < 28))
                check(within(out[k], out[k + 4], 1), 9, i << 8 | k, out[k], out[k + 4]);
    }
}

// min16float is at least as exact as a half.
static void check_minimum(const UINT *out) {
    for (UINT i = 0; i < 64; ++i) {
        const double want = (i + 0.5) * (i + 0.5) + 0.5, got = float_number(out[2 * i]);
        check(got > want * 0.998 && got < want * 1.002 && out[2 * i + 1] == 3 * i, 10, i, half_of(got, 0),
              half_of(want, 0));
    }
}

static void check_pixels(UINT place, const U16 *color, const float *whole) {
    static const int want[8] = {0, 0x2e66, 0xc100, 3, -7, 32767, 65534, 0};
    for (UINT i = 0; i < SIDE * SIDE; ++i)
        // The mask of what went wrong is in the last place of the second image.
        for (UINT k = 8; k-- > 0;) {
            const int got = k < 4 ? color[4 * i + k] : (int)whole[4 * i + k - 4];
            check(got == want[k], place, i << 8 | k, got, want[k]);
        }
}

static int submit(void) {
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandList *cmd = (ID3D12CommandList *)list;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, &cmd);
    return SUCCEEDED(ID3D12CommandQueue_Signal(queue, fence, ++serial)) &&
           SUCCEEDED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) &&
           SUCCEEDED(ID3D12CommandAllocator_Reset(pool)) &&
           SUCCEEDED(ID3D12GraphicsCommandList_Reset(list, pool, NULL));
}

static void change(ID3D12Resource *resource, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    const D3D12_RESOURCE_BARRIER b = {.Transition = {resource, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static void settle(void) {
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static int make(D3D12_HEAP_TYPE type, UINT width, UINT height, DXGI_FORMAT format, D3D12_RESOURCE_FLAGS flags,
                D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = type};
    const D3D12_RESOURCE_DESC desc = {
        .Dimension = format ? D3D12_RESOURCE_DIMENSION_TEXTURE2D : D3D12_RESOURCE_DIMENSION_BUFFER,
        .Width = width, .Height = height, .DepthOrArraySize = 1, .MipLevels = 1, .Format = format, .SampleDesc = {1, 0},
        .Layout = format ? D3D12_TEXTURE_LAYOUT_UNKNOWN : D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    return SUCCEEDED(ID3D12Device_CreateCommittedResource(device, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                          (void **)out));
}

static D3D12_CPU_DESCRIPTOR_HANDLE slot(ID3D12DescriptorHeap *heap, UINT index) {
    D3D12_CPU_DESCRIPTOR_HANDLE h = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    h.ptr += (SIZE_T)index * ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    return h;
}

static void read_buffer(ID3D12DescriptorHeap *heap, UINT index, ID3D12Resource *resource, DXGI_FORMAT format,
                        UINT first, UINT count, UINT stride) {
    const D3D12_SHADER_RESOURCE_VIEW_DESC view = {
        .Format = format, .ViewDimension = D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {first, count, stride, format == DXGI_FORMAT_R32_TYPELESS ? D3D12_BUFFER_SRV_FLAG_RAW : 0}};
    ID3D12Device_CreateShaderResourceView(device, resource, &view, slot(heap, index));
}

static void write_buffer(ID3D12DescriptorHeap *heap, UINT index, ID3D12Resource *resource, DXGI_FORMAT format,
                         UINT first, UINT count, UINT stride) {
    const D3D12_UNORDERED_ACCESS_VIEW_DESC view = {
        .Format = format, .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
        .Buffer = {first, count, stride, 0, format == DXGI_FORMAT_R32_TYPELESS ? D3D12_BUFFER_UAV_FLAG_RAW : 0}};
    ID3D12Device_CreateUnorderedAccessView(device, resource, NULL, &view, slot(heap, index));
}

// Structures of 6, 10 and 2 bytes that start in the middle of a word.
static int describe(ID3D12DescriptorHeap *heap, ID3D12Resource *source) {
    read_buffer(heap, 0, source, DXGI_FORMAT_R32_TYPELESS, 0, VIEW_END / 4, 0);
    read_buffer(heap, 1, source, 0, THREES / 6, THREE_COUNT, 6);
    read_buffer(heap, 2, source, 0, RECORDS / 10, RECORD_COUNT, 10);
    ID3D12Device_CreateShaderResourceView(device, picture, NULL, slot(heap, 3));
    ID3D12Device_CreateShaderResourceView(device, picture, NULL, slot(heap, 4));
    read_buffer(heap, 5, cells, DXGI_FORMAT_R16G16B16A16_FLOAT, CELLS / 8, 64, 0);
    ID3D12Device_CreateShaderResourceView(device, whole_picture, NULL, slot(heap, 6));
    read_buffer(heap, 7, cells, DXGI_FORMAT_R16G16_SINT, WHOLE_CELLS / 4, 64, 0);
    write_buffer(heap, 8, results, DXGI_FORMAT_R32_TYPELESS, 0, RESULTS / 4, 0);
    write_buffer(heap, 9, work, 0, ONES / 2, ONE_COUNT, 2);
    write_buffer(heap, 10, work, 0, COPIES / 10, COPY_COUNT, 10);
    ID3D12Device_CreateUnorderedAccessView(device, picture, NULL, NULL, slot(heap, 11));
    ID3D12Device_CreateUnorderedAccessView(device, whole_picture, NULL, NULL, slot(heap, 12));
    write_buffer(heap, 13, cells, DXGI_FORMAT_R16G16B16A16_FLOAT, CELLS / 8, 64, 0);
    write_buffer(heap, 14, cells, DXGI_FORMAT_R16G16_SINT, WHOLE_CELLS / 4, 64, 0);
    ID3D12Device_CreateUnorderedAccessView(device, single_picture, NULL, NULL, slot(heap, 15));
    return 1;
}

static int prepare(void) {
    const D3D12_RESOURCE_FLAGS uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    const D3D12_RESOURCE_STATES written = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    void *p;
    if (!make(D3D12_HEAP_TYPE_UPLOAD, PAGE, 1, 0, 0, D3D12_RESOURCE_STATE_GENERIC_READ, &upload) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, PAGE, 1, 0, 0, D3D12_RESOURCE_STATE_COPY_DEST, &data) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, PAGE, 1, 0, uav, D3D12_RESOURCE_STATE_COPY_DEST, &work) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, RESULTS, 1, 0, uav, written, &results) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, PAGE, 1, 0, uav, written, &cells) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, 8, 8, DXGI_FORMAT_R16G16B16A16_FLOAT, uav, written, &picture) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, 8, 8, DXGI_FORMAT_R16G16B16A16_UINT, uav, written, &whole_picture) ||
        !make(D3D12_HEAP_TYPE_DEFAULT, 8, 8, DXGI_FORMAT_R32_FLOAT, uav, written, &single_picture) ||
        !make(D3D12_HEAP_TYPE_READBACK, RESULTS, 1, 0, 0, D3D12_RESOURCE_STATE_COPY_DEST, &readback) ||
        FAILED(ID3D12Resource_Map(upload, 0, NULL, &p)))
        return 0;
    // No pattern is a NaN, which a shader may change.
    for (UINT i = 0; i < PAGE / 2; ++i)
        input[i] = (i * 0x0925 + 0x11) & 0xfbff;
    for (UINT i = 0; i < COUNT; ++i)
        input[i] = halves[i];
    for (UINT i = 0; i < NARROWS; ++i) {
        input[32 + 2 * i] = (U16)narrows[i];
        input[33 + 2 * i] = narrows[i] >> 16;
    }
    for (UINT i = 0; i < WHOLES; ++i)
        input[128 + i] = wholes[i];
    for (UINT i = 0; i < 128; ++i)
        input[ROWS / 2 + i] = 0x3c00 + i;
    // Three corners around the image, each with its own depth.
    static const U16 corners[18] = {0xbc00, 0xbc00, 0, 0xfffe, 0xfff9, 0x7fff, 0x4200, 0xbc00, 1, 0xfffe, 0xfff9, 0x7fff,
                                    0xbc00, 0x4200, 2, 0xfffe, 0xfff9, 0x7fff};
    for (UINT i = 0; i < 18; ++i)
        input[VERTICES / 2 + i] = corners[i];
    for (UINT i = 0; i < PAGE / 2; ++i)
        ((volatile U16 *)p)[i] = input[i];
    ID3D12Resource_Unmap(upload, 0, NULL);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, data, 0, upload, 0, PAGE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, work, 0, upload, 0, PAGE);
    change(data, D3D12_RESOURCE_STATE_COPY_DEST,
           D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_COPY_SOURCE);
    change(work, D3D12_RESOURCE_STATE_COPY_DEST, written);
    const D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 16,
                                              .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &views, &IID_ID3D12DescriptorHeap, (void **)&heaps[i])) ||
            !describe(heaps[i], i ? data : upload))
            return 0;
    return submit();
}

static void attach(UINT source, UINT base, int graphics) {
    const D3D12_GPU_VIRTUAL_ADDRESS address = ID3D12Resource_GetGPUVirtualAddress(upload);
    const D3D12_GPU_DESCRIPTOR_HANDLE table = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[source]);
    const UINT constants[4] = {base, 0xfbff0001, 0x7fff8000, 1};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &heaps[source]);
    if (graphics) {
        ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, roots);
        ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(list, 0, 4, constants, 0);
        ID3D12GraphicsCommandList_SetGraphicsRootConstantBufferView(list, 1, address + ROWS);
        ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(list, 2, address + ROOTS);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 3, table);
    } else {
        ID3D12GraphicsCommandList_SetComputeRootSignature(list, roots);
        ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(list, 0, 4, constants, 0);
        ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(list, 1, address + ROWS);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(list, 2, address + ROOTS);
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 3, table);
    }
}

static int dispatch(D3D12_SHADER_BYTECODE code, UINT source, UINT base, UINT groups) {
    const D3D12_COMPUTE_PIPELINE_STATE_DESC desc = {.pRootSignature = roots, .CS = code};
    ID3D12PipelineState *pipeline;
    if (FAILED(ID3D12Device_CreateComputePipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 0;
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    attach(source, base, 0);
    ID3D12GraphicsCommandList_Dispatch(list, groups, 1, 1);
    settle();
    return 1;
}

static const U16 *open(void) {
    void *p;
    return SUCCEEDED(ID3D12Resource_Map(readback, 0, NULL, &p)) ? p : NULL;
}

// One round with the table of the root signature, and one with the heap.
static UINT compute(UINT source, int heap) {
#define CODE(name) ((D3D12_SHADER_BYTECODE){name, sizeof(name)})
    if (!dispatch(heap ? CODE(floats_heap) : CODE(floats), source, FLOATS_AT, COUNT * COUNT / 32) ||
        !dispatch(CODE(narrow), source, NARROW_AT, 1) || !dispatch(CODE(integers), source, WHOLES_AT, 8))
        return 10;
    if (!dispatch(heap ? CODE(memory_heap) : CODE(memory), source, MEMORY_AT, 2))
        return 11;
    if (!dispatch(CODE(constants), source, CONSTANTS_AT, 1))
        return 12;
    if (!dispatch(heap ? CODE(waves_heap) : CODE(waves), source, WAVES_AT, 1))
        return 13;
    if (!dispatch(heap ? CODE(paint_heap) : CODE(paint), source, 0, 1))
        return 14;
    if (!dispatch(CODE(minimum), source, MINIMUM_AT, 1))
        return 17;
    if (!dispatch(heap ? CODE(lengths_heap) : CODE(lengths), source, LENGTHS_AT, 1))
        return 18;
    if (!dispatch(CODE(alone), source, ALONE_AT, 1))
        return 19;
    const D3D12_RESOURCE_STATES written = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    ID3D12Resource *const read[3] = {picture, whole_picture, cells};
    for (UINT i = 0; i < 3; ++i)
        change(read[i], written, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    if (!dispatch(heap ? CODE(look_heap) : CODE(look), source, LOOK_AT, 1))
        return 15;
    for (UINT i = 0; i < 3; ++i)
        change(read[i], D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, written);
    change(results, written, D3D12_RESOURCE_STATE_COPY_SOURCE);
    change(work, written, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 0, results, 0, WORK_AT);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, WORK_AT, work, 0, PAGE);
    change(results, D3D12_RESOURCE_STATE_COPY_SOURCE, written);
    change(work, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
    // The next round starts from the same bytes.
    ID3D12GraphicsCommandList_CopyBufferRegion(list, work, 0, data, 0, PAGE);
    change(work, D3D12_RESOURCE_STATE_COPY_DEST, written);
    const U16 *out;
    if (!submit() || !(out = open()))
        return 16;
    check_floats(out + FLOATS_AT / 2);
    check_narrow(out + NARROW_AT / 2);
    check_wholes(out + WHOLES_AT / 2);
    check_memory(out + MEMORY_AT / 2, out + WORK_AT / 2);
    check_constants(out + CONSTANTS_AT / 2);
    for (UINT i = 0; i < 64; ++i) {
        const UINT bad = ((const UINT *)out)[WAVES_AT / 4 + i];
        check(!bad, 8, i, bad >> 16, bad);
    }
    check_look(out + LOOK_AT / 2);
    check_minimum((const UINT *)(out + MINIMUM_AT / 2));
    check_lengths((const UINT *)(out + LENGTHS_AT / 2));
    check_alone(out + ALONE_AT / 2);
    ID3D12Resource_Unmap(readback, 0, &(D3D12_RANGE){0, 0});
    return 0;
}

enum { PLAIN, MINIMUM, MODEL5, PATCHES, GEOMETRY };

static UINT draw(int kind) {
    static const D3D12_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R16G16_FLOAT, 0, 0, 0, 0}, {"U", 0, DXGI_FORMAT_R16G16_UINT, 0, 4, 0, 0},
        {"S", 0, DXGI_FORMAT_R16G16_SINT, 0, 8, 0, 0}};
    static const DXGI_FORMAT formats[2] = {DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT};
    D3D12_GRAPHICS_PIPELINE_STATE_DESC desc = {
        .pRootSignature = roots,
        .VS = kind == PATCHES ? CODE(knot_wide) : kind == MINIMUM ? CODE(leastcorner) :
              kind == MODEL5 ? CODE(minimum_vs) : CODE(corner),
        .PS = kind == PATCHES ? CODE(shade_wide) : kind == MINIMUM ? CODE(least) :
              kind == MODEL5 ? CODE(minimum_ps) : CODE(shade),
        .SampleMask = ~0u, .RasterizerState = {.FillMode = D3D12_FILL_MODE_SOLID, .CullMode = D3D12_CULL_MODE_NONE},
        .InputLayout = {layout, 3}, .NumRenderTargets = 2, .RTVFormats = {formats[0], formats[1]}, .SampleDesc = {1, 0},
        .PrimitiveTopologyType = kind == PATCHES ? D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH :
                                                   D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE};
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = desc.BlendState.RenderTarget[1].RenderTargetWriteMask = 15;
    if (kind == PATCHES) {
        desc.HS = CODE(pull_wide);
        desc.DS = CODE(place_wide);
    } else if (kind == GEOMETRY)
        desc.GS = CODE(spread);
    ID3D12PipelineState *pipeline;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(device, &desc, &IID_ID3D12PipelineState, (void **)&pipeline)))
        return 32 + kind;
    ID3D12Resource *targets[2];
    ID3D12DescriptorHeap *views;
    const D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(device, &heap, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 24;
    const D3D12_CPU_DESCRIPTOR_HANDLE first = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    D3D12_CPU_DESCRIPTOR_HANDLE handles[2] = {first, first};
    handles[1].ptr += ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    for (UINT i = 0; i < 2; ++i) {
        if (!make(D3D12_HEAP_TYPE_DEFAULT, SIDE, SIDE, formats[i], D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                  D3D12_RESOURCE_STATE_RENDER_TARGET, &targets[i]))
            return 25;
        ID3D12Device_CreateRenderTargetView(device, targets[i], NULL, handles[i]);
        const float ones[4] = {1, 1, 1, 1};
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, handles[i], ones, 0, NULL);
    }
    const D3D12_VERTEX_BUFFER_VIEW vertices = {ID3D12Resource_GetGPUVirtualAddress(upload) + VERTICES, 36, 12};
    const D3D12_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    const D3D12_RECT all = {0, 0, SIDE, SIDE};
    ID3D12GraphicsCommandList_SetPipelineState(list, pipeline);
    attach(0, 0, 1);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 2, handles, FALSE, NULL);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &all);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vertices);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, kind == PATCHES ?
        D3D_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST : D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, 0, 0);
    for (UINT i = 0; i < 2; ++i) {
        change(targets[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        const D3D12_TEXTURE_COPY_LOCATION from = {.pResource = targets[i]}, to = {
            .pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {i ? WHOLE_COLOR_AT : COLOR_AT, {formats[i], SIDE, SIDE, 1, (8 << i) * SIDE}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    }
    const U16 *out;
    if (!submit() || !(out = open()))
        return 26;
    check_pixels(16 + kind, out + COLOR_AT / 2, (const float *)(out + WHOLE_COLOR_AT / 2));
    ID3D12Resource_Unmap(readback, 0, &(D3D12_RANGE){0, 0});
    for (UINT i = 0; i < 2; ++i)
        ID3D12Resource_Release(targets[i]);
    ID3D12DescriptorHeap_Release(views);
    ID3D12PipelineState_Release(pipeline);
    return 0;
}

// Libraries look for both answers, and for the model that has the operations.
static int asked(void) {
    D3D12_FEATURE_DATA_D3D12_OPTIONS first = {0};
    D3D12_FEATURE_DATA_D3D12_OPTIONS4 fourth = {0};
    D3D12_FEATURE_DATA_SHADER_MODEL model = {D3D_SHADER_MODEL_6_6};
    if (FAILED(ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_D3D12_OPTIONS, &first, sizeof(first))) ||
        FAILED(ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_D3D12_OPTIONS4, &fourth, sizeof(fourth))) ||
        FAILED(ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_SHADER_MODEL, &model, sizeof(model))))
        return 0;
    const BOOL native = fourth.Native16BitShaderOpsSupported;
#ifdef BLACK_ANNOUNCED
    if (!native)
        return 0;
#endif
    return first.MinPrecisionSupport == (native ? D3D12_SHADER_MIN_PRECISION_SUPPORT_16_BIT :
                                                  D3D12_SHADER_MIN_PRECISION_SUPPORT_NONE) &&
           (!native || model.HighestShaderModel >= D3D_SHADER_MODEL_6_2);
}

uint64_t entry(void) {
    const D3D12_COMMAND_QUEUE_DESC direct = {0};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 1;
    if (!asked())
        return 2;
    ID3D12RootSignature *kinds[2];
    if (FAILED(ID3D12Device_CreateRootSignature(device, 0, corner, sizeof(corner), &IID_ID3D12RootSignature,
                                                (void **)&kinds[0])) ||
        FAILED(ID3D12Device_CreateRootSignature(device, 0, floats_heap, sizeof(floats_heap), &IID_ID3D12RootSignature,
                                                (void **)&kinds[1])))
        return 3;
    if (!prepare())
        return 4;
    // The views are in an upload heap in one round, and in a default heap in the other.
    for (UINT i = 0; i < 4 && !failure; ++i) {
        roots = kinds[i / 2];
        const UINT step = compute(i % 2, i / 2);
        if (step)
            return step | i << 8;
    }
    roots = kinds[0];
#ifdef BLACK_GEOMETRY
    const int last = GEOMETRY;
#else
    const int last = PATCHES;
#endif
    for (int kind = PLAIN; kind <= last && !failure; ++kind) {
        const UINT step = draw(kind);
        if (step)
            return step;
    }
    return failure ? failure : 0x1616f16;
}
