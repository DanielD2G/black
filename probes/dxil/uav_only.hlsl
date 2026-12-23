float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4((id & 1) * 4.0 - 1.0, (id & 2) * 2.0 - 1.0, 0, 1);
}

// Cover exactly the 256 work items checked by the compute readback test.
void pixel(float4 position : SV_Position) {
    cs_ssbo(uint3(uint(position.y) * 16 + uint(position.x), 0, 0));
}
