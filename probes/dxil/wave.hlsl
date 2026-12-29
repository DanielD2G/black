Texture2D<float4> texture0 : register(t0);
RWTexture2D<float4> output0 : register(u0);
ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

float4 exchange(float4 color) {
    uint i = WaveGetLaneIndex();
    uint n = WaveGetLaneCount();
    uint4 mask = WaveActiveBallot(true);
    uint target = (i ^ 1) & 31;
    uint other = (mask.x & (1u << target)) != 0 ? target : i;
    uint a = WaveReadLaneAt(i, other);
    float b = WaveReadLaneAt(float(i), other);
    uint fail = uint(a != other) | uint(b != float(other));
    fail |= uint(WaveReadLaneFirst(i) != WaveActiveMin(i));
    fail |= uint(WaveIsFirstLane() != (WavePrefixCountBits(true) == 0));
    fail |= uint(WaveActiveCountBits(true) != WaveActiveSum(1u));
    fail |= uint(WavePrefixCountBits(true) != WavePrefixSum(1u));
    float lane = float(i);
    fail |= uint(WaveActiveMin(lane) != float(WaveActiveMin(i)));
    fail |= uint(WaveActiveMax(-lane) != -float(WaveActiveMin(i)));
    float weight = float((i & 1) + 1);
    fail |= uint(WaveActiveSum(weight) != float(WaveActiveSum((i & 1) + 1)));
    fail |= uint(WavePrefixSum(weight) != float(WavePrefixSum((i & 1) + 1)));
    float sign = (i & 1) != 0 ? -1.0f : 1.0f;
    fail |= uint(WaveActiveProduct(sign) != ((WaveActiveCountBits((i & 1) != 0) & 1) != 0 ? -1.0f : 1.0f));
    fail |= uint(WavePrefixProduct(sign) != ((WavePrefixCountBits((i & 1) != 0) & 1) != 0 ? -1.0f : 1.0f));
    fail |= uint(!WaveActiveAllTrue(i < n)) | uint(!WaveActiveAnyTrue(WaveIsFirstLane()));
    return fail != 0 ? color : color.bgra;
}

[numthreads(8, 8, 1)]
void cs_wave(uint3 tid : SV_DispatchThreadID) {
    output0[tid.xy] = exchange(texture0.Load(int3(tid.xy, 0)));
}

[numthreads(8, 8, 1)]
void cs_wave_heap(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] = exchange(src.Load(int3(tid.xy, 0)));
}

[numthreads(8, 8, 1)]
void cs_wave_late(uint3 tid : SV_DispatchThreadID) {
    if (tid.x & 1)
        output0[tid.xy] = WaveReadLaneFirst(texture0.Load(int3(tid.xy, 0)));
}

[WaveSize(32)]
[numthreads(8, 8, 1)]
void cs_wave_width(uint3 tid : SV_DispatchThreadID) {
    output0[tid.xy] = WaveReadLaneFirst(texture0.Load(int3(tid.xy, 0)));
}

[numthreads(8, 8, 1)]
void cs_wave_quad(uint3 tid : SV_DispatchThreadID) {
    output0[tid.xy] = QuadReadAcrossX(texture0.Load(int3(tid.xy, 0)));
}
