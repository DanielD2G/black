ByteAddressBuffer grid : register(t1, space1);
cbuffer State : register(b14) { uint start; }

#ifdef BAD_DEPTH
[numthreads(8, 4, 2)]
#else
[numthreads(8, 4, 1)]
#endif
void cs_linear(uint3 pixel : SV_DispatchThreadID) {
    uint2 size = grid.Load2(start + 16);
    float2 step = grid.Load<float2>(start + 24);
#ifdef BAD_BOUND
    if (pixel.x <= size.x && pixel.y < size.y) {
#else
    if (pixel.x < size.x && pixel.y < size.y) {
#endif
        Texture2D<float> input = ResourceDescriptorHeap[grid.Load(start)];
        SamplerState filter = SamplerDescriptorHeap[grid.Load(start + 4)];
#ifdef BAD_WIDTH
        RWBuffer<float2> result = ResourceDescriptorHeap[grid.Load(start + 8)];
#else
        RWBuffer<float> result = ResourceDescriptorHeap[grid.Load(start + 8)];
#endif
#ifdef BAD_PITCH
        uint index = pixel.y * size.y + pixel.x;
#else
        uint index = pixel.y * size.x + pixel.x;
#endif
        result[index] = input.SampleLevel(filter, (pixel.xy + 0.5) * step, 0) * -2.0 + 1.0;
#ifdef BAD_SECOND
        result[index + 1] = 0;
#endif
    }
}
