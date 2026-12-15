#if __SHADER_TARGET_MINOR >= 6
ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

[numthreads(8, 8, 1)]
void cs_main(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] = src.Load(int3(tid.xy, 0)).bgra;
}

[numthreads(8, 8, 1)]
void cs_scalar(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] = src.Load(int3(tid.xy, 0)).r * 4.0 - 2.0;
}

[numthreads(8, 8, 1)]
void cs_sample(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float2 uv = (float2(tid.xy) + float2(1.5, 0.5)) / float2(64, 32);
    dst[tid.xy] = src.SampleLevel(state, uv, 0).bgra;
}

[numthreads(8, 8, 1)]
void cs_late(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    [branch] if (tid.x < 32) {
        dst[tid.xy] = src.Load(int3(tid.xy, 0));
    } else {
        float2 uv = (float2(tid.xy) + float2(1.5, 0.5)) / float2(64, 32);
        dst[tid.xy] = src.SampleLevel(state, uv, 0).bgra;
    }
}

[numthreads(8, 8, 1)]
void cs_branch(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float2 uv = (float2(tid.xy) + float2(1.5, 0.5)) / float2(64, 32);
    [branch] if (tid.x < 32) {
        float4 a = src.Load(int3(tid.xy, 0));
        a.g = src.SampleLevel(state, uv.yx + float2(0.5 / 64, 0), 0).r;
        dst[tid.xy] = a;
    } else {
        dst[tid.xy] = src.SampleLevel(state, uv, 0).bgra;
    }
}

[numthreads(8, 4, 2)]
void cs_group(uint3 group : SV_GroupID, uint3 lane : SV_GroupThreadID,
              uint index : SV_GroupIndex, uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    uint2 outXY = uint2(tid.x, group.y * 8 + lane.z * 4 + lane.y);
    uint2 inXY = uint2(group.x * 8 + (index >> 3), group.y * 8 + lane.x);
    dst[outXY] = src.Load(int3(inXY, 0)).bgra;
}

[numthreads(8, 8, 1)]
void cs_extent(uint3 tid : SV_DispatchThreadID) {
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float w, h;
    dst.GetDimensions(w, h);
    if (tid.x >= uint(w) || tid.y >= uint(h)) return;
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    float2 uv = (float2(tid.xy) + float2(1.5, 0.5)) / float2(w, h);
    dst[tid.xy] = src.SampleLevel(state, uv, 0).bgra;
}

[numthreads(8, 8, 1)]
void cs_skip(uint3 tid : SV_DispatchThreadID) {
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    uint w, h;
    dst.GetDimensions(w, h);
    if (tid.x + 8 >= w || tid.y >= h) return;
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    dst[tid.xy] = src.Load(int3(tid.xy, 0));
}

[numthreads(8, 8, 1)]
void cs_pair(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float2> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] = src.Load(int3(tid.xy, 0)).rg * float2(4.0, -8.0) + float2(-2.0, 3.0);
}
#endif

Texture2D<float4> source : register(t0);
RWTexture2D<float4> result : register(u0);

[numthreads(8, 8, 1)]
void cs_static(uint3 tid : SV_DispatchThreadID) {
    result[tid.xy] = source.Load(int3(tid.xy, 0)).bgra;
}

Texture2D<float4> other : register(t0, space2);
RWTexture2D<float> scalar : register(u3, space3);
cbuffer Scale : register(b0, space1) { float scale; };

[numthreads(8, 8, 1)]
void cs_space(uint3 tid : SV_DispatchThreadID) {
    scalar[tid.xy] = other.Load(int3(tid.xy, 0)).r * scale - 2.0;
}

[numthreads(64, 1, 1)]
void cs_empty() {}
