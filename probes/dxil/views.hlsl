ByteAddressBuffer indices : register(t1, space1);
cbuffer Parameters : register(b14) { uint offset; };

[numthreads(8, 8, 1)]
void cs_views_uint(uint3 id : SV_DispatchThreadID) {
    Texture2D<uint2> tags = ResourceDescriptorHeap[indices.Load(offset + 12)];
    Texture2D<float> source = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float2> pair = ResourceDescriptorHeap[indices.Load(offset + 36)];
    RWTexture2D<float> scalar = ResourceDescriptorHeap[indices.Load(offset + 40)];
    uint tag = tags.Load(int3(id.xy, 0)).y;
    float f = source.Load(int3(id.xy, 0));
    pair[id.xy] = float2(tag, f);
    scalar[id.xy] = QuadReadAcrossY(f);
}

[numthreads(8, 8, 1)]
void cs_views_volume(uint3 id : SV_DispatchThreadID) {
    Texture2D<float> source = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float> scalar = ResourceDescriptorHeap[indices.Load(offset + 36)];
    RWTexture3D<float2> volume = ResourceDescriptorHeap[indices.Load(offset + 40)];
    float sample = source.Load(int3(id.xy, 0));
    scalar[id.xy] = sample;
    volume[id.xyz] = float2(sample, WaveActiveSum(sample));
}

[numthreads(8, 8, 1)]
void cs_views_alias(uint3 id : SV_DispatchThreadID) {
    Texture2D<uint2> tags = ResourceDescriptorHeap[indices.Load(offset + 4)];
    Texture2D<float> source = ResourceDescriptorHeap[indices.Load(offset + 4)];
    RWTexture2D<float> scalar = ResourceDescriptorHeap[indices.Load(offset + 36)];
    scalar[id.xy] = WaveActiveSum(tags.Load(int3(id.xy, 0)).y + source.Load(int3(id.xy, 0)));
}

[numthreads(8, 8, 1)]
void cs_views_nonuniform(uint3 id : SV_DispatchThreadID) {
    Texture2D<uint2> tags = ResourceDescriptorHeap[NonUniformResourceIndex(indices.Load(offset + id.x * 4))];
    RWTexture2D<float> scalar = ResourceDescriptorHeap[indices.Load(offset + 36)];
    scalar[id.xy] = WaveActiveSum(float(tags.Load(int3(id.xy, 0)).y));
}
