ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

void exchange(uint2 pos) {
    uint2 bias = indices.Load2(offset + 84);
    uint peer = QuadReadAcrossDiagonal(pos.y * 64 + pos.x);
    Texture2D<float4> first = ResourceDescriptorHeap[indices.Load(offset + 4)];
    Texture2D<float> second = ResourceDescriptorHeap[indices.Load(offset + 52)];
    Texture2D<float4> third = ResourceDescriptorHeap[indices.Load(offset + 68)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float x = first.Load(int3(pos, 0)).r;
    float y = second.Load(int3(pos.y, pos.x >> 1, 0));
    float z = third.SampleLevel(state, (float2(pos) + 0.5) / float2(64, 32), 0).b;
    dst[pos] = float4(QuadReadAcrossX(x), QuadReadAcrossY(y), QuadReadAcrossDiagonal(z),
                      float((peer + bias.x + bias.y) & 255) / 255.0);
}

[numthreads(8,8,1)]
void cs_quad(uint3 tid : SV_DispatchThreadID) { exchange(tid.xy); }
[numthreads(6,4,1)]
void cs_rectangle(uint3 tid : SV_DispatchThreadID) { exchange(tid.xy); }
[numthreads(8,1,1)]
void cs_linear(uint3 tid : SV_DispatchThreadID) { exchange(tid.xy); }

[numthreads(8,8,1)]
void cs_divergent(uint3 tid : SV_DispatchThreadID) {
    if (tid.x & 1) exchange(tid.xy);
}

[numthreads(8,8,1)]
void cs_mixed(uint3 tid : SV_DispatchThreadID) {
    exchange(tid.xy + WaveGetLaneIndex());
}

groupshared uint extra[4096];
[numthreads(8,8,1)]
void cs_excess(uint3 tid : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    extra[lane] = tid.x;
    GroupMemoryBarrierWithGroupSync();
    exchange(uint2(extra[lane ^ 1], tid.y));
}
