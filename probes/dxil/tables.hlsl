cbuffer Cell : register(b7) { uint4 cell; uint4 pick; };
cbuffer Frame : register(b0) { uint4 delta; };
Texture2D<float4> low : register(t54), high : register(t77);
SamplerState nearest : register(s0);
Texture2D<float4> bank1[32768] : register(t0, space1), bank4[32768] : register(t0, space4);

float4 cell_vs(uint id : SV_VertexID) : SV_Position {
    uint2 p = cell.xy + uint2(id & 1, id >> 1);
    return float4(p.x / 32.0 - 1, 1 - p.y / 16.0, 0, 1);
}

uint4 whole(Texture2D<float4> t) { return uint4(round(t.Load(int3(0, 0, 0)) * 255)); }

float4 plain_ps() : SV_Target {
    uint4 sampled = uint4(round(high.SampleLevel(nearest, 0.5, 0) * 255));
    return ((whole(low) + sampled + cell + delta) & 255) / 255.0;
}

float4 array_ps() : SV_Target {
    return ((whole(bank1[NonUniformResourceIndex(pick.x)]) + whole(bank4[pick.y]) + delta) & 255) / 255.0;
}

cbuffer More1 : register(b1) { uint4 c1; };
cbuffer More2 : register(b2) { uint4 c2; };
cbuffer More3 : register(b3) { uint4 c3; };
cbuffer More4 : register(b4) { uint4 c4; };
cbuffer More5 : register(b5) { uint4 c5; };
cbuffer More6 : register(b6) { uint4 c6; };
cbuffer More8 : register(b8) { uint4 c8; };
cbuffer More9 : register(b9) { uint4 c9; };
cbuffer More10 : register(b10) { uint4 c10; };
cbuffer More11 : register(b11) { uint4 c11; };
cbuffer More12 : register(b12) { uint4 c12; };
cbuffer More13 : register(b13) { uint4 c13; };

uint4 many() { return delta + c1 + c2 + c3 + c4 + c5 + c6 + c8 + c9 + c10 + c11 + c12 + c13; }

float4 many_vs(uint id : SV_VertexID) : SV_Position {
    return cell_vs(id) + float4((float2(many().xy) - float2(143,156)) / 32, 0, 0);
}

float4 many_ps() : SV_Target { return ((many() + cell) & 255) / 255.0; }

ByteAddressBuffer raw[] : register(t0, space100);
RWByteAddressBuffer output : register(u0);
[numthreads(1, 1, 1)]
void raw_cs() { output.Store(cell.z * 4, raw[cell.z].Load(4)); }
