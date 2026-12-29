struct Vertex {
    float4 position : SV_Position;
    float4 color : COLOR;
};

Vertex vertex(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = position;
    output.color = color;
    return output;
}

float4 scaled(float4 color : COLOR) : SV_Target {
    return color * float4(0.75, 0.5, 1, 1) + float4(0.125, 0.25, 0, 0);
}

precise float4 precise_color(float4 color : COLOR) : SV_Target {
    return color * float4(0.75, 0.5, 1, 1) + float4(0.125, 0.25, 0, 0);
}

float4 passthrough(float4 color : COLOR) : SV_Target {
    return color;
}

struct RowVertex {
    float4 position : SV_Position;
    float2 rows[4] : TEXCOORD;
    float scale : SCALE;
    float2 offset : OFFSET;
};

RowVertex rows_vs(float4 position : POSITION, uint2 uv : TEXCOORD) {
    RowVertex output;
    output.position = position;
    output.rows[0] = position.xy;
    output.rows[1] = position.yx;
    output.rows[2] = position.zw;
    output.rows[3] = position.wz;
    output.scale = position.w;
    output.offset = float2(uv);
    return output;
}

float4 rows_ps(RowVertex input) : SV_Target {
    uint row = (uint)input.position.x;
    return float4(input.rows[row] * input.scale, input.rows[2] + input.offset);
}

float4 swizzle(float4 color : COLOR) : SV_Target {
    return float4(1 - color.b, color.r / color.a, color.r, 1);
}

float4 flat(nointerpolation float4 color : COLOR) : SV_Target {
    return color;
}

float4 trig(float4 color : COLOR) : SV_Target {
    return sin(color);
}

float4 angles_ps(float4 color : COLOR) : SV_Target {
    float x = (color.r - color.b) * 0.5;
    float y = color.g - 0.5;
    float z = color.b * 0.5;
    return float4(0.5 + 0.5 * tan(x) + 0.25 * sinh(x),
                  0.375 * acos(y) + 0.125 * tanh(x),
                  0.375 * cosh(z) + 0.5 * asin(z), 1);
}

Vertex half_vs(float4 position : POSITION, uint2 packed : COLOR, uint channel : TEXCOORD) {
    uint channels[4] = {packed.x, packed.y, channel, 0};
    Vertex output;
    output.position = position;
    output.color = float4(f16tof32(packed.x), f16tof32(packed.y),
                          f16tof32(channels[(channel >> 16) & 3]), 1);
    return output;
}

float4 half_ps(float4 color : COLOR) : SV_Target {
    return float4(sqrt(dot(color.rg, color.rg)), cos(atan(color.b)), color.b, 1);
}

float4 math_ps(float4 color : COLOR) : SV_Target {
    float angle = dot(color.rgb, float3(-1.0, 0.5, 1.5));
    return float4(saturate(sin(angle) * 0.75 + 0.5), frac(color.g * 2 - 0.25),
                  min(max(abs(color.r - color.b), 0.125), 0.625), 1);
}

cbuffer Colors : register(b0) {
    float4 tint;
};
float4 tinted(float4 color : COLOR) : SV_Target {
    return color * tint;
}

cbuffer Offsets : register(b3) {
    float4 offsets[4];
};
cbuffer Light : register(b1) {
    float4 light;
};
Vertex shifted(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = position + offsets[2];
    output.color = color * light;
    return output;
}

float4 solid() : SV_Target {
    return mad(tint, 0.5, 0.25);
}

float4 screen(Vertex input) : SV_Target {
    return float4(input.position.x / 128.0, input.position.y / 96.0, input.color.b, 1.0);
}
cbuffer Projection : register(b0) { float4x4 transform; };
Vertex project(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = mul(position, transform);
    output.color = color;
    return output;
}

cbuffer Translation : register(b2) {
    float4 scale;
    float2 translation;
};
Vertex translated(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = position * scale;
    output.position.xy += translation;
    output.color = color;
    return output;
}

float4 cutout(Vertex input) : SV_Target {
    clip(input.position.y - 48.0);
    return screen(input);
}

struct TexturedVertex {
    float4 position : SV_Position;
    float2 uv : TEXCOORD;
};

cbuffer SampleTransform : register(b0, space1) {
    float4 uvScale[8];
};
Texture2D<float4> source : register(t0, space1);
SamplerState pointSampler : register(s0, space1);

TexturedVertex sample_vs(float4 position : POSITION, float2 uv : TEXCOORD) {
    TexturedVertex output;
    output.position = position;
    output.uv = uv * uvScale[7].xy + tint.xy;
    return output;
}

float4 sample_ps(float2 uv : TEXCOORD) : SV_Target {
    return source.Sample(pointSampler, uv);
}

Texture2D<float> red : register(t1, space1);
Texture2D<float2> rg : register(t2, space1);
Texture2D<float3> rgb : register(t3, space1);

float4 typed_ps(float2 uv : TEXCOORD) : SV_Target {
    return float4(red.Sample(pointSampler, uv), rg.SampleLevel(pointSampler, uv, 0).y,
                  rgb.Sample(pointSampler, uv).z, source.Sample(pointSampler, uv).w);
}

