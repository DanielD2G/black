ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

[numthreads(16, 4, 1)]
void cs_multiple(uint3 id : SV_DispatchThreadID) {
    Texture2D<float4> b = ResourceDescriptorHeap[indices.Load(offset + 12)];
    Texture2D<float4> a = ResourceDescriptorHeap[indices.Load(offset + 4)];
    SamplerState firstSampler = SamplerDescriptorHeap[indices.Load(offset + 20)];
    SamplerState secondSampler = SamplerDescriptorHeap[indices.Load(offset + 24)];
    RWTexture2D<float4> y = ResourceDescriptorHeap[indices.Load(offset + 40)];
    RWTexture2D<float4> x = ResourceDescriptorHeap[indices.Load(offset + 36)];
    float2 uv = (id.xy + 0.5) / float2(16.0, 4.0);
    x[id.xy] = QuadReadAcrossX(a.SampleLevel(firstSampler, uv, 0));
    y[id.xy] = b.SampleLevel(secondSampler, uv, 0);
}

RWByteAddressBuffer farSlot : register(u8);
RWByteAddressBuffer otherSpace : register(u1, space1);
RWByteAddressBuffer buffers[2] : register(u2);
RWByteAddressBuffer raw : register(u0);
RWTexture2D<float4> image : register(u1);

[numthreads(1, 1, 1)]
void cs_far() { farSlot.Store(0, 1); }

[numthreads(1, 1, 1)]
void cs_other_space() { otherSpace.Store(0, 1); }

[numthreads(1, 1, 1)]
void cs_array() { buffers[1].Store(0, 1); }

[numthreads(1, 1, 1)]
void cs_mixed() {
    raw.Store(0, 1);
    image[uint2(0, 0)] = 1;
}
