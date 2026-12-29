struct Vertex { float4 position : SV_Position; };

[maxvertexcount(3)]
void geometry(triangle Vertex v[3], inout TriangleStream<Vertex> stream) {
    for (uint i = 0; i < 3; ++i)
        stream.Append(v[i]);
    stream.RestartStrip();
}

Texture2D<float4> textures[3] : register(t2);
SamplerState filtering : register(s1);
cbuffer Params : register(b4) { uint index; }
StructuredBuffer<uint> offsets : register(t2, space1);
AppendStructuredBuffer<float4> output : register(u0);
RWStructuredBuffer<uint> overflow : register(u8);

[numthreads(1, 1, 1)]
void compute(uint id : SV_DispatchThreadID) {
    uint slot = offsets[id];
    overflow[id] = slot;
    output.Append(textures[index].SampleLevel(filtering, float2(slot, id), 0));
}

RWTexture2D<float3> color : register(u1);
RWTexture2D<float> mask : register(u2);

[numthreads(1, 1, 1)]
void rgb(uint3 tid : SV_DispatchThreadID) {
    color[tid.xy] = float3(tid);
}

[numthreads(1, 1, 1)]
void mixed(uint3 tid : SV_DispatchThreadID) {
    color[tid.xy] = float3(tid);
    mask[tid.xy] = tid.x;
}

groupshared uint bits[8];

[numthreads(8, 1, 1)]
void buffers(uint lane : SV_GroupIndex) {
    Buffer<int> input = ResourceDescriptorHeap[offsets[0]];
    StructuredBuffer<uint> data = ResourceDescriptorHeap[offsets[1]];
    uint length, stride, count;
    data.GetDimensions(length, stride);
    input.GetDimensions(count);
    bits[lane] = asuint(float(length + lane) * 0.5);
    GroupMemoryBarrierWithGroupSync();
    if (lane < count)
        overflow[lane] = input[lane] + bits[lane ^ 1];
}
