// Shaders of probes/matrix12.c. T is what a view gives: float4, uint4 or int4. W is the same for a writable view,
// where "unorm float4" and "snorm float4" exist too. S is T with one component. N is the words of a structure.
#define CLAMP "addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, addressW=TEXTURE_ADDRESS_CLAMP"
#define ROOTS "RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT), RootConstants(num32BitConstants=16, b0), " \
    "SRV(t0, space=1), UAV(u0, space=1), DescriptorTable(SRV(t0, numDescriptors=10), UAV(u0, numDescriptors=6)), " \
    "DescriptorTable(Sampler(s4)), DescriptorTable(SRV(t0, space=2, numDescriptors=unbounded)), " \
    "StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_POINT, " CLAMP "), " \
    "StaticSampler(s1, filter=FILTER_MIN_MAG_MIP_LINEAR, " CLAMP "), " \
    "StaticSampler(s2, filter=FILTER_COMPARISON_MIN_MAG_MIP_POINT, comparisonFunc=COMPARISON_GREATER_EQUAL, " CLAMP ")"

cbuffer Now : register(b0) {
    uint3 size;            // Texels of the level. The third is the depth, the layers, 6 per cube, or the samples.
    uint op, dim, mip, at, to;  // `at` is a byte of `wanted` or a layer, `to` a byte of `result`.
    float4 value, more;
};
static const uint LINE = 0, ONE = 1, ONES = 2, TWO = 3, TWOS = 4, THREE = 5, CUBE = 6, CUBES = 7;   // dim
static const uint LOAD = 0, POINT = 1, LINEAR = 2, GATHER = 3, COMPARE = 4, GATHERCMP = 5;          // op
ByteAddressBuffer wanted : register(t0, space1);
RWByteAddressBuffer result : register(u0, space1);
SamplerState nearest : register(s0), smooth : register(s1), given : register(s4);
SamplerComparisonState against : register(s2);

uint3 place(uint i) { return uint3(i % size.x, i / size.x % size.y, i / (size.x * size.y)); }

float3 toward(uint face, float2 uv) {
    const float2 p = 2 * uv - 1;
    switch (face) {
    case 0: return float3(1, -p.y, -p.x);
    case 1: return float3(-1, -p.y, p.x);
    case 2: return float3(p.x, 1, p.y);
    case 3: return float3(p.x, -1, -p.y);
    case 4: return float3(p.x, -p.y, 1);
    default: return float3(-p.x, -p.y, -1);
    }
}

#ifdef READ
Buffer<T> line_ : register(t0);
Texture1D<T> one : register(t1);
Texture1DArray<T> ones : register(t2);
Texture2D<T> two : register(t3);
Texture2DArray<T> twos : register(t4);
Texture3D<T> three : register(t5);
TextureCube<T> cube : register(t6);
TextureCubeArray<T> cubes : register(t7);
Texture2DMS<T> samples : register(t8);
Texture2DMSArray<T> sampless : register(t9);
Texture2D<T> many[] : register(t0, space2);

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void load(uint i : SV_DispatchThreadID) {
    const int3 p = place(i);
    if (i >= size.x * size.y * size.z)
        return;
    T got = 0;
    switch (dim) {
    case LINE: got = line_[at + i]; break;
    case ONE: got = one.Load(int2(p.x, mip)); break;
    case ONES: got = ones.Load(int3(p.xz, mip)); break;
    case TWO: got = two.Load(int3(p.xy, mip)); break;
    case TWOS: got = twos.Load(int4(p, mip)); break;
    case THREE: got = three.Load(int4(p, mip)); break;
    }
    result.Store4(to + 16 * i, asuint(got));
}

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void open(uint i : SV_DispatchThreadID) {
    if (i < size.x * size.y)
        result.Store4(to + 16 * i, asuint(many[at].Load(int3(place(i).xy, mip))));
}

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void ms(uint i : SV_DispatchThreadID) {
    const int3 p = place(i);
    if (i < size.x * size.y * size.z)
        result.Store4(to + 16 * i, asuint(dim == TWOS ? sampless.Load(int3(p.xy, at), p.z) : samples.Load(p.xy, p.z)));
}
#endif

#ifdef SAMPLE // The same views, always of float4. `more` moves the place, in texels.
#ifdef COMPARES // Apart: Metal has one component for a texture that a program compares, whatever else the program does with it.
#define TAPS(view, where) if (op == COMPARE) got.x = view.SampleCmpLevelZero(against, where, value.x);
#define GATHERS(view, where) if (op == GATHERCMP) got = view.GatherCmp(against, where, value.x);
#else
#define TAPS(view, where) \
    if (op == POINT) got = view.SampleLevel(nearest, where, mip); \
    else if (op == LINEAR) got = view.SampleLevel(smooth, where, mip);