Vertex choose_vs(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = position;
    output.color = color;
    output.color.r = color.r > 0.5 ? 0.75 : 0.25;
    return output;
}
float4 choose_ps(Vertex input) : SV_Target {
    bool left = input.position.x < 64;
    bool top = input.position.y < 48;
    bool band = input.position.y < 64;
    bool mask = left ? top : band;
    bool flip = (left && top) || !band;
    bool different = mask != flip;
    return float4(mask ? input.color.r : input.color.g,
                  flip ? 0.25 : 0.75,
                  different ? input.color.b : 1, 1);
}

Vertex cast_vs(float4 position : POSITION, float4 color : COLOR) {
    Vertex output;
    output.position = position;
    uint raw = asuint(color.b);
    float exponent = (float)((raw >> 23) & 255u) / 127.0;
    float negated = asfloat(raw ^ 0x80000000u);
    output.color = float4((float)(int)(color.r * -2.5) * -0.5,
                          (float)(uint)(color.g * 1.5),
                          (exponent - negated) * 0.5, color.a);
    return output;
}

float4 branch_ps(Vertex input) : SV_Target {
    float4 value = input.color;
    [branch] if (input.position.x < 64) {
        value = value * 0.5 + 0.25;
    } else {
        value = 1.0 - value;
    }
    return float4(value.rgb, 1);
}

float4 branch_kill(Vertex input) : SV_Target {
    float r = input.color.r;
    [branch] if (input.position.x < 64) {
        clip(input.position.y - 48);
        r = 1.0 - r;
    }
    return float4(r, input.color.gba);
}

float4 branch_int(Vertex input) : SV_Target {
    uint channel = (uint)(input.color.g * 255.0);
    [branch] if (channel < 64u) {
        channel = channel * 2u;
    } else {
        channel = channel + 7u;
    }
    return float4((float)channel / 255.0, input.color.r, input.color.b, 1);
}

float4 count_ps(float4 c : COLOR) : SV_Target {
    float3 result = c.rgb * (1.0 / 64.0);
    int i = 0;
    do {
        result += c.gbr * (i * (1.0 / 2048.0));
        ++i;
    } while (i < 64);
    return float4(result, 1);
}

float4 early_ps(float4 c : COLOR) : SV_Target {
    float r = 1;
    for (int i = 0; (float)i < 256.0; ++i) {
        if (c.r + i * (1.0 / 512.0) > 0.718) {
            r = abs(c.g - i * (1.0 / 256.0));
            break;
        }
    }
    return float4(r, c.g, c.b, 1);
}

float4 loop_ps(Vertex input) : SV_Target {
    float r = input.color.r;
    for (uint i = 0; i < (uint)(input.color.g * 32); ++i) {
        r = r * r + 0.25;
    }
    return float4(r, input.color.gba);
}

TexturedVertex indexed_vs(float4 position : POSITION, float2 uv : TEXCOORD) {
    float key = position.x > 0 ? tint.z : tint.w;
    int row = 3;
    [branch] if (!isnan(key)) {
        [branch] if (!isinf(key)) {
            row = clamp((int)key, 1, 7);
        }
    }
    TexturedVertex output;
    output.position = position;
    float4 transform = uvScale[row];
    output.uv = uv * transform.xy + transform.zw + tint.xy + uvScale[(int)(position.y * 20)].xy;
    return output;
}

void depth_ps(float4 color : COLOR, out float4 target : SV_Target0, out float depth : SV_Depth) {
    target = color;
    depth = color.r * 0.25 + color.g * 0.5 + color.b * 0.125;
}

void empty_ps() {}

float4 table_ps(float4 position : SV_Position) : SV_Target {
    static const uint keys[8] = {0x7f800000u, 0x7fc00001u, 2u, 0x80000003u,
                                 0xff800000u, 0x3f800005u, 0xffc00006u, 0x7f7fffffu};
    static const float values[8] = {1, 0.25, 0, 0.75, 0.125, 0.875, 0.5, 0.375};
    uint i = uint(position.x) & 7;
    uint k = keys[i];
    return float4(values[k & 7], isfinite(asfloat(k)) ? 1 : 0, values[i], 1);
}

float4 gradients(Vertex input) : SV_Target {
    float plane = input.position.x + input.position.y * 2;
    return float4(input.position.x * ddx_coarse(plane) / 128.0,
                  input.position.y * ddy_coarse(plane) / 192.0,
                  input.color.b * ddx_fine(plane) * ddy_fine(plane) * 0.5, 1.0);
}

struct Registers {
    float4 position : SV_Position;
    float4 values[31] : TEXCOORD;
};

Registers registers_vs(float4 position : POSITION, float4 colors[30] : COLOR) {
    Registers o;
    o.position = position;
    [unroll] for (int i = 0; i < 31; ++i)
        o.values[i] = colors[i % 30] * (i + 1);
    return o;
}

float4 registers_ps(Registers input, out float depth : SV_Depth) : SV_Target {
    depth = input.position.z;
    float4 sum = 0;
    [unroll] for (int i = 0; i < 31; ++i)
        sum += input.values[i];
    return sum / 496;
}
