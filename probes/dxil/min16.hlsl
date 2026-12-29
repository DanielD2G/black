// min16float may have more precision than 16 bits, also in a picture that the
// shader reads, and between stages. For probes/half12.c.
RWByteAddressBuffer result : register(u0);
RWTexture2D<min16float> single_picture : register(u7);
cbuffer Root : register(b1) { uint base; };

[numthreads(8, 8, 1)]
void minimum(uint2 id : SV_DispatchThreadID) {
    const min16float a = single_picture[id];
    const min16uint i = min16uint(8 * id.y + id.x);
    result.Store2(base + 8 * uint(i), uint2(asuint(float(a * a + min16float(0.5))), i * min16uint(3)));
}

struct Between {
    float4 at : SV_Position;
    min16float2 a : A;
    float2 wide_a : B;
    nointerpolation min16int2 i : C;
    nointerpolation min16uint u : D;
};

Between leastcorner(min16float2 at : POSITION, min16uint2 u : U, min16int2 s : S) {
    Between v;
    v.at = float4(at, 0.5, 1);
    v.a = at * 3 + min16float(0.25);
    v.wide_a = at * 3 + 0.25;
    v.i = s;
    v.u = u.y;
    return v;
}

struct Pixel {
    min16float4 color : SV_Target0;
    float4 whole : SV_Target1;
};

Pixel least(Between v) {
    const float bad = any(abs(v.a - v.wide_a) > 0.01);
    Pixel p;
    p.color = min16float4(bad, 0.1, -2.5, f16tof32(3));
    p.whole = float4(v.i, v.u, bad);
    return p;
}
