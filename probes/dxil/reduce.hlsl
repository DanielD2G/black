ByteAddressBuffer data : register(t1, space1);
cbuffer Params : register(b14) { uint base; };

[numthreads(8,8,1)]
void cs_reduce(uint3 t : SV_DispatchThreadID) {
    uint2 dst = t.xy >> 1;
    Texture2D<float> mask = ResourceDescriptorHeap[data.Load(base)];
    float2 scale = data.Load<float2>(base + 16);
    float4 fallback = data.Load<float4>(base + 32);
    uint slot = base + 4, samplerSlot = base + 8;
    RWTexture2D<float4> a = ResourceDescriptorHeap[data.Load(base + 48)];
    RWTexture2D<float4> b = ResourceDescriptorHeap[data.Load(base + 52)];
#ifdef BAD_MASK
    if (mask.Load(int3(t.xy, 0)) == 0) {
#else
    if (mask.Load(int3(dst, 0)) == 0) {
#endif
        a[dst] = fallback;
        b[dst] = fallback.wzyx;
    } else {
        float2 uv = (float2(t.xy) + 0.5) * scale;
        float4 sum = 0;
        for (int x = -1; x <= 1; x += 2) {
            for (int y = -1; y <= 1; y += 2) {
                SamplerState s = SamplerDescriptorHeap[data.Load(samplerSlot)];
                Texture2D<float> src = ResourceDescriptorHeap[data.Load(slot)];
                float4 taps = src.GatherRed(s, uv, int2(x, y));
                sum += taps + taps.yzwx + 2 * taps.zwxy + 4 * taps.wxyz;
            }
        }
        float4 value = sum / 32;
        value += QuadReadAcrossX(value);
#ifdef BAD_AXIS
        value += QuadReadAcrossX(value);
#else
        value += QuadReadAcrossY(value);
#endif
        a[dst] = value;
#ifdef BAD_DEST
        b[t.xy] = value.wzyx;
#else
        b[dst] = value.wzyx;
#endif
    }
}
