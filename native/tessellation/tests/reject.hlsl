struct Control {
    float4 position : SV_Position;
};

struct Factors {
    float edge[3] : SV_TessFactor;
    float inside : SV_InsideTessFactor;
};

#if defined(CBV)
cbuffer Params : register(b0) { float4 offset; }
#elif defined(SRV)
Texture2D<float4> tex : register(t0);
SamplerState samp : register(s0);
#elif defined(UAV)
RWStructuredBuffer<float4> result : register(u0);
#endif

#if defined(CLIP)
struct Output {
    float4 position : SV_Position;
    float distance : SV_ClipDistance;
};

[domain("tri")]
Output domain(Factors f, float3 uvw : SV_DomainLocation, const OutputPatch<Control, 3> patch) {
    Output o;
    o.position = patch[0].position;
    o.distance = uvw.x;
    return o;
}
#else
#if defined(ROOT)
[RootSignature("CBV(b0)")]
#endif
[domain("tri")]
float4 domain(Factors f, float3 uvw : SV_DomainLocation, const OutputPatch<Control, 3> patch) : SV_Position {
    float4 p = patch[0].position;
#if defined(CBV)
    p += offset;
#elif defined(SRV)
    p += tex.SampleLevel(samp, uvw.xy, 0);
#elif defined(UAV)
    result[0] = p;
#elif defined(WAVE)
    p.x += WaveActiveSum(p.y);
#endif
    return p;
}

#endif

float4 vertex(float4 p : POSITION) : SV_Position {
    return p;
}
