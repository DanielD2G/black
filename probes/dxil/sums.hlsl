ByteAddressBuffer descriptors : register(t1,space1);
cbuffer Indices : register(b14) { uint base; uint reserved; }
groupshared uint scratch[8];

#ifdef VOLUME
#define N 64
#else
#define N 32
struct Row { float col[16]; };
#endif

float total(float x, uint lane)
{
    float partial = WaveActiveSum(x);
    uint waves = N / WaveGetLaneCount();
#ifdef VOLUME
    if (WaveIsFirstLane())
        scratch[lane / WaveGetLaneCount()] = asuint(partial);
    GroupMemoryBarrierWithGroupSync();
    float sum = asfloat(scratch[0]);
    for (uint i = 1; i < waves; ++i)
        sum += asfloat(scratch[i]);
#else
    if (WaveIsFirstLane() && waves > 1)
        scratch[lane / WaveGetLaneCount()] = asuint(partial);
    GroupMemoryBarrierWithGroupSync();
    float sum = partial;
    if (waves > 1) {
        sum = 0;
        for (uint i = 0; i < waves; ++i)
            sum += asfloat(scratch[i]);
    }
#endif
    return sum;
}

[numthreads(N, 1, 1)]
void main(uint3 g : SV_GroupID, uint lane : SV_GroupThreadID)
{
    uint src = base + 16;
    uint dst = base + 36;
#ifdef VOLUME
    Texture3D<float2> tex = ResourceDescriptorHeap[descriptors.Load(src)];
    float2 data = tex.Load(int4(lane, g.y, g.z, 0));
#else
    uint dst2 = base + 44;
    uint index = g.x * N + lane;
    Buffer<float2> list = ResourceDescriptorHeap[descriptors.Load(src)];
    float2 data = list[index];
#endif
    float r = total(data.x, lane);
    float s = total(data.y, lane);
#ifdef VOLUME
    uint index = g.y + 8 * g.z;
    RWBuffer<float2> result = ResourceDescriptorHeap[descriptors.Load(dst)];
    result[index] = float2(r,s);
#else
    RWStructuredBuffer<Row> red = ResourceDescriptorHeap[descriptors.Load(dst)];
    RWStructuredBuffer<Row> green = ResourceDescriptorHeap[descriptors.Load(dst2)];
    red[0].col[g.x] = r;
    green[0].col[g.x] = s;
#endif
}
