struct Source {
    uint4 reserved[11];
    float3 color;
    uint mask;
    uint stamp;
};

struct Record {
    float3 color;
    uint tag;
    uint4 reserved[6];
    uint stamp;
};

struct Tile {
    uint4 reserved[4];
    uint4 data;
};

StructuredBuffer<Source> source : register(t0);
StructuredBuffer<Record> records : register(t1);
StructuredBuffer<Tile> tiles : register(t2);
StructuredBuffer<uint> labels : register(t3);
ByteAddressBuffer indices : register(t1, space1);
RWStructuredBuffer<Record> colors : register(u0);
RWStructuredBuffer<Tile> results : register(u1);
cbuffer Config : register(b14) { uint4 config; }
cbuffer Keys : register(b0) { uint4 keys; }

[numthreads(32, 1, 1)]
void cs_views(uint3 tid : SV_DispatchThreadID) {
    uint i = tid.x;
    uint j = indices.Load(i * 4);
    colors[i].color = source[j].color;
    colors[i].tag = records[j].tag ^ source[j].mask ^ config.x;
    colors[i].stamp = records[i].stamp + source[j].stamp + config.y;
    results[i].data = (tiles[j].data ^ keys) + uint4(labels[i], labels[j], config.z, config.w);
}
