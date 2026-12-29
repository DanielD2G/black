// Numbers of 16 bits in every place where a shader can have them. probes/half12.c
// gives the inputs and knows the bits that have to come out.
#ifdef HEAP
#define FLAGS "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), "
#define VIEW(type, name, slot, at) static type name = ResourceDescriptorHeap[at]
#else
#define FLAGS "RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT), "
#define VIEW(type, name, slot, at) type name : register(slot)
#endif
#define ROOTS FLAGS "RootConstants(num32BitConstants=4, b1), CBV(b0), SRV(t8), " \
    "DescriptorTable(SRV(t0, numDescriptors=8), UAV(u0, numDescriptors=8)), " \
    "StaticSampler(s0, filter=FILTER_MIN_MAG_LINEAR_MIP_POINT, addressU=TEXTURE_ADDRESS_CLAMP, " \
    "addressV=TEXTURE_ADDRESS_CLAMP)"

struct Record { // 10 bytes
    half a;
    int16_t2 b;
    half2 c;
};

cbuffer Rows : register(b0) {
    half4 rows[4];
    int16_t3 some;
    half last;
    half single[3];
    float2 wide;
    uint16_t2 tail;
};
cbuffer Root : register(b1) {
    uint base;
    half2 pair;
    int16_t2 whole;
    uint row;
};

VIEW(ByteAddressBuffer, values, t0, 0);
VIEW(StructuredBuffer<half3>, threes, t1, 1);
VIEW(StructuredBuffer<Record>, records, t2, 2);
VIEW(Texture2D<half4>, image, t3, 3);
VIEW(Texture2D<float4>, wide_image, t4, 4);
VIEW(Buffer<half4>, texels, t5, 5);
VIEW(Texture2D<uint16_t4>, whole_image, t6, 6);
VIEW(Buffer<int16_t2>, whole_texels, t7, 7);
ByteAddressBuffer root_values : register(t8);
VIEW(RWByteAddressBuffer, result, u0, 8);
VIEW(RWStructuredBuffer<uint16_t>, ones, u1, 9);
VIEW(RWStructuredBuffer<Record>, copies, u2, 10);
VIEW(RWTexture2D<half4>, picture, u3, 11);
VIEW(RWTexture2D<uint16_t4>, whole_picture, u4, 12);
VIEW(RWBuffer<half4>, cells, u5, 13);
VIEW(RWBuffer<int16_t2>, whole_cells, u6, 14);
VIEW(RWTexture2D<half>, single_picture, u7, 15);
SamplerState smooth : register(s0);

static const uint COUNT = 24;

// Every pair of the first halves of the buffer. 32 results of 16 bits each.
[RootSignature(ROOTS)]
[numthreads(32, 1, 1)]
void floats(uint id : SV_DispatchThreadID) {
    if (id >= COUNT * COUNT) return;
    const half a = values.Load<half>(2 * (id % COUNT)), b = values.Load<half>(2 * (id / COUNT));
    const uint at = base + 64 * id;
    result.Store(at, half4(a + b, a - b, a * b, a / b));
    result.Store(at + 8, half4(min(a, b), max(a, b), a < b ? a : b, saturate(a)));
    result.Store(at + 16, half4(abs(a), -a, floor(a), ceil(a)));
    result.Store(at + 24, half4(trunc(a), round(a), frac(a), sqrt(a)));
    result.Store(at + 32, half4(rcp(a), exp2(a), log2(a), sin(a)));
    result.Store(at + 40, half4(1 / float(a), exp2(float(a)), log2(float(a)), sin(float(a))));
    uint tests = 0;
    if (a < b) tests |= 1;
    if (a <= b) tests |= 2;
    if (a == b) tests |= 4;
    if (a != b) tests |= 8;
    if (a > b) tests |= 16;
    if (a >= b) tests |= 32;
    if (isnan(a)) tests |= 64;
    if (isinf(a)) tests |= 128;
    if (isfinite(a)) tests |= 256;
    result.Store(at + 48, uint2(tests, asuint(float(a))));
    result.Store(at + 56, uint2(asuint(f16tof32(asuint16(a))), asuint16(half(float(a) * float(b)))));
}

// 32-bit floats and integers that become halves.
[RootSignature(ROOTS)]
[numthreads(32, 1, 1)]
void narrow(uint id : SV_DispatchThreadID) {
    const uint bits = values.Load(64 + 4 * id);
    const float f = asfloat(bits);
    const uint at = base + 16 * id;
    result.Store(at, uint2(asuint16(half(f)), f32tof16(f)));
    result.Store(at + 8, uint2(asuint16(half(int(bits))), asuint16(half(bits))));
}