#define GATHERS(view, where) if (op == GATHER) got = view.Gather(nearest, where);
#endif
Texture1D<float4> one : register(t1);
Texture1DArray<float4> ones : register(t2);
Texture2D<float4> two : register(t3);
Texture2DArray<float4> twos : register(t4);
Texture3D<float4> three : register(t5);
TextureCube<float4> cube : register(t6);
TextureCubeArray<float4> cubes : register(t7);

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void taps(uint i : SV_DispatchThreadID) {
    if (i >= size.x * size.y * size.z)
        return;
    const uint3 p = place(i);
    const float3 uv = float3((p + .5 + more.xyz) / size);
    const float3 way = toward(p.z % 6, uv.xy);
    float4 got = 0;
    switch (dim) {
    case ONE: TAPS(one, uv.x) break;
    case ONES: TAPS(ones, float2(uv.x, p.z)) break;
    case TWO: TAPS(two, uv.xy) GATHERS(two, uv.xy) break;
    case TWOS: TAPS(twos, float3(uv.xy, p.z)) GATHERS(twos, float3(uv.xy, p.z)) break;
#ifndef COMPARES
    case THREE: TAPS(three, uv) break;
#endif
    case CUBE: TAPS(cube, way) GATHERS(cube, way) break;
    case CUBES: TAPS(cubes, float4(way, p.z / 6)) GATHERS(cubes, float4(way, p.z / 6)) break;
    }
    result.Store4(to + 16 * i, asuint(got));
}

// Any sampler: each element of `wanted` is a place and the two gradients, or with `op` a place and a reference.
SamplerComparisonState judged : register(s4);
[RootSignature(ROOTS)] [numthreads(1, 1, 1)]
void spots(uint i : SV_DispatchThreadID) {
    const float4 p = asfloat(wanted.Load4(at + 32 * i)), d = asfloat(wanted.Load4(at + 32 * i + 16));
    result.Store4(to + 16 * i, asuint(two.SampleGrad(given, p.xy, d.xy, d.zw)));
}
[RootSignature(ROOTS)] [numthreads(1, 1, 1)]
void volume(uint i : SV_DispatchThreadID) {
    const float3 p = asfloat(wanted.Load3(at + 32 * i));
    result.Store4(to + 16 * i, asuint(three.SampleLevel(given, p, 0)));
}
[RootSignature(ROOTS)] [numthreads(1, 1, 1)]
void judgeds(uint i : SV_DispatchThreadID) {
    const float4 p = asfloat(wanted.Load4(at + 32 * i));
    result.Store4(to + 16 * i, asuint(two.SampleCmpLevelZero(judged, p.xy, p.z)));
}
#endif

#ifdef WRITE
RWBuffer<W> line_ : register(u0);
RWTexture1D<W> one : register(u1);
RWTexture1DArray<W> ones : register(u2);
RWTexture2D<W> two : register(u3);
RWTexture2DArray<W> twos : register(u4);
RWTexture3D<W> three : register(u5);

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void store(uint i : SV_DispatchThreadID) {
    const uint3 p = place(i);
    if (i >= size.x * size.y * size.z)
        return;
    const T v = CAST(wanted.Load4(at + 16 * i));
    switch (dim) {
    case LINE: line_[i] = v; break;
    case ONE: one[p.x] = v; break;
    case ONES: ones[p.xz] = v; break;
    case TWO: two[p.xy] = v; break;
    case TWOS: twos[p] = v; break;
    case THREE: three[p] = v; break;
    }
}
// Apart, so that a refused read does not hide the write.
[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void fetch(uint i : SV_DispatchThreadID) {
    const uint3 p = place(i);
    if (i >= size.x * size.y * size.z)
        return;
    T got = 0;
    switch (dim) {
    case LINE: got = line_[i]; break;
    case ONE: got = one[p.x]; break;
    case ONES: got = ones[p.xz]; break;
    case TWO: got = two[p.xy]; break;
    case TWOS: got = twos[p]; break;
    case THREE: got = three[p]; break;
    }
    result.Store4(to + 16 * i, asuint(got));
}
#endif

#ifdef ATOMIC // op: 0 exchange, 1 add, 2 min, 3 max, 4 and, 5 or, 6 xor, 7 compare exchange with `mip`.
RWBuffer<S> line_ : register(u0);
RWTexture1D<S> one : register(u1);
RWTexture2D<S> two : register(u3);
RWTexture2DArray<S> twos : register(u4);
RWTexture3D<S> three : register(u5);
#ifdef INTEGER
#define CHANGE(where) switch (op) { \
    case 0: InterlockedExchange(where, v, old); break; \
    case 1: InterlockedAdd(where, v, old); break; \
    case 2: InterlockedMin(where, v, old); break; \
    case 3: InterlockedMax(where, v, old); break; \
    case 4: InterlockedAnd(where, v, old); break; \
    case 5: InterlockedOr(where, v, old); break; \
    case 6: InterlockedXor(where, v, old); break; \
    case 7: InterlockedCompareExchange(where, (S)mip, v, old); break; }
