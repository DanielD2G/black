// Same vertex layout, point sample and color computation as the DXBC readback.
struct Interpolated {
    float4 position : SV_Position;
    float2 uv : TEXCOORD;
};

Interpolated vertex(float4 position : POSITION, float2 uv : TEXCOORD) {
    Interpolated result = {position, uv};
    return result;
}

Texture2D<float4> source : register(t0);
SamplerState point_sampler : register(s0);
cbuffer Tint : register(b0) { float scale; };

float4 pixel(Interpolated input) : SV_Target {
    float3 color = source.Sample(point_sampler, input.uv).rgb;
    return float4(color * color * scale, 1.0);
}