// Every pair of 16 integers.
[RootSignature(ROOTS)]
[numthreads(32, 1, 1)]
void integers(uint id : SV_DispatchThreadID) {
    const uint16_t a = values.Load<uint16_t>(256 + 2 * (id % 16)), b = values.Load<uint16_t>(256 + 2 * (id / 16));
    const int16_t s = int16_t(a), t = int16_t(b);
    const uint at = base + 64 * id;
    result.Store(at, uint16_t4(a + b, a - b, a * b, uint16_t(b ? a / b : 0)));
    result.Store(at + 8, uint16_t4(uint16_t(b ? a % b : 0), uint16_t(b && t != -1 ? s / t : 0),
                                   uint16_t(b && t != -1 ? s % t : 0), a & b));
    result.Store(at + 16, uint16_t4(a | b, a ^ b, ~a, a << (b & 31)));
    result.Store(at + 24, uint16_t4(a >> (b & 31), uint16_t(s >> (b & 31)), min(a, b), max(a, b)));
    result.Store(at + 32, uint16_t4(uint16_t(min(s, t)), uint16_t(max(s, t)), uint16_t(-s), uint16_t(abs(s))));
    uint tests = 0;
    if (a < b) tests |= 1;
    if (s < t) tests |= 2;
    if (a >= b) tests |= 4;
    if (s >= t) tests |= 8;
    if (a == b) tests |= 16;
    result.Store(at + 40, uint2(tests, uint(a)));
    result.Store(at + 48, uint2(int(s), countbits(a)));
    result.Store(at + 56, uint2(reversebits(a), (firstbitlow(a) & 255) | (firstbithigh(a) & 255) << 8 |
                                (uint(firstbithigh(s)) & 255) << 16));
}

groupshared half shared_halves[64];
groupshared int16_t2 shared_pairs[32];
groupshared Record shared_records[8];

// Loads and stores at any even address. Threads next to each other write the
// halves of one word.
[RootSignature(ROOTS)]
[numthreads(32, 1, 1)]
void memory(uint id : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    const uint at = base + 64 * id;
    result.Store(at, values.Load<uint16_t4>(2 * id));
    result.Store(at + 8, uint16_t4(values.Load<uint16_t3>(2 * id), values.Load<uint16_t>(2 * id)));
    // The view has 1024 bytes and reads after them give zero.
    result.Store(at + 16, values.Load<uint16_t4>(1008 + 2 * id));
    result.Store(at + 24, half4(threes[id], 0));
    const Record r = records[id];
    result.Store(at + 32, half4(r.a, asfloat16(r.b), r.c.y));
    result.Store(at + 40, uint16_t4(root_values.Load<uint16_t2>(2 * id + 2), values.Load<uint16_t2>(4 * id)));
    uint count, stride, more, other;
    threes.GetDimensions(count, stride);
    ones.GetDimensions(more, other);
    result.Store(at + 48, uint4(count << 16 | stride, more << 16 | other, values.Load(4 * id), 0));
    shared_halves[lane] = half(lane) * 0.25;
    shared_pairs[lane] = int16_t2(-int(lane), 1000 + lane);
    if (lane < 8) shared_records[lane] = records[lane];
    ones[id] = uint16_t(0x8001 + 3 * id);
    if (id < 20) copies[id] = r;
    AllMemoryBarrierWithGroupSync();
    const uint next = (lane + 1) & 31;
    const half h = shared_halves[next];
    const int16_t2 p = shared_pairs[next];
    const Record kept = shared_records[next & 7];
    const uint more_at = base + 64 * 64 + 16 * id;
    result.Store(more_at, uint16_t4(asuint16(h), uint16_t2(p), asuint16(kept.c.x)));
    result.Store(more_at + 8, uint16_t4(ones[id ^ 1], uint16_t(kept.b.y), asuint16(kept.a), 7));
}

// Here the length is all that the shader wants of these views.
[RootSignature(ROOTS)]
[numthreads(1, 1, 1)]
void lengths() {
    uint size;
    uint2 of[4];
    values.GetDimensions(size);
    threes.GetDimensions(of[0].x, of[0].y);
    records.GetDimensions(of[1].x, of[1].y);
    ones.GetDimensions(of[2].x, of[2].y);
    copies.GetDimensions(of[3].x, of[3].y);
    result.Store(base, uint4(of[0], of[1]));
    result.Store(base + 16, uint4(of[2], of[3]));
    result.Store(base + 32, size);
}

