ByteAddressBuffer table : register(t1, space1);
cbuffer Control : register(b14) { uint addr; };

[numthreads(8, 8, 1)]
void cs_window(uint3 id : SV_DispatchThreadID) {
    ByteAddressBuffer inputs = table;
    uint base = addr;
    uint outputOffset = base + 4;
    float2 step = inputs.Load<float2>(base + 8);
    float2 start = saturate(step * float2(id.xy));
    float2 end = saturate(step * (float2(id.xy) + 1));
    float2 size = inputs.Load<float2>(base + 16);
    int2 lo = int2(floor(size * start));
#ifdef BAD_LIMIT
    int2 hi = int2(floor(size * end));
#else
    int2 hi = int2(ceil(size * end));
#endif
    float peak = 0;
    for (int x = lo.x; x <= hi.x; ++x) {
#ifdef BAD_STRIDE
        for (int y = lo.y; y <= hi.y; y += 2) {
#else
        for (int y = lo.y; y <= hi.y; ++y) {
#endif
            Texture2D<float> source = ResourceDescriptorHeap[inputs.Load(base)];
#ifdef BAD_COORDS
            peak = max(source.Load(int3(y, x, 0)), peak);
#else
            peak = max(source.Load(int3(x, y, 0)), peak);
#endif
        }
    }
    RWTexture2D<float> dest = ResourceDescriptorHeap[inputs.Load(outputOffset)];
    dest[id.xy] = peak;
}
