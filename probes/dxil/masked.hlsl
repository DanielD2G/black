ByteAddressBuffer table : register(t1, space1);
cbuffer Info : register(b14) { uint offset; };

[numthreads(8,8,1)]
void cs_masked(uint3 tid : SV_DispatchThreadID) {
    Texture2D<float> mask = ResourceDescriptorHeap[table.Load(offset)];
    SamplerState state = SamplerDescriptorHeap[table.Load(offset + 12)];
    float4 scale = table.Load<float4>(offset + 16);
    float2 uv = float2((tid.xy & ~1u) + 1) * scale.xy + scale.zw;
#ifdef GATHER_OFFSET
    float4 taps = mask.GatherRed(state, uv, int2(1, 0));
#else
    float4 taps = mask.GatherRed(state, uv);
#endif
    float score = dot(taps, 1.0.xxxx);
    score += QuadReadAcrossX(score);
#ifdef INCOMPLETE
    score += QuadReadAcrossY(taps.x);
#else
    score += QuadReadAcrossY(score);
#endif
#ifdef EXIT_PHI
    float4 other = 0;
#endif
    if (score > 0.0) {
        Texture2D<float4> src = ResourceDescriptorHeap[table.Load(offset + 4)];
        uint w,h;
        src.GetDimensions(w,h);
        float4 pixel = src.Load(int3(uint2(w,h) - tid.xy - 1, 0));
        float red = QuadReadAcrossX(pixel.r);
#ifdef LATE
        float green = QuadReadAcrossY(pixel.g + red);
#else
        float green = QuadReadAcrossY(pixel.g);
#endif
        float blue = QuadReadAcrossDiagonal(pixel.b);
#ifdef EXIT_PHI
        other = float4(red,green,blue,taps.x);
#else
        RWTexture2D<float4> dst = ResourceDescriptorHeap[table.Load(offset + 8)];
        dst[tid.xy] = float4(red,green,blue,taps.x);
#endif
    }
#ifdef EXIT_PHI
    RWTexture2D<float4> outImage = ResourceDescriptorHeap[table.Load(offset + 8)];
    outImage[tid.xy] = other;
#endif
}