[RootSignature(ROOTS)]
[numthreads(1, 1, 1)]
void constants() {
    result.Store(base, rows[0]);
    result.Store(base + 8, rows[3]);
    result.Store(base + 16, rows[row]);
    result.Store(base + 24, half4(rows[row + 1][row], single[0], single[row], single[2]));
    result.Store(base + 32, uint16_t4(uint16_t3(some), asuint16(last)));
    result.Store(base + 40, wide);
    result.Store(base + 48, uint16_t4(tail, asuint16(pair)));
    result.Store(base + 56, whole);
    result.Store(base + 60, row);
}

// With -no-legacy-cbuf-layout a compiler up to 1.7.2212 loads each constant by
// its address. It leaves 4 bytes between the components of a vector, so there
// are none here.
struct Single { // 12 bytes, and 16 in an array
    half a;
    uint16_t b;
    float c;
    int16_t d;
    half e;
};
cbuffer Singles : register(b0) {
    half first;
    uint16_t second;
    Single singles[4];
};
cbuffer Few : register(b1) {
    uint few_base;
    half few_a, few_b;
    int16_t few_c, few_d;
};

[RootSignature(ROOTS)]
[numthreads(4, 1, 1)]
void alone(uint id : SV_DispatchThreadID) {
    const Single s = singles[id];
    const uint at = few_base + 24 * id;
    result.Store(at, uint16_t4(asuint16(first), second, asuint16(s.a), s.b));
    result.Store(at + 8, s.c);
    result.Store(at + 12, uint16_t2(asuint16(s.d), asuint16(s.e)));
    result.Store(at + 16, uint16_t4(asuint16(few_a), asuint16(few_b), asuint16(few_c), asuint16(few_d)));
}

// Halves and their 32-bit twins have to agree, so the bits stay zero.
[RootSignature(ROOTS)]
[numthreads(64, 1, 1)]
void waves(uint id : SV_GroupIndex) {
    const uint16_t u = uint16_t(id * 0x0421 + 1);
    const int16_t s = int16_t(id % 5) - 2;
    const half h = half(id % 7) - 2.5;
    const float f = h;
    const half2 v = half2(h, id % 3);
    uint bad = 0;
    if (WaveActiveSum(h) != WaveActiveSum(f)) bad |= 1;
    if (WavePrefixSum(h) != WavePrefixSum(f)) bad |= 2;
    if (WaveActiveMin(h) != WaveActiveMin(f)) bad |= 4;
    if (WaveActiveMax(h) != WaveActiveMax(f)) bad |= 8;
    if (WaveActiveProduct(half(id % 16 ? 1 : 2)) != WaveActiveProduct(float(id % 16 ? 1 : 2))) bad |= 16;
    if (WaveActiveSum(s) != WaveActiveSum(int(s))) bad |= 32;
    if (WavePrefixSum(s) != WavePrefixSum(int(s))) bad |= 64;
    if (WaveActiveMin(s) != WaveActiveMin(int(s))) bad |= 128;
    if (WaveActiveMax(u) != WaveActiveMax(uint(u))) bad |= 256;
    if (WaveActiveMax(s) != WaveActiveMax(int(s))) bad |= 512;
    if (WaveActiveMin(u) != WaveActiveMin(uint(u))) bad |= 1024;
    if (WavePrefixProduct(int16_t(id % 9 ? 1 : 2)) != WavePrefixProduct(int(id % 9 ? 1 : 2))) bad |= 2048;
    if (WaveReadLaneFirst(h) != WaveReadLaneFirst(f)) bad |= 1 << 12;
    if (WaveReadLaneAt(u, WaveGetLaneCount() - 1) != WaveReadLaneAt(uint(u), WaveGetLaneCount() - 1)) bad |= 1 << 13;
    if (WaveActiveAllEqual(h) || !WaveActiveAllEqual(WaveReadLaneFirst(h))) bad |= 1 << 14;
    if (any(WaveActiveSum(v) != WaveActiveSum(float2(v)))) bad |= 1 << 15;
    if (QuadReadAcrossX(h) != QuadReadAcrossX(f)) bad |= 1 << 16;
    if (QuadReadAcrossY(s) != QuadReadAcrossY(int(s))) bad |= 1 << 17;
    if (any(QuadReadAcrossDiagonal(v) != QuadReadAcrossDiagonal(float2(v)))) bad |= 1 << 18;
    if (QuadReadLaneAt(u, 2) != QuadReadLaneAt(uint(u), 2)) bad |= 1 << 19;
    // The smallest denormal, once for each lane.
    if (asuint16(WaveActiveSum(asfloat16(uint16_t(1)))) != WaveActiveCountBits(true)) bad |= 1 << 20;
#ifdef HEAP
    const uint4 same = WaveMatch(h), twin = WaveMatch(f);
    if (any(same != twin)) bad |= 1 << 21;
    if (WaveMultiPrefixSum(h, same) != WaveMultiPrefixSum(f, same)) bad |= 1 << 22;
    if (WaveMultiPrefixSum(s, same) != WaveMultiPrefixSum(int(s), same)) bad |= 1 << 23;
    const uint packed = values.Load(4 * id);
    const uint16_t4 parts = unpack_u8u16(packed);
    const int16_t4 whole_parts = unpack_s8s16(packed);
    if (any(uint4(parts) != unpack_u8u32(packed))) bad |= 1 << 24;
    if (any(int4(whole_parts) != unpack_s8s32(packed))) bad |= 1 << 25;
    if (uint(pack_u8(parts)) != packed) bad |= 1 << 26;
    const int16_t4 beyond = whole_parts * int16_t(3);
    if (uint(pack_clamp_u8(beyond)) != uint(pack_clamp_u8(int4(beyond)))) bad |= 1 << 27;
    if (uint(pack_clamp_s8(beyond)) != uint(pack_clamp_s8(int4(beyond)))) bad |= 1 << 28;
    if (dot2add(v, half2(0.5, 4), 1.25) != v.x * 0.5 + v.y * 4.0 + 1.25) bad |= 1 << 29;
#endif
    result.Store(base + 4 * id, bad);
}

