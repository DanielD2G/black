// Samplers of every filter, address mode, border, bias and range, at 64 places inside, on the edges of and far outside of a
// small texture, each with gradients of its own. The processor works the same numbers out as 7.18 describes them. No place
// lies between two texels or two levels, where a rounding would decide.

enum { TAKEN = 64, LAST_SAMPLER = 2047 };
// Lengths of a gradient in texels of the first level, and the level that they mean.
static const float lengths[8] = {.3f, 1.2f, 1.7f, 2.5f, 3.4f, 5, 9, 30};
static const float level_of_length[8] = {-1.736966f, .263034f, .765535f, 1.321928f, 1.765535f, 2.321928f, 3.169925f, 4.906891f};

static int compares(const D3D12_SAMPLER_DESC *d) { return d->Filter >> 7 & 1 && !(d->Filter >> 8); }
static int is_static(const Cell *c) { return strstr(c->key, "/static-") != NULL; }
static UINT sampler_view(const Cell *c) { return c->view ? c->view : DXGI_FORMAT_R8G8B8A8_UNORM; }
static int of_depths(const Cell *c) { return strstr(c->key, "/depth") != NULL; }    // border/depth24 and border/depth32

static D3D12_SAMPLER_DESC sampler_of(const Cell *c) {
    D3D12_SAMPLER_DESC d = {.Filter = c->filter, .AddressU = c->address, .AddressV = c->address, .AddressW = c->address,
                            .MipLODBias = 0, .MaxAnisotropy = c->aniso, .ComparisonFunc = c->compare ? c->compare : D3D12_COMPARISON_FUNC_NEVER};
    if (c->addressv)
        d.AddressV = c->addressv;
    if (c->addressw)
        d.AddressW = c->addressw;
    const Value more = {.u = {c->bias, c->low, c->high}};
    const Work *w = c->work;
    d.MipLODBias = more.f[0], d.MinLOD = more.f[1], d.MaxLOD = more.f[2];
    memcpy(d.BorderColor, c->border, sizeof(d.BorderColor));
    if (!w->name)
        return d;
    d.MaxLOD = D3D12_FLOAT32_MAX;
    d.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR;
    d.AddressU = d.AddressV = d.AddressW = D3D12_TEXTURE_ADDRESS_MODE_WRAP;
    if (!strcmp(w->name, "static-border"))
        d.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, d.AddressU = d.AddressV = d.AddressW = D3D12_TEXTURE_ADDRESS_MODE_BORDER, d.BorderColor[3] = 1;
    else if (!strcmp(w->name, "static-mirror-once"))
        d.AddressU = d.AddressV = d.AddressW = D3D12_TEXTURE_ADDRESS_MODE_MIRROR_ONCE;
    else if (!strcmp(w->name, "static-min"))
        d.Filter = D3D12_FILTER_MINIMUM_MIN_MAG_MIP_LINEAR;
    return d;
}

// ---- Places

