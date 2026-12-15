float4 raw_vs(uint vertex : SV_VertexID) : SV_Position {
    float2 uv = float2((vertex << 1) & 2, vertex & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

ByteAddressBuffer colors : register(t1, space1);
cbuffer Parameters : register(b14) { uint2 offsets; };
float4 raw_ps() : SV_Target {
    return colors.Load<float4>(offsets.x);
}

float4 raw_heap() : SV_Target {
    SamplerState state = SamplerDescriptorHeap[colors.Load(offsets.x + 32)];
    Texture2D<float4> image = ResourceDescriptorHeap[colors.Load(offsets.x)];
    return image.Sample(state, float2(1.25, 0.5));
}

float4 raw_uint() : SV_Target {
    Texture2D<uint4> image = ResourceDescriptorHeap[colors.Load(offsets.x)];
    uint width, height;
    image.GetDimensions(width, height);
    float u = colors.Load<float>(offsets.x + 32);
    return float4(image.Load(int3(int(width * u), height - 1, 0))) / 255.0;
}

struct Item {
    float3 color;
    uint alpha;
};

struct VertexSample {
    float4 position : SV_Position;
    nointerpolation float4 value : TEXCOORD;
};

VertexSample raw_vertex(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    StructuredBuffer<Item> items = ResourceDescriptorHeap[colors.Load(offsets.x + 16)];
    Texture2D<float4> image = ResourceDescriptorHeap[NonUniformResourceIndex(colors.Load(offsets.x))];
    SamplerState state = SamplerDescriptorHeap[colors.Load(offsets.x + 32)];
    Item item = items[instance + colors.Load(offsets.x + 48)];
    float4 next = image.SampleLevel(state, float2(0.25, 0.5), 0, int2(1, 0));
    VertexSample v;
    v.position = raw_vs(vertex);
    v.value = float4(next.rg, item.color.b, float(item.alpha) / 255.0);
    return v;
}

float4 raw_varying(VertexSample v) : SV_Target {
    SamplerState state = SamplerDescriptorHeap[colors.Load(offsets.x + 32)];
    Texture2D<float4> image = ResourceDescriptorHeap[colors.Load(offsets.x)];
    float blue = image.Sample(state, float2(0.25, 0.5)).b;
    return float4(v.value.rg, abs(v.value.b - blue), v.value.a);
}

float4 raw_fold() : SV_Target {
    float4 color = raw_heap();
    [branch] if (color.g > 0.5) {
        color.rb = float2(0.2, 0.4) + color.br * 0.4;
    }
    return color;
}

float4 raw_conditional(float4 position : SV_Position) : SV_Target {
    [branch] if (position.x > 8) {
        SamplerState state = SamplerDescriptorHeap[colors.Load(offsets.x + 32)];
        Texture2D<float4> image = ResourceDescriptorHeap[colors.Load(offsets.x)];
        return image.SampleLevel(state, float2(1.25, 0.5), 0);
    }
    return 0;
}

float4 raw_lod() : SV_Target {
    SamplerState state = SamplerDescriptorHeap[colors.Load(offsets.x + 32)];
    Texture2D<float4> image = ResourceDescriptorHeap[colors.Load(offsets.x)];
    float level = colors.Load<float>(offsets.x + 48);
    float u = colors.Load<float>(offsets.x + 64);
    return image.SampleLevel(state, float2(u, 0.5), level);
}

float4 raw_instance(uint vertex : SV_VertexID, uint instance : SV_InstanceID) : SV_Position {
    return raw_vs(vertex + instance);
}

struct Entry {
    uint index;
    float3 padding;
    float4 color;
};
StructuredBuffer<Entry> entries : register(t1, space1);
float4 raw_struct() : SV_Target {
    return entries[entries[offsets.x].index].color;
}

void raw_void(float4 unused : SV_Position) {
}