[RootSignature(ROOTS)]
[numthreads(8, 8, 1)]
void paint(uint2 id : SV_DispatchThreadID) {
    const uint i = 8 * id.y + id.x;
    picture[id] = half4(half(i) * 0.125, -half(id.x), asfloat16(uint16_t(i + 1)), 65504);
    whole_picture[id] = uint16_t4(i, 0xffff - i, 0x8000, id.y);
    cells[i] = half4(i, 0.1, asfloat16(uint16_t(0x7c00)), -half(id.x));
    whole_cells[i] = int16_t2(-int(i), 32767 - i);
    single_picture[id] = half(i) + 0.5;
}

[RootSignature(ROOTS)]
[numthreads(8, 8, 1)]
void look(uint2 id : SV_DispatchThreadID) {
    const uint i = 8 * id.y + id.x, at = base + 64 * i;
    result.Store(at, image.Load(int3(id, 0)));
    result.Store(at + 8, whole_image.Load(int3(id, 0)));
    result.Store(at + 16, texels[i]);
    result.Store(at + 24, uint16_t4(uint16_t2(whole_texels[i]), asuint16(single_picture[id]), 0));
    const float2 uv = (id + 0.75) / 8;
    result.Store(at + 32, image.SampleLevel(smooth, uv, 0));
    result.Store(at + 40, half4(wide_image.SampleLevel(smooth, uv, 0)));
    result.Store(at + 48, image.Gather(smooth, uv));
    result.Store(at + 56, half4(wide_image.Gather(smooth, uv)));
}

// Metal passes no more than one of these in a register to and from a patch.
#ifdef WIDE
typedef int16_t4 Whole;
typedef half4 Flat;
typedef uint16_t4 One;
#else
typedef int16_t2 Whole;
typedef half2 Flat;
typedef uint16_t One;
#endif

struct Between {
    float4 at : SV_Position;
    half2 a : A;
    float2 wide_a : B;
    noperspective half2 b : C;
    noperspective float2 wide_b : D;
    centroid half c : E;
    nointerpolation Whole i : F;
    nointerpolation Flat flat : G;
    nointerpolation One u : H;
    half2 clip : SV_ClipDistance;
};