#else
#define CHANGE(where) InterlockedExchange(where, v, old);
#endif

[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void atomic(uint i : SV_DispatchThreadID) {
    const uint3 p = place(i);
    if (i >= size.x * size.y * size.z)
        return;
    const S v = CAST(wanted.Load(at + 16 * i));
    S old = 0;
    switch (dim) {
    case LINE: CHANGE(line_[i]) break;
    case ONE: CHANGE(one[p.x]) break;
    case TWO: CHANGE(two[p.xy]) break;
    case TWOS: CHANGE(twos[p]) break;
    case THREE: CHANGE(three[p]) break;
    }
    result.Store(to + 4 * i, asuint(old));
}
#endif

#ifdef ROWS // One structure of N words after the other, or bytes at any multiple of four.
struct Row { uint word[N]; };
StructuredBuffer<Row> rows : register(t0);
RWStructuredBuffer<Row> rows_out : register(u0);

[RootSignature(ROOTS)] [numthreads(8, 1, 1)]
void structured(uint i : SV_DispatchThreadID) {
    for (uint k = 0; k < N; ++k)
        result.Store(to + 4 * (N * i + k), op ? rows_out[i].word[k] : rows[i].word[k]);
}
[RootSignature(ROOTS)] [numthreads(8, 1, 1)]
void structured_store(uint i : SV_DispatchThreadID) {
    Row row;
    for (uint k = 0; k < N; ++k)
        row.word[k] = wanted.Load(at + 4 * (N * i + k));
    rows_out[i] = row;
}
#endif

#ifdef RAW
ByteAddressBuffer bytes : register(t0);
RWByteAddressBuffer bytes_out : register(u0);
[RootSignature(ROOTS)] [numthreads(64, 1, 1)]
void raw(uint i : SV_DispatchThreadID) { // op: 0 table, 1 root, 2 table for writing. 64 words from `at` on.
    const uint from = at + 4 * i;
    uint got = 0;
    if (op == 0)
        got = bytes.Load(from);
    else if (op == 1)
        got = wanted.Load(from);
    else {
        got = bytes_out.Load(from);
        bytes_out.Store(from, ~got);
    }
    result.Store(to + 4 * i, got);
}
#endif

#ifdef COUNTER
AppendStructuredBuffer<uint> added : register(u0);
ConsumeStructuredBuffer<uint> taken : register(u1);
[RootSignature(ROOTS)] [numthreads(16, 1, 1)]
void append(uint i : SV_DispatchThreadID) { added.Append(wanted.Load(at + 4 * i)); }
[RootSignature(ROOTS)] [numthreads(16, 1, 1)]
void consume(uint i : SV_DispatchThreadID) { result.Store(to + 4 * i, taken.Consume()); }
#endif

#ifdef MIPS // From one level to the next. `size` is the new level. op: 0 average, 1 smallest and largest.
Texture2DArray<float4> twos : register(t4);
Texture3D<float4> three : register(t5);
RWTexture2DArray<W> twos_out : register(u4);
RWTexture3D<W> three_out : register(u5);
[RootSignature(ROOTS)] [numthreads(4, 4, 1)]
void down2(uint3 p : SV_DispatchThreadID) {
    float4 v[4];
    for (uint k = 0; k < 4; ++k)
        v[k] = twos.Load(int4(2 * p.xy + uint2(k & 1, k >> 1), p.z, 0));
    const float4 low = min(min(v[0], v[1]), min(v[2], v[3])), high = max(max(v[0], v[1]), max(v[2], v[3]));
    if (all(p < size))
        twos_out[p] = op ? float4(low.x, dim ? high.y : high.x, 0, 1) : (v[0] + v[1] + v[2] + v[3]) / 4;
}
[RootSignature(ROOTS)] [numthreads(4, 4, 4)]
void down3(uint3 p : SV_DispatchThreadID) {
    float4 sum = 0;
    for (uint k = 0; k < 8; ++k)
        sum += three.Load(int4(2 * p + uint3(k & 1, k >> 1 & 1, k >> 2), 0));
    if (all(p < size))
        three_out[p] = sum / 8;
}
#endif

#ifdef DRAW
struct Point { float4 at : SV_Position; nointerpolation uint id : ID; };
[RootSignature(ROOTS)]
Point corner(uint v : SV_VertexID) { // Every shape comes from the processor, as places in clip space.
    Point p = { asfloat(wanted.Load4(at + 16 * v)), v };
    return p;
}
struct Clipped { float4 at : SV_Position; nointerpolation uint id : ID; float3 off : SV_ClipDistance; };
[RootSignature(ROOTS)]
Clipped clipped(uint v : SV_VertexID) { // Three planes: x below 8, y below 12 of 16 pixels, and one that keeps everything.
    const float4 p = asfloat(wanted.Load4(at + 16 * v));
    Clipped c = { p, v, float3(-p.x, p.y + .5, 1) };
    return c;
}
struct Taken { float4 at : SV_Position; nointerpolation uint id : ID; nointerpolation T got : GOT; };
[RootSignature(ROOTS)]
Taken taken(uint v : SV_VertexID, T got : IN) {
    Taken t = { asfloat(wanted.Load4(at + 16 * v)), v, got };
    return t;
}
[RootSignature(ROOTS)]
Taken instanced(uint v : SV_VertexID, uint i : SV_InstanceID, T got : IN) {
    Taken t = { asfloat(wanted.Load4(at + 16 * (3 * i + v))), 3 * i, got };
    return t;
}
[RootSignature(ROOTS)]
float4 fetched(Taken t) : SV_Target {
    result.Store4(to + 16 * t.id, asuint(t.got));
    return 0;
}

// The color of a pixel is a line in x and y, so that a wrong place shows.
T shade(float2 p) { return CAST(value + more * floor(p.xyxy)); }
[RootSignature(ROOTS)]
T plain(Point p) : SV_Target { return shade(p.at.xy); }
[RootSignature(ROOTS)]
T sampled(Point p, uint s : SV_SampleIndex) : SV_Target { return CAST(value + more * (floor(p.at.xyxy) + 5 * s)); }

struct Eight { T c[8] : SV_Target; };
[RootSignature(ROOTS)]
Eight eight(Point p) {
    Eight e;
    for (uint i = 0; i < 8; ++i)
        e.c[i] = shade(p.at.xy) + CAST(i / 16.);
    return e;
}
struct Mixed { float4 a : SV_Target0; uint4 b : SV_Target1; float4 c : SV_Target2; int4 d : SV_Target3;
               float4 e : SV_Target4; uint4 f : SV_Target5; float4 g : SV_Target6, h : SV_Target7; };
[RootSignature(ROOTS)]
Mixed mixed(Point p) {
    const float4 v = value + more * floor(p.at.xyxy);
    Mixed m = { v, (uint4)(16 * v), v, (int4)(16 * v), v, (uint4)(16 * v), v, v };
    return m;
}
struct Two { float4 a : SV_Target0, b : SV_Target1; };
[RootSignature(ROOTS)]
Two dual(Point p) { Two t = { value, value.yzwx }; return t; }

struct Pass { float4 a : SV_Target0, b : SV_Target1, c : SV_Target2; float z : SV_Depth; };
[RootSignature(ROOTS)]
Pass gbuffer(Clipped p) {
    if ((uint)p.at.x % 4 == 3)
        discard;
    Pass g = { value, value.yzwx, value.zwxy, 1 - p.at.z };  // Turns the order of the columns around.
    return g;
}
[RootSignature(ROOTS)]
float4 hole(Point p) : SV_Target {
    if (((uint)p.at.x ^ (uint)p.at.y) & 1)
        discard;
    return value;
}
[RootSignature(ROOTS)] // Alpha grows with x, for alpha to coverage.
float4 faded(Point p) : SV_Target { return float4(value.rgb, floor(p.at.x) / (size.x - 1)); }
RWTexture2D<uint> painted : register(u3);
[RootSignature(ROOTS)]
void paint(Point p) { InterlockedAdd(painted[(uint2)p.at.xy], 1); }

Texture2D<float4> depth_ : register(t3);
Texture2D<uint2> stencil_ : register(t8);
[RootSignature(ROOTS)] // What the pass reads: the depth behind the pixel, and the stencil in green.
float4 behind(Point p) : SV_Target {
    const int3 where = int3(p.at.xy, 0);
    return float4(depth_.Load(where).x, op ? stencil_.Load(where).y / 256. : 0, p.at.z, 1);
}
[RootSignature(ROOTS)]
float4 texel(Point p) : SV_Target { return depth_.SampleLevel(smooth, p.at.xy / size.xy, 0); }
#endif