typedef struct { float at[2], reference, none, x[2], y[2]; } Spot;     // As the programs read them
static Spot spot_at(const Cell *c, UINT i) {        // In texels of the first level
    const D3D12_SAMPLER_DESC d = sampler_of(c);
    static const float parts[4] = {.25f, .375f, .625f, .75f};
    const float most = lengths[i % 8];
    Spot s = {.none = 0};
    for (UINT k = 0; k < 2; ++k) {
        const UINT h = noise(i, k, 7, 0), away = 32 + h % 40;
        const int edge[4] = {-1, 0, 15, 16};
        const int whole = (i / 8 + k) % 4 == 0 ? (int)(h % 16) : (i / 8 + k) % 4 == 1 ? edge[h % 4] :
                          (i / 8 + k) % 4 == 2 ? (h & 1 ? 16 : -16) + (int)(h / 2 % 16) : h & 64 ? (int)away : -(int)away;
        s.at[k] = (float)whole + parts[h >> 8 & 3];
    }
    // One gradient lies along x and the other one along y, and one is twice as long.
    s.x[i / 8 & 1] = i & 16 ? most : most / 2;
    s.y[!(i / 8 & 1)] = i & 16 ? most / 2 : most;
    if (c->ratio)
        s.x[0] = (float)c->ratio, s.x[1] = s.y[0] = 0, s.y[1] = 1;
    if (c->dim == W_3D)
        s.reference = ((float)i - 32 + .5f) / 8;
    if (compares(&d)) {                             // Below the texel, the same, and above it.
        UINT raw[4], x = (UINT)(s.at[0] < 0 ? 0 : s.at[0] > 15 ? 15 : s.at[0]), y = (UINT)(s.at[1] < 0 ? 0 : s.at[1] > 15 ? 15 : s.at[1]);
        pattern(formats + DXGI_FORMAT_D32_FLOAT, x, y, 0, 0, raw);
        const float there = (Value){.u = {raw[0]}}.f[0];
        s.reference = i % 3 == 0 ? there : i % 3 == 1 ? there + 1 / 2048.f : there - 1 / 2048.f;
    }
    return s;
}

