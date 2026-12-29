ByteAddressBuffer map : register(t1,space1);
cbuffer Table : register(b14) { uint base; uint pad; }
groupshared uint votes[8];
[numthreads(8,8,1)]
void main(uint3 tid: SV_GroupThreadID, uint lane: SV_GroupIndex, uint3 group: SV_GroupID) {
    uint2 origin = map.Load2(base);
    uint live = base + 12;
    uint empty = base + 20;
    uint2 tile = origin + group.xy;
    float2 p = (float2(tile * 8 + tid.xy) + 0.5) * 0.03125 - 1.0;
    uint4 ballot = WaveActiveBallot(dot(p,p) <= 1.0);
    uint width = WaveGetLaneCount();
    uint count = 64 / width;
    uint64_t bits = uint64_t(ballot.y) << 32 | ballot.x;
    if (WaveIsFirstLane())
        votes[lane/width] = ballot.x;
    GroupMemoryBarrierWithGroupSync();
    if (count > 1) {
        bits = 0;
        for (uint i = 0; i < count; i++)
            bits |= uint64_t(votes[i]) << (width * i);
    }
    if (!lane) {
        bool hit = bits != 0;
        uint packed = (tile.x & 65535) | (tile.y << 16);
        if (hit) {
            AppendStructuredBuffer<uint> a = ResourceDescriptorHeap[map.Load(live)];
            a.Append(packed);
        } else {
            AppendStructuredBuffer<uint> b = ResourceDescriptorHeap[map.Load(empty)];
            b.Append(packed);
        }
    }
}
