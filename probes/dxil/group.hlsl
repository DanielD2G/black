groupshared uint shared_words[96];
groupshared float shared_values[64];
groupshared uint first;
RWByteAddressBuffer output : register(u1);

[numthreads(64,1,1)]
void cs_group(uint3 tid : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    if (lane == 0) first = tid.x + 10;
    shared_words[lane] = tid.x + 1;
    GroupMemoryBarrier();
    shared_values[lane] = float(tid.x) + 0.25;
    GroupMemoryBarrierWithGroupSync();
    uint v = shared_words[lane ^ 63];
    float f = shared_values[lane ^ 32];
    GroupMemoryBarrierWithGroupSync();
    shared_words[lane + 96] = 0xabcdef;
    GroupMemoryBarrierWithGroupSync();
    uint zero = shared_words[64 + (lane & 31)] + shared_words[lane + 96];
    output.Store4(tid.x * 16, uint4(v, asuint(f), first + shared_words[0], zero));
}

[numthreads(64,1,1)]
void cs_divergent(uint lane : SV_GroupIndex) {
    shared_words[lane] = lane;
    if (lane < 32) {
        GroupMemoryBarrierWithGroupSync();
        output.Store(4 * lane, shared_words[lane ^ 1]);
    }
}

[numthreads(64,1,1)]
void cs_device(uint lane : SV_GroupIndex) {
    shared_words[lane] = lane;
    DeviceMemoryBarrierWithGroupSync();
    output.Store(4 * lane, shared_words[lane ^ 1]);
}

groupshared uint large[4097];
[numthreads(64,1,1)]
void cs_large(uint lane : SV_GroupIndex) {
    large[lane] = lane;
    GroupMemoryBarrierWithGroupSync();
    output.Store(4 * lane, large[lane ^ 1]);
}