static float level_depth(UINT level) { return .125f + .125f * (float)level; }
static void sampler_make(Cell *c) {
    const UINT form = sampler_view(c), named = !!c->work->name;
    const D3D12_SAMPLER_DESC d = sampler_of(c);
    const Code code = compares(&d) ? CODE(judgeds_cs) : c->dim == W_3D ? CODE(volume_cs) : CODE(spots_cs);
    const UINT flags = of_depths(c) ? D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL : 0;
    Image *m = c->image;
    if (!make_image(c, m, form, shape_of(flags ? formats[form].parent : form, c->dim, 0, 1, flags, 0), NULL, 0))
        return;
    if (compares(&d))
        m->f = formats + DXGI_FORMAT_D32_FLOAT;     // Numbers from 0 to 1, in a texture of any use.
    if (named && is_static(c)) {
        const D3D12_DESCRIPTOR_RANGE ranges[2] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 10, 0, 0, 0},
                                                  {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 6, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND}};
        const D3D12_ROOT_PARAMETER with[4] = {
            {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, .Constants = {0, 0, sizeof(Now) / 4}},
            {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {0, 1}},
            {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV, .Descriptor = {0, 1}},
            {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {2, ranges}}};
        const D3D12_STATIC_SAMPLER_DESC s = {.Filter = d.Filter, .AddressU = d.AddressU, .AddressV = d.AddressV, .AddressW = d.AddressW,
            .MaxAnisotropy = 1, .ComparisonFunc = d.ComparisonFunc, .BorderColor = D3D12_STATIC_BORDER_COLOR_OPAQUE_BLACK,
            .MaxLOD = d.MaxLOD, .ShaderRegister = 4};
        ID3D12RootSignature *own = own_roots(c, &(D3D12_ROOT_SIGNATURE_DESC){4, with, 1, &s, 0});
        if (!own || !(c->pso[0] = compute_with(c, own, code)))
            return;
    } else {
        if (named) {                                // The last sampler that a heap for programs may have.
            const D3D12_DESCRIPTOR_HEAP_DESC h = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, .NumDescriptors = LAST_SAMPLER + 1,
                                                  .Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
            ID3D12DescriptorHeap *heap = NULL;
            const HRESULT hr = ID3D12Device_CreateDescriptorHeap(device, &h, &IID_ID3D12DescriptorHeap, (void **)&heap);
            D3D12_SAMPLER_DESC other = d;
            if (!got(c, 0, hr, heap, "CreateDescriptorHeap"))
                return;
            keep(c, heap);
            other.Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, other.AddressU = other.AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
            D3D12_CPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
            for (UINT i = 0; i <= LAST_SAMPLER; ++i, at.ptr += samplers.step)
                ID3D12Device_CreateSampler(device, i < LAST_SAMPLER ? &other : &d, at);
        }
        if (!(c->pso[0] = compute(c, 0, code)))
            return;
    }
    c->note[0] = results(c, 16 * TAKEN);
}
static void sampler_record(Cell *c) {
    const D3D12_SAMPLER_DESC d = sampler_of(c);
    const View v = {.form = sampler_view(c), .dim = c->dim, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    const UINT first = table(c, AS_FLOAT);
    Image *m = c->image;
    Spot spots[TAKEN];
    for (UINT i = 0; i < TAKEN; ++i) {
        spots[i] = spot_at(c, i);
        for (UINT k = 0; k < 2; ++k)
            spots[i].at[k] /= 16, spots[i].x[k] /= 16, spots[i].y[k] /= 16;
    }
    if (of_depths(c)) {
        to(c, m, D3D12_RESOURCE_STATE_DEPTH_WRITE);
        for (UINT level = 0; level < m->levels; ++level) {
            const View one = {.form = m->f->bytes == 4 && m->f->planes > 1 ? DXGI_FORMAT_D24_UNORM_S8_UINT : DXGI_FORMAT_D32_FLOAT,
                              .dim = W_2D, .mip = level};
            ID3D12GraphicsCommandList_ClearDepthStencilView(c->list, dsv(c, m, &one, 0), D3D12_CLEAR_FLAG_DEPTH, level_depth(level), 0, 0, NULL);
        }
    } else
        fill(c, m);
    if (c->ratio) {                                 // A solid color per level separates LOD from the choice of taps.
        const Layout *layout = layout_of(m);
        for (UINT l = 0; l < m->levels; ++l)
            for (UINT y = 0; y < (16u >> l); ++y)
                memset(texel_at(m, layout, up + m->sent, 0, y, 0, l, 0), 48 * l, 4 * (16u >> l));
    }
    to(c, m, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    srv(first + (c->dim == W_3D ? ON_3D : ON_2D), m, &v);
    if (!c->work->name)
        use_sampler(c, sampler(c, &d));
    else if (is_static(c)) {
        ID3D12GraphicsCommandList_SetComputeRootSignature(c->list, (ID3D12RootSignature *)c->kept[0]);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(c->list, 1, ID3D12Resource_GetGPUVirtualAddress(upload));
        ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(c->list, 2, ID3D12Resource_GetGPUVirtualAddress(work));
    } else {
        ID3D12DescriptorHeap *const heaps[2] = {views.heap, (ID3D12DescriptorHeap *)c->kept[0]};
        D3D12_GPU_DESCRIPTOR_HANDLE at = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heaps[1]);
        at.ptr += (UINT64)LAST_SAMPLER * samplers.step;
        ID3D12GraphicsCommandList_SetDescriptorHeaps(c->list, 2, heaps);
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 4, at);
    }
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 3, gpu(&views, first));
    dispatch(c, c->pso[0], &(Now){.at = give(spots, sizeof(spots)), .to = c->note[0]}, TAKEN, 1, 1);
}

// ---- The model

// The texel behind one that may lie outside, or -1 for the border.
static int addressed(UINT mode, int x, int size) {
    if (x >= 0 && x < size)
        return x;
    switch (mode) {
    case D3D12_TEXTURE_ADDRESS_MODE_WRAP:
        return (x % size + size) % size;
    case D3D12_TEXTURE_ADDRESS_MODE_MIRROR:
        x = x < 0 ? -x - 1 : x;
        return x / size & 1 ? size - x % size - 1 : x % size;
    case D3D12_TEXTURE_ADDRESS_MODE_BORDER:
        return -1;
    case D3D12_TEXTURE_ADDRESS_MODE_MIRROR_ONCE:
        x = x < 0 ? -x - 1 : x;
    }
    return x < 0 ? 0 : x < size ? x : size - 1;
}
static Value fetched(const Cell *c, const D3D12_SAMPLER_DESC *d, UINT level, int x, int y) {
    const Image *m = c->image;
    const Format *f = m->f;
    UINT size[3], raw[4];
    Value v = {.f = {0, 0, 0, 1}};
    size_of(m, level, size);
    x = addressed(d->AddressU, x, (int)size[0]), y = addressed(d->AddressV, y, (int)size[1]);
    if (x < 0 || y < 0) {                           // Only the components of the format, in its range, 7.18.9.1.
        for (UINT i = 0; i < 4; ++i)
            if (f->part[i].kind)
                v.f[i] = f->part[i].kind == UNORM && d->BorderColor[i] > 1 ? 1 : d->BorderColor[i];
    } else if (of_depths(c))
        v.f[0] = level_depth(level);
    else
        pattern(f, (UINT)x, (UINT)y, 0, level, raw), decode(f, raw, 0, &v);
    return v;
}
static int floored(float x) { return (int)x - (x < (float)(int)x); }

