// Two windows of a single volume share slices 2 and 3. Writes to distinct
// texels in each overlapping slice must survive the same dispatch.
RWTexture3D<float> low : register(u0);
RWTexture3D<float> high : register(u1);
[numthreads(8, 8, 1)]
void volume_cs(uint3 id : SV_DispatchThreadID) {
    uint w, h, d, a, b, c;
    low.GetDimensions(w, h, d);
    high.GetDimensions(a, b, c);
    if ((id.x & 1) == 0 && id.z < d)
        low[id] = float(100 * d + id.z);
    if ((id.x & 1) != 0 && id.z < c)
        high[id] = float(1000 * c + id.z);
}

struct Vertex {
    float4 position : SV_Position;
    float4 color : COLOR;
    uint layer : SV_RenderTargetArrayIndex;
};

Vertex layer_vs(uint id : SV_VertexID, uint instance : SV_InstanceID) {
    Vertex v;
    v.position = float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, instance ? 0.5 : 0.25, 1);
    v.color = instance ? float4(0,1,0,1) : float4(1,0,0,1);
    v.layer = instance;
    return v;
}

float4 layer_ps(Vertex v) : SV_Target {
    return v.color;
}

// Packed sprite inputs and three independently updated vertex constants.
cbuffer World : register(b0) { float4 offset; };
cbuffer UV : register(b1) { float4 uv_scale; };
cbuffer Material : register(b2) { float4 gain; };
struct Sprite {
    float4 position : SV_Position;
    float4 color : COLOR;
};
Sprite sprite_vs(float4 position : POSITION, float4 color : COLOR,
                 float2 uv : TEXCOORD, float3 scale : NORMAL) {
    Sprite v;
    v.position = position + offset + float4(uv, 0, 0) * uv_scale;
    v.color = color * float4(scale, 1) * gain;
    return v;
}
float4 sprite_ps(Sprite v) : SV_Target {
    return v.color;
}
