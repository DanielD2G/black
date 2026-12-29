RWTexture2DArray<float4> plane : register(u0);

void store_tile(uint3 group, uint3 local, float4 base, float4 corner) {
    uint3 p = uint3(group.xy * 16 + local.xy, local.z);
    plane[p] = base;
    plane[p + uint3(8, 0, 0)] = base;
    plane[p + uint3(0, 8, 0)] = base;
    plane[p + uint3(8, 8, 0)] = corner;
}

[numthreads(8, 8, 2)]
void cs_zero(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID) {
    store_tile(group, local, 0, 0);
}

[numthreads(8, 8, 2)]
void cs_solid(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID) {
    float4 blue = float4(0, 0, 1, 1);
    store_tile(group, local, blue, blue);
}

[numthreads(8, 8, 2)]
void cs_mixed(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID) {
    store_tile(group, local, float4(0, 0, 1, 1), float4(0, 1, 0, 1));
}
