struct Item {
    float3 color;
    uint tag;
    uint4 padding[5];
};
RWByteAddressBuffer stats : register(u0);
RWByteAddressBuffer data : register(u1);
RWStructuredBuffer<Item> table : register(u2);
AppendStructuredBuffer<uint2> events : register(u3);

[numthreads(64,1,1)]
void cs_ssbo(uint3 tid : SV_DispatchThreadID) {
    uint i = tid.x;
    uint seed = stats.Load(16) + stats.Load(24) + uint(stats.Load<float>(12));
    uint ticket;
    stats.InterlockedAdd(0, 1, ticket);
    stats.InterlockedMin(4, seed + i);
    stats.InterlockedMax(8, 0x81000000u | i);
    stats.InterlockedAdd(20, 1);
    data.Store4(i * 16, uint4(i, ticket, seed, seed ^ i));
    table[i].color = float3(float(i) + 0.25f, -float(i), 2.0f);
    table[i].tag = seed ^ i;
    table[0x80000000u + i].tag = 7;
    data.Store4(4096 + i * 16, uint4(23, 24, 25, 26));
    events.Append(uint2(i, ticket));
}

[numthreads(64,1,1)]
void cs_ssbo_bad(uint3 tid : SV_DispatchThreadID) {
    stats.InterlockedAnd(0, tid.x);
}

cbuffer Bounds : register(b1) { uint limit; };
cbuffer Filter : register(b2) { uint skipMask; };
cbuffer Selection : register(b8) { uint selectionMask; };

[numthreads(64,1,1)]
void cs_maximal(uint3 tid : SV_DispatchThreadID) {
    uint i = tid.x;
    uint seed = stats.Load(16);
    if (i < limit && (i & skipMask) != 0) {
        bool keep = (i & selectionMask) != 1;
        uint prefix = WavePrefixCountBits(keep);
        uint count = WaveActiveCountBits(keep);
        uint offset = 0;
        if (WaveIsFirstLane() && count != 0)
            stats.InterlockedAdd(0, count, offset);
        uint base = WaveReadLaneFirst(offset);
        uint first = WaveReadLaneFirst(i);
        if (keep) {
            uint ticket = base + prefix;
            float low = WaveActiveMin(float(i));
            float high = WaveActiveMax(float(i));
            if (WaveIsFirstLane()) {
                stats.InterlockedMin(4, uint(low));
                stats.InterlockedMax(8, uint(high));
            }
            data.Store4(i * 16, uint4(ticket, first, WaveGetLaneIndex(), seed ^ i));
            table[i].tag = ticket;
            events.Append(uint2(i, ticket));
        }
    }
}
