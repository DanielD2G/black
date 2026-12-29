ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

[numthreads(8, 8, 1)]
void cs_typed(uint3 tid : SV_DispatchThreadID) {
    uint2 border = indices.Load2(offset + 36);
    if (any(tid.xy < border) || any(tid.xy >= uint2(62, 30))) {
        RWTexture2D<float2> blank = ResourceDescriptorHeap[indices.Load(offset + 36)];
        blank[tid.xy] = 0;
        return;
    }
    RWTexture2D<float2> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    uint x = tid.x < 60 ? tid.x : 0xffffffff;
    float2 prev = dst[uint2(x,tid.y)];
    if (prev.x >= 2 && isfinite(prev.y))
        return;
    Texture2D<float> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    float value = src.Load(int3(tid.xy, 0));
    dst[tid.xy] = prev + float2(value + 1, 1);
}

[numthreads(8, 8, 1)]
void cs_typed_wide(uint3 tid : SV_DispatchThreadID) {
    uint2 data = indices.Load2(offset + 36);
    RWTexture2D<float4> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    Texture2D<float4> src = ResourceDescriptorHeap[indices.Load(offset + 4)];
    dst[tid.xy] += src.Load(int3(tid.xy, 0)) + float4(data, 0, 0);
}

[numthreads(8, 8, 1)]
void cs_typed_conflict(uint3 tid : SV_DispatchThreadID) {
    uint2 data = indices.Load2(offset + 36);
    RWTexture2D<float2> dst = ResourceDescriptorHeap[indices.Load(offset + 36)];
    Texture2D<float> src = ResourceDescriptorHeap[indices.Load(offset + 36)];
    dst[tid.xy] += src.Load(int3(tid.xy, 0)) + float2(data);
}
