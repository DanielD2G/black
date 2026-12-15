struct Control { float4 position : SV_Position; };
struct Factors {
    float edge[3] : SV_TessFactor;
    float inside : SV_InsideTessFactor;
};

Control vertex(float4 p : POSITION) {
    Control v;
    v.position = p;
    return v;
}

Factors levels(InputPatch<Control, 3> patch) {
    Factors f;
    f.edge[0] = f.edge[1] = f.edge[2] = f.inside = 4.0;
    return f;
}

[domain("tri")]
[partitioning("integer")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(3)]
[patchconstantfunc("levels")]
Control hull(InputPatch<Control, 3> patch, uint i : SV_OutputControlPointID) {
    return patch[i];
}

[domain("tri")]
float4 domain(Factors f, float3 uvw : SV_DomainLocation, const OutputPatch<Control, 3> patch) : SV_Position {
    float4 p = patch[0].position * uvw.x + patch[1].position * uvw.y + patch[2].position * uvw.z;
    p.x += 3.0 * uvw.z * (1.0 - uvw.z);
    return p;
}

float4 pixel() : SV_Target {
    return float4(1, 0, 0, 1);
}
