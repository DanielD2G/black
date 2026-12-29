struct Record {
    uint4 values;
    uint4 pad[4];
    uint reserved;
    uint count;
    uint low;
    uint high;
};
RWStructuredBuffer<Record> records : register(u2);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint i = id.x;
    if (i < 190) {
        uint ticket = 0;
#ifdef WAVE
        uint total = WaveActiveCountBits(true);
        uint rank = WavePrefixCountBits(true);
        if (WaveIsFirstLane())
            InterlockedAdd(records[0].count, total, ticket);
        ticket = WaveReadLaneFirst(ticket) + rank;
#else
        InterlockedAdd(records[0].count, 1u, ticket);
#endif
        InterlockedMin(records[0].low, 123u + i);
        InterlockedMax(records[0].high, 0xf0000000u | i);
        records[i].values.x = ticket;
    }
    InterlockedAdd(records[0x80000000u + i].count, 1u);
}