typedef struct { double sum[4]; float low[4], high[4]; UINT count; } Mix;
static void mix(Mix *m, const Value *v, double weight) {
    for (UINT i = 0; i < 4; ++i) {
        m->sum[i] += weight * v->f[i];
        m->low[i] = m->count && m->low[i] < v->f[i] ? m->low[i] : v->f[i];
        m->high[i] = m->count && m->high[i] > v->f[i] ? m->high[i] : v->f[i];
    }
    ++m->count;
}
static float held(float x, float low, float high) {     // The smaller end wins.
    x = x < high ? x : high;
    return x > low ? x : low;
}
// All that one place touches in a level, `wide` texels to each side of its own.
static int judged_as(UINT func, float a, float b);
static void touch(const Cell *c, const D3D12_SAMPLER_DESC *d, const Spot *s, UINT level, int linear, float wide, double weight, Mix *m) {
    const float scale = 1 / (float)(1u << level), x = s->at[0] * scale, y = s->at[1] * scale;
    if (wide > 0) {
        for (int v = floored(y - .5f - wide * scale); v <= floored(y + .5f + wide * scale); ++v)
            for (int u = floored(x - .5f - wide * scale); u <= floored(x + .5f + wide * scale); ++u) {
                const Value one = fetched(c, d, level, u, v);
                mix(m, &one, 0);
            }
        return;
    }
    if (!linear) {
        const Value one = fetched(c, d, level, floored(x), floored(y));
        mix(m, &one, weight);
        return;
    }
    const int left = floored(x - .5f), top = floored(y - .5f);
    const double right = x - .5 - left, low = y - .5 - top;
    for (int i = 0; i < 4; ++i) {
        Value one = fetched(c, d, level, left + (i & 1), top + (i >> 1));
        if (compares(d))
            one.f[0] = (float)judged_as(d->ComparisonFunc, s->reference, one.f[0]);
        mix(m, &one, weight * (i & 1 ? right : 1 - right) * (i >> 1 ? low : 1 - low));
    }
}
static void sampled_at(const Cell *c, const D3D12_SAMPLER_DESC *d, UINT i, const Spot *s, Value *v, float slack[4]) {
    const float last = (float)(c->image->levels - 1), level = held(level_of_length[i % 8] + d->MipLODBias, d->MinLOD, d->MaxLOD);
    const float there = held(level, 0, last);
    const int first = floored(there);
    const double more = there - first;
    Mix m = {.count = 0};
    if (d->Filter & 0x40) {                         // Which texels along the line it takes is open: only their range is sure.
        const float nearer = held(level - 1, 0, last);
        for (int l = floored(nearer); l <= first + (more > 0); ++l)
            touch(c, d, s, (UINT)l, 1, lengths[i % 8] / 2, 0, &m);
        for (UINT k = 0; k < 4; ++k)
            v->f[k] = (m.low[k] + m.high[k]) / 2, slack[k] = (m.high[k] - m.low[k]) / 2 + 1 / 255.f;
        return;
    }
    const int linear = d->Filter & (level > 0 ? 0x10 : 4);
    if (!(d->Filter & 1))
        touch(c, d, s, (UINT)floored(there + .5f), linear, 0, 1, &m);
    else {
        touch(c, d, s, (UINT)first, linear, 0, 1 - more, &m);
        if (more > 0)
            touch(c, d, s, (UINT)first + 1, linear, 0, more, &m);
    }
    for (UINT k = 0; k < 4; ++k) {                  // Places and levels have at least eight bits behind the point, 7.18.16.1.
        const UINT reduction = d->Filter >> 7;
        const float step = 1.1f * unit(c->image->f, k, m.high[k]);
        v->f[k] = reduction == 2 ? m.low[k] : reduction == 3 ? m.high[k] : (float)m.sum[k];
        slack[k] = reduction > 1 ? step : step + (m.high[k] - m.low[k]) * 4 / 256;
    }
}
static int judged_as(UINT func, float a, float b) {
    switch (func) {
    case D3D12_COMPARISON_FUNC_LESS: return a < b;
    case D3D12_COMPARISON_FUNC_EQUAL: return a == b;
    case D3D12_COMPARISON_FUNC_LESS_EQUAL: return a <= b;
    case D3D12_COMPARISON_FUNC_GREATER: return a > b;
    case D3D12_COMPARISON_FUNC_NOT_EQUAL: return a != b;
    case D3D12_COMPARISON_FUNC_GREATER_EQUAL: return a >= b;
    }
    return func == D3D12_COMPARISON_FUNC_ALWAYS;
}
static void sampler_check(Cell *c) {
    const D3D12_SAMPLER_DESC d = sampler_of(c);
    const Value *got = (const Value *)answer(c->note[0]);
    Check k;
    if (!open_check(&k, c, W_value, TAKEN))
        return;
    for (UINT i = 0; i < TAKEN; ++i) {
        const Spot s = spot_at(c, i);
        const UINT at[5] = {(UINT)floored(s.at[0]) & 0xffff, (UINT)floored(s.at[1]) & 0xffff, 0, 0, i};
        float slack[4] = {0};
        Value v;
        if (compares(&d)) {
            Mix m = {0};
            touch(c, &d, &s, 0, d.Filter & 0x10, 0, 1, &m);
            const float yes = d.Filter & 0x10 ? (float)m.sum[0] : (float)judged_as(d.ComparisonFunc, s.reference, (float)m.sum[0]);
            for (UINT n = 0; n < 4; ++n)
                v.f[n] = yes, slack[n] = d.Filter & 0x10 ? 2 / 256.f : 0;
        } else if (c->ratio) {
            // Gradients of 8 and 1 texels. At 2:1 the short side becomes 4, at 16:1 it stays 1.
            for (UINT n = 0; n < 4; ++n)
                v.f[n] = (c->aniso == 2 ? 2 : 0) * 48 / 255.f, slack[n] = 35 / 255.f;
        } else if (c->dim == W_3D) {
            const int x = addressed(d.AddressU, floored(s.at[0]), 16), y = addressed(d.AddressV, floored(s.at[1]), 16);
            const int z = addressed(d.AddressW, floored(s.reference * 8), 8);
            texel(c->image->f, x, y, z, 0, &v, slack);
        } else
            sampled_at(c, &d, i, &s, &v, slack);
        near_to(&k, at, got[i].f, v.f, slack, 4);
    }
    close_check(&k, c);
}

static const Work sampler_works[] = {
    {"static-border", sampler_make, sampler_record, sampler_check},
    {"static-mirror-once", sampler_make, sampler_record, sampler_check},
    {"static-min", sampler_make, sampler_record, sampler_check},
    {"heap-2048", sampler_make, sampler_record, sampler_check},
    {NULL, sampler_make, sampler_record, sampler_check}};
GROUP(sampler);
#undef LAST_GROUP
#define LAST_GROUP &group_sampler
