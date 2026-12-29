ByteAddressBuffer descriptors : register(t1, space1);
cbuffer Params : register(b14) { uint offset; };

[numthreads(8,8,1)]
void cs_grid(uint3 tid : SV_DispatchThreadID) {
    uint base = offset;
    Texture2D<float> mask = ResourceDescriptorHeap[descriptors.Load(base)];
    float4 transform = descriptors.Load<float4>(base + 16);
    uint2 coord = tid.xy;
    coord.x += QuadReadAcrossDiagonal(tid.y & 1) & (tid.y & 1);
    uint dstOffset = base + 8;
#ifdef GRID_ALIAS
    uint srcOffset = base;
#else
    uint srcOffset = base + 4;
#endif
    uint stateOffset = base + 12;
    RWTexture2D<float4> dst = ResourceDescriptorHeap[descriptors.Load(dstOffset)];
    if (mask.Load(int3(coord, 0)) == 0) {
        dst[coord] = float4(1, 0, 1, 0);
    } else {
        float2 uv = (float2(coord) + 0.5) * transform.xy + transform.zw;
        float4 total = 0;
#ifdef GRID_EXTENT
        const int limit = 3;
#else
        const int limit = 1;
#endif
#ifdef GRID_STEP
        const int step = 1;
#else
        const int step = 2;
#endif
        for (int x = -1; x <= limit; x += 2) {
            for (int y = -1; y <= 1; y += step) {
                Texture2D<float4> src = ResourceDescriptorHeap[descriptors.Load(srcOffset)];
                SamplerState state = SamplerDescriptorHeap[descriptors.Load(stateOffset)];
                int2 delta = int2(x, y);
#ifdef GRID_DYNAMIC
                delta.x += tid.x & 1;
#endif
                float4 taps = src.GatherRed(state, uv, delta);
                total += taps + taps.yzwx + 2.0 * taps.zwxy + 4.0 * taps.wxyz;
            }
        }
        dst[coord] = total / 32.0;
    }
}
