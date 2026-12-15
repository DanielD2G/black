ByteAddressBuffer settings : register(t1, space1);
cbuffer State : register(b14) { uint base; }
struct Task { float u; uint target; };
struct Row { float3 rgb; uint visits; float4 saved; };

#ifdef BAD_DEPTH
[numthreads(32, 2, 1)]
#else
[numthreads(32, 1, 1)]
#endif
void cs_scatter(uint3 tid : SV_DispatchThreadID) {
    uint count = settings.Load(base + 12);
#ifdef BAD_BOUND
    if (tid.x <= count) {
#else
    if (tid.x < count) {
#endif
        StructuredBuffer<Task> tasks = ResourceDescriptorHeap[settings.Load(base + 4)];
        Task task = tasks[tid.x + settings.Load(base + 16)];
#ifdef BAD_SKIP
        if (task.target != 7) {
#else
        if (task.target != 0xffffffff) {
#endif
            Texture2D<float4> mask = ResourceDescriptorHeap[settings.Load(base)];
            SamplerState filter = SamplerDescriptorHeap[settings.Load(base + 20)];
            RWStructuredBuffer<Row> rows = ResourceDescriptorHeap[settings.Load(base + 8)];
            Row current = rows[task.target];
            current.rgb *= mask.SampleLevel(filter, float2(task.u, 0.5), 0).rgb;
            current.visits += 3;
#ifdef BAD_INDEX
            rows[task.target + 1] = current;
#else
            rows[task.target] = current;
#endif
        }
    }
}