// The attributes come from halves and integers of 16 bits.
[RootSignature(ROOTS)]
Between corner(half2 at : POSITION, uint16_t2 u : U, int16_t2 s : S) {
    Between v = (Between)0;
    const float w = 1 + u.x;
    v.at = float4(at * w, 0.5 * w, w);
    v.a = half2(at * 3 + 0.25);
    v.wide_a = at * 3 + 0.25;
    v.b = half2(at.yx * 7);
    v.wide_b = at.yx * 7;
    v.c = at.x;
    v.i.xy = s;
    v.flat.xy = half2(asfloat16(uint16_t(1)), 65504);
    v.u.x = u.y;
    v.clip = half2(at.y + 2, 2 - at.x);
    return v;
}

struct Pixel {
    half4 color : SV_Target0;
    float4 whole : SV_Target1;
};

[RootSignature(ROOTS)]
Pixel shade(Between v) {
    uint bad = 0;
    if (any(abs(v.a - v.wide_a) > 0.01)) bad |= 1;
    if (any(abs(v.b - v.wide_b) > 0.01)) bad |= 2;
    if (any(abs(ddx(v.a) - ddx(v.wide_a)) > 0.02)) bad |= 4;
    if (any(abs(ddy_fine(v.b) - ddy_fine(v.wide_b)) > 0.02)) bad |= 8;
    if (abs(fwidth(v.a.x) - fwidth(v.wide_a.x)) > 0.04) bad |= 16;
    if (any(v.i.xy != int16_t2(-7, 32767)) || v.u.x != 0xfffe) bad |= 32;
    if (asuint16(v.flat.x) != 1 || v.flat.y != 65504) bad |= 64;
    if (abs(v.c * 3 + 0.25 - v.a.x) > 0.02) bad |= 128;
    const half2 between = EvaluateAttributeAtSample(v.a, 0);
    if (any(abs(between - v.a) > 0.01)) bad |= 256;
    if (any(abs(v.clip - (2 + float2(1, -1) * (v.wide_a.yx - 0.25) / 3)) > 0.01)) bad |= 512;
    Pixel p;
    p.color = half4(half(bad), 0.1, -2.5, asfloat16(uint16_t(3)));
    p.whole = float4(v.i.xy, v.u.x, bad);
    return p;
}

struct Point {
    float4 at : SV_Position;
    half2 a : A;
    nointerpolation Whole i : F;
};
struct Patch {
    float edges[3] : SV_TessFactor;
    float inside : SV_InsideTessFactor;
    Flat more : MORE;
    Whole whole : WHOLE;
};

// The same picture through a patch.
[RootSignature(ROOTS)]
Point knot(half2 at : POSITION, uint16_t2 u : U, int16_t2 s : S) {
    Point v = (Point)0;
    const float w = 1 + u.x;
    v.at = float4(at * w, 0.5 * w, w);
    v.a = at;
    v.i.xy = s;
    return v;
}

Patch measure(InputPatch<Point, 3> p) {
    Patch c = (Patch)0;
    c.edges[0] = c.edges[1] = c.edges[2] = c.inside = 3;
    c.more.xy = half2(p[0].a.x * 0 + 0.25, 65504);
    c.whole.xy = int16_t2(-7, 32767);
    return c;
}

[domain("tri")]
[partitioning("integer")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(3)]
[patchconstantfunc("measure")]
Point pull(InputPatch<Point, 3> p, uint i : SV_OutputControlPointID) {
    return p[i];
}

[domain("tri")]
Between place(Patch c, float3 where : SV_DomainLocation, const OutputPatch<Point, 3> p) {
    Between v = (Between)0;
    const half3 h = half3(where);
    v.at = p[0].at * where.x + p[1].at * where.y + p[2].at * where.z;
    const half2 at = p[0].a * h.x + p[1].a * h.y + p[2].a * h.z;
    v.a = at * 3 + c.more.x;
    v.wide_a = v.a;
    v.b = at.yx * 7;
    v.wide_b = v.b;
    v.c = at.x;
    if (all(c.whole == p[1].i)) v.i = c.whole;
    v.flat.xy = half2(asfloat16(uint16_t(1)), c.more.y);
    v.u.x = 0xfffe;
    v.clip = half2(at.y + 2, 2 - at.x);
    return v;
}

// The same picture through a geometry shader.
[maxvertexcount(3)]
void spread(triangle Between v[3], inout TriangleStream<Between> out_vertices) {
    for (uint i = 0; i < 3; ++i) {
        Between o = v[i];
        o.a = v[i].a + half2(0, 0);
        out_vertices.Append(o);
    }
}
