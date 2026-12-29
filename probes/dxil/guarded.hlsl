ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

[numthreads(8, 8, 1)]
void cs_guarded(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    uint4 v = indices.Load4(offset + 36);
    uint delta = v.x + (v.y << 1) + (v.z << 2) + (v.w << 3);
    dst[tid.xy] = src.Load(int3(tid.x + delta, tid.y - 1, 0)).bgra;
}

[numthreads(8, 8, 1)]
void cs_dynamic_loop(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float4 sum = 0;
    [loop] for (uint i = 0; i < tid.x; ++i)
        sum += src.Load(int3(tid.x + i, tid.y, 0));
    dst[tid.xy] = sum;
}

[numthreads(8, 8, 1)]
void cs_other_mip(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] = src.Load(int3(tid.xy, 1));
}

[numthreads(8, 8, 1)]
void cs_conditional(uint3 tid : SV_DispatchThreadID) {
    uint4 sizes = indices.Load4(offset + 36);
    uint mode = indices.Load(offset);
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    uint w, h;
    dst.GetDimensions(w, h);
    if (tid.x >= w + sizes.x + sizes.z || tid.y >= h + sizes.y + sizes.w)
        return;
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState state = SamplerDescriptorHeap[indices.Load(offset + 20)];
    float2 uv = (float2(tid.xy) + float2(1.5, 0.5)) / float2(w, h);
    float4 color = src.SampleLevel(state, uv, 0);
    dst[tid.xy] = mode == 2 ? color : color.bgra;
}
