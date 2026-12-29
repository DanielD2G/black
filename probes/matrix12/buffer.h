// Buffers: views from any element on, addresses in the root signature, counters, vertices and indices. `kind` names what a
// cell tries. All of a buffer that a program writes comes back, with what lies outside of the view.

enum { SEEN = 64, SPAN = 80, ROWS = 8, DOTS = 16, PLACES = 32, HEADER = 16, CLOSED = 10, COUNTED = 1024 };
// SEEN    elements of a view, and answers of most programs
// SPAN    elements of a buffer
// ROWS    structures that a program reads or writes
// DOTS    triangles of a draw, and what a counter adds or takes
// PLACES  triangles that the indices choose from
// HEADER  bytes in front of the first vertex
// CLOSED  triangles that a view too short still has
// COUNTED the word with the counter

// Elements, structures or bytes, as the name of the check says.
static UINT place_of(UINT word) {
    static const UINT places[][2] = {{W_at1, 1}, {W_at3, 3}, {W_at4, 4}, {W_at12, 12}, {W_at16, 16}, {W_at48, 48},
                                     {W_at256, 256}, {W_at768, 768}, {W_store, 3}, {W_add, 1}, {W_exchange, 1}, {W_compare, 1}};
    for (UINT i = 0; i < COUNT(places); ++i)
        if (places[i][0] == word)
            return places[i][1];
    return 0;
}
static UINT some_word(UINT i) { return noise(i, 0, OTHERS, 0); }

// ---- What a program reads of a view, and what it writes to a structured or raw one

static int typed(UINT kind) { return kind == W_typed; }
static int in_rows(UINT kind) { return kind == W_structured || kind == W_structured_srv || kind == W_structured_uav; }
static int writes(const Cell *c) { return c->kind == W_structured_uav || c->kind == W_raw_uav; }
static UINT reads_as(const Cell *c) { return c->how ? c->how : c->kind; }

#define ONE_STRIDE(n) case n: return stores ? CODE(structured_store##n##_cs) : CODE(structured##n##_cs);
static Code rows_code(UINT stride, int stores) {
    switch (stride) {
    ONE_STRIDE(4) ONE_STRIDE(8) ONE_STRIDE(12) ONE_STRIDE(16) ONE_STRIDE(20) ONE_STRIDE(28) ONE_STRIDE(48) ONE_STRIDE(64)
    }
    give_up("no program for", "a stride", stride);
}
static Code look_code(const Cell *c) {
    const UINT as = reads_as(c);
    return typed(as) ? PICK(load, cs, as_of(c->view)) : in_rows(as) ? rows_code(c->stride, 0) : CODE(raw_cs);
}
// The view's first element, and the words that the program reads or changes from there on.
static UINT first_of(const Cell *c, UINT word) {
    return typed(c->kind) || in_rows(c->kind) ? place_of(word) : place_of(word) / 4;
}
static UINT words_of(const Cell *c) { return in_rows(reads_as(c)) ? ROWS * c->stride / 4 : SEEN; }

static void look_make(Cell *c) {
    const UINT form = typed(c->kind) ? c->view : DXGI_FORMAT_R32_UINT, unit = in_rows(c->kind) ? c->stride : formats[form].bytes;
    if (!make_buffer(c, c->image, form, SPAN * unit, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        return;
    for (UINT i = 0; i < c->checks; ++i)
        if (compute(c, c->check[i], look_code(c)) &&
            (!in_rows(c->kind) || !writes(c) || compute(c, c->check[i], rows_code(c->stride, 1))))
            c->note[i] = results(c, typed(reads_as(c)) ? 16 * SEEN : 4 * words_of(c));
}
static void look_record(Cell *c) {
    Image *m = c->image;
    const UINT form = typed(c->kind) ? c->view : 0, stride = in_rows(c->kind) ? c->stride : 0;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], first = first_of(c, word);
        ID3D12PipelineState *read = refused(c, word) ? NULL : compute(c, word, look_code(c));
        if (!read)
            continue;
        const D3D12_SHADER_RESOURCE_VIEW_DESC s = buffer_srv_desc(form, stride, first, SEEN);
        const D3D12_UNORDERED_ACCESS_VIEW_DESC u = buffer_uav_desc(form, stride, first, SEEN);
        const UINT slot = table(c, as_of(form ? form : DXGI_FORMAT_R32_UINT));
        Now now = {.size = {SEEN, 1, 1}, .op = !writes(c) ? 0 : c->kind == W_raw_uav ? 2 : 1, .to = c->note[i]};
        if (!typed(c->kind))                        // Structured and raw programs have both registers and look at one.
            ID3D12Device_CreateUnorderedAccessView(device, m->res, NULL, &u, cpu(&views, slot + ON_WRITE + ON_BUFFER));
        ID3D12Device_CreateShaderResourceView(device, m->res, &s, cpu(&views, slot + ON_BUFFER));
        fill_buffer(c, m);
        to(c, m, writes(c) ? D3D12_RESOURCE_STATE_UNORDERED_ACCESS : D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        use_table(c, slot);
        dispatch(c, read, &now, 1, 1, 1);
        if (!writes(c))
            continue;
        if (in_rows(c->kind)) {
            UINT other[SEEN * 2];
            for (UINT k = 0; k < words_of(c); ++k)
                other[k] = some_word(k);
            now.at = give(other, 4 * words_of(c));
            settle(c, m->res);
            dispatch(c, compute(c, word, rows_code(c->stride, 1)), &now, 1, 1, 1);
        }
        bring_buffer(c, m);
        c->note[i + CHECKS] = (UINT)m->shown;
    }
}
// `at` is the element of the answer, and with a 1 behind it a word of the buffer.
static void look_check(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], first = first_of(c, word) * (in_rows(c->kind) ? c->stride / 4 : 1), count = words_of(c);
        const UINT *got = answer(c->note[i]);
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, count + (writes(c) ? elements_in(m) : 0)))
            continue;
        for (UINT n = 0; n < count; ++n) {
            const UINT at[5] = {n};
            UINT raw[4];
            Value want;
            float slack[4];
            element(m, first + n, raw);
            texel(m->f, first + n, 0, 0, 0, &want, slack);
            if (typed(reads_as(c)))
                like(&k, at, m->f, got + 4 * n, &want, slack);
            else
                same(&k, at, got + n, raw, NULL, 1);
        }
        m->shown = c->note[i + CHECKS];
        for (UINT n = 0; writes(c) && n < elements_in(m); ++n) {
            UINT is[4], want[4];
            element_of(m, n, is);
            element(m, n, want);
            if (n >= first && n < first + count)
                want[0] = in_rows(c->kind) ? some_word(n - first) : ~want[0];
            same(&k, (UINT[5]){n, 1}, is, want, NULL, 1);
        }
        close_check(&k, c);
    }
}

// ---- Typed views for writing

static void change_make(Cell *c) {
    if (!make_buffer(c, c->image, c->view, SPAN * formats[c->view].bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        return;
    for (UINT i = 0; i < c->checks; ++i)
        if (compute(c, c->check[i], store_code(c, c->check[i])) && c->check[i] != W_store)
            c->note[i] = results(c, (c->check[i] == W_load ? 16 : 4) * SEEN);
}
static void change_record(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], first = place_of(word), slot = table(c, as_of(c->view));
        const D3D12_UNORDERED_ACCESS_VIEW_DESC u = buffer_uav_desc(c->view, 0, first, SEEN);
        ID3D12PipelineState *pso = refused(c, word) ? NULL : compute(c, word, store_code(c, word));
        Now now = {.size = {SEEN, 1, 1}, .to = c->note[i]};
        Value bring_in[SEEN];
        UINT raw[4];
        if (!pso)
            continue;
        for (UINT n = 0; n < SEEN; ++n) {
            brought(m, (UINT[5]){first + n}, raw);
            decode(m->f, raw, 0, bring_in + n);
        }
        now.at = give(bring_in, sizeof(bring_in));
        if (atomic_of(word) >= 0) {
            element(m, first + 5, raw);
            now.op = (UINT)atomic_of(word), now.mip = raw[0];
        }
        ID3D12Device_CreateUnorderedAccessView(device, m->res, NULL, &u, cpu(&views, slot + ON_WRITE + ON_BUFFER));
        fill_buffer(c, m);
        to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        use_table(c, slot);
        dispatch(c, pso, &now, 1, 1, 1);
        bring_buffer(c, m);
        c->note[i + CHECKS] = (UINT)m->shown;
    }
}
static void change_check(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i], first = place_of(word), *got = answer(c->note[i]);
        const int op = atomic_of(word);
        UINT mask[4], expected[4];
        Check k;
        if (refused(c, word) || !open_check(&k, c, word, word == W_load ? SEEN : SPAN))
            continue;
        mask_of(m->f, mask);
        element(m, first + 5, expected);
        m->shown = c->note[i + CHECKS];
        for (UINT n = 0; n < k.total; ++n) {
            const UINT at[5] = {n};
            UINT is[4], old[4], other[4];
            Value want;
            float slack[4];
            element_of(m, n, is);
            element(m, n, old);
            brought(m, at, other);
            if (word == W_load) {
                texel(m->f, n, 0, 0, 0, &want, slack);
                like(&k, at, m->f, got + 4 * n, &want, slack);
            } else if (n < first || n >= first + SEEN)
                same(&k, at, is, old, mask, 4);
            else if (op < 0)
                nearly(&k, at, m->f, is, other, kind_of(m->f) != FLOATS);
            else
                same(&k, at, (UINT[2]){is[0], got[n - first]},
                     (UINT[2]){changed(op, kind_of(m->f) == SINTS, old[0], other[0], expected[0]), old[0]}, NULL, 2);
        }
        close_check(&k, c);
    }
}

// ---- Addresses in the root signature

enum { BLOCKS = 4 };                                // Constants of 256 bytes, of which a check chooses one.
// The one of all programs, but its constants lie in a buffer.
static ID3D12RootSignature *with_buffer(Cell *c) {
    const D3D12_DESCRIPTOR_RANGE ranges[2] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 10, 0, 0, 0},
                                              {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 6, 0, 0, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND}};
    const D3D12_ROOT_PARAMETER with[4] = {
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV}, {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV, .Descriptor = {0, 1}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV, .Descriptor = {0, 1}},
        {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, .DescriptorTable = {2, ranges}}};
    return own_roots(c, &(D3D12_ROOT_SIGNATURE_DESC){.NumParameters = 4, .pParameters = with});
}
static void root_make(Cell *c) {
    if (c->kind == W_root_cbv) {
        ID3D12RootSignature *own = with_buffer(c);
        if (!own || !(c->pso[0] = compute_with(c, own, CODE(raw_cs))))
            return;
    } else if (!(c->pso[0] = compute(c, 0, CODE(raw_cs))))
        return;
    for (UINT i = 0; i < c->checks; ++i)
        c->note[i] = results(c, 4 * SPAN);
}
static void root_record(Cell *c) {
    const UINT64 data = ID3D12Resource_GetGPUVirtualAddress(upload), room = ID3D12Resource_GetGPUVirtualAddress(work);
    const UINT slot = table(c, AS_UINT);
    const D3D12_SHADER_RESOURCE_VIEW_DESC s = buffer_srv_desc(0, 0, 0, SEEN);
    const D3D12_UNORDERED_ACCESS_VIEW_DESC u = buffer_uav_desc(0, 0, 0, SEEN);
    UINT some[2 * SEEN];
    ID3D12Device_CreateShaderResourceView(device, fillers[ON_BUFFER].res, &s, cpu(&views, slot + ON_BUFFER));
    ID3D12Device_CreateUnorderedAccessView(device, fillers[ON_WRITE].res, NULL, &u, cpu(&views, slot + ON_WRITE));
    for (UINT i = 0; i < COUNT(some); ++i)
        some[i] = some_word(i);
    Now now = {.op = 1, .at = give(some, sizeof(some))};
    if (c->kind == W_root_cbv) {
        ID3D12GraphicsCommandList_SetComputeRootSignature(c->list, c->pso[0] ? (ID3D12RootSignature *)c->kept[0] : NULL);
        ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(c->list, 1, data);
        ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(c->list, 2, room);
    }
    use_table(c, slot);
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT place = place_of(c->check[i]);
        now.to = c->note[i];
        if (c->kind == W_root_cbv) {                // Each block reads from another word on.
            BYTE blocks[BLOCKS * 256] = {0};
            for (UINT k = 0; k < BLOCKS; ++k) {
                Now other = now;
                other.at += 4 * k;
                memcpy(blocks + 256 * k, &other, sizeof(other));
            }
            ID3D12GraphicsCommandList_SetPipelineState(c->list, c->pso[0]);
            ID3D12GraphicsCommandList_SetComputeRootConstantBufferView(c->list, 0, data + give(blocks, sizeof(blocks)) + place);
            ID3D12GraphicsCommandList_Dispatch(c->list, 1, 1, 1);
            continue;
        }
        if (c->kind == W_root_srv)
            ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(c->list, 1, data + place);
        else
            ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(c->list, 2, room + place);
        dispatch(c, c->pso[0], &now, 1, 1, 1);
    }
}
static void root_check(Cell *c) {
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT place = place_of(c->check[i]), *got = answer(c->note[i]);
        const UINT from = c->kind == W_root_srv ? place / 4 : c->kind == W_root_cbv ? place / 256 : 0;
        const UINT first = c->kind == W_root_uav ? place / 4 : 0;
        Check k;
        if (!open_check(&k, c, c->check[i], SPAN))
            continue;
        for (UINT n = 0; n < SPAN; ++n) {
            const UINT want = n < first || n >= first + SEEN ? 0xcdcdcdcd : some_word(from + n - first);
            same(&k, (UINT[5]){n}, got + n, &want, NULL, 1);
        }
        close_check(&k, c);
    }
}

// ---- Counters

enum { BEFORE = 5, AFTER = 37 };                    // What the counter says before 16 are added, and before 16 are taken.
static void counter_make(Cell *c) {
    if (!make_buffer(c, c->image, DXGI_FORMAT_R32_UINT, 4 * (COUNTED + SEEN), D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        return;
    for (UINT i = 0; i < c->checks; ++i)
        if (compute(c, c->check[i], c->check[i] == W_append ? CODE(append_cs) : CODE(consume_cs)))
            c->note[i] = results(c, 4 * DOTS);
}
static void counter_record(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT word = c->check[i];
        ID3D12PipelineState *pso = refused(c, word) ? NULL : compute(c, word, word == W_append ? CODE(append_cs) : CODE(consume_cs));
        D3D12_UNORDERED_ACCESS_VIEW_DESC u = buffer_uav_desc(0, 4, 0, SEEN);
        UINT some[DOTS];
        if (!pso)
            continue;
        const UINT slot = table(c, AS_UINT);
        u.Buffer.CounterOffsetInBytes = 4 * COUNTED;
        for (UINT k = 0; k < 2; ++k)
            ID3D12Device_CreateUnorderedAccessView(device, m->res, m->res, &u, cpu(&views, slot + ON_WRITE + k));
        for (UINT k = 0; k < DOTS; ++k)
            some[k] = some_word(k);
        const Now now = {.at = give(some, sizeof(some)), .to = c->note[i]};
        fill_buffer(c, m);
        ((UINT *)(up + m->sent))[COUNTED] = word == W_append ? BEFORE : AFTER;
        to(c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        use_table(c, slot);
        dispatch(c, pso, &now, 1, 1, 1);
        bring_buffer(c, m);
        c->note[i + CHECKS] = (UINT)m->shown;
    }
}
static void sort(UINT v[DOTS]) {                    // Which thread comes first is open.
    for (UINT i = 1; i < DOTS; ++i)
        for (UINT k = i; k && v[k - 1] > v[k]; --k) {
            const UINT a = v[k];
            v[k] = v[k - 1], v[k - 1] = a;
        }
}
static void counter_check(Cell *c) {
    Image *m = c->image;
    for (UINT i = 0; i < c->checks; ++i) {
        const UINT adds = c->check[i] == W_append, elements = elements_in(m);
        const UINT *is = (const UINT *)(shown + c->note[i + CHECKS]);
        UINT taken[DOTS], given[DOTS], old[4];
        Check k;
        if (!open_check(&k, c, c->check[i], DOTS + elements))
            continue;
        for (UINT n = 0; n < DOTS; ++n) {           // What was added, or what the program got.
            element(m, AFTER - DOTS + n, old);
            taken[n] = adds ? is[BEFORE + n] : answer(c->note[i])[n];
            given[n] = adds ? some_word(n) : old[0];
        }
        sort(taken);
        sort(given);
        for (UINT n = 0; n < DOTS; ++n)
            same(&k, (UINT[5]){n}, taken + n, given + n, NULL, 1);
        for (UINT n = 0; n < elements; ++n) {
            const UINT counted = adds ? BEFORE + DOTS : AFTER - DOTS;
            element(m, n, old);                     // Those that were added have been compared.
            same(&k, (UINT[5]){n, 1}, is + n, n == COUNTED ? &counted : adds && n - BEFORE < DOTS ? is + n : old, NULL, 1);
        }
        close_check(&k, c);
    }
}

// ---- Vertices and indices

static UINT vertex_form(const Cell *c) { return c->kind == W_vertex ? c->view : DXGI_FORMAT_R32G32B32A32_FLOAT; }
static UINT vertex_step(const Cell *c) { return (formats[vertex_form(c)].bytes + 3) / 4 * 4 + 4; }
// Each triangle has the middle of its own pixel of 16x16, and nothing else.
static void dot(UINT i, float at[3][4]) {
    static const float corners[3][2] = {{.1f, .1f}, {.9f, .1f}, {.5f, .9f}};
    for (UINT k = 0; k < 3; ++k) {
        at[k][0] = 2 * ((float)(i % 16) + corners[k][0]) / 16 - 1, at[k][1] = 1 - 2 * ((float)(i / 16 * 5 + 2) + corners[k][1]) / 16;
        at[k][2] = .5f, at[k][3] = 1;
    }
}
static void points_make(Cell *c) {
    static D3D12_INPUT_ELEMENT_DESC inputs[COUNT(formats) + 2];     // They outlive the cell: the known pipelines point to them.
    const UINT form = vertex_form(c);
    D3D12_GRAPHICS_PIPELINE_STATE_DESC d;
    pipeline_of(c, &d);
    if (c->kind != W_index) {
        const UINT slot = c->step ? COUNT(formats) + c->step - 1 : form;
        inputs[slot] = (D3D12_INPUT_ELEMENT_DESC){"IN", 0, form, 0, 4, c->step ? D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA :
                                                  D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, c->step};
        d.InputLayout = (D3D12_INPUT_LAYOUT_DESC){inputs + slot, 1};
        d.VS = program(c->step ? CODE(instanced_vs) : PICK(taken, vs, as_of(form)));
        d.PS = program(PICK(fetched, ps, as_of(form)));
        c->note[0] = results(c, 16 * (3 * DOTS + c->startindex));
    }
    if (make_image(c, c->image, c->rt[0], shape_of(c->rt[0], W_2D, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, 0), NULL, 0) &&
        make_buffer(c, c->image + 1, DXGI_FORMAT_R32_UINT, 2048, 0))
        c->pso[0] = graphics(c, 0, &d);
}
static const Value ground = {.f = {8, 9, 10, 11}}, paper = {.f = {.125f, .25f, .5f, 1}}, slant = {.f = {1, 2, 4, 8}};
static UINT chosen(UINT i) { return (7 * i + 3) % PLACES; }     // The triangle that the indices name in turn i.

static void points_record(Cell *c) {
    Image *target = c->image, *m = c->image + 1;
    const View all = {.form = c->rt[0], .dim = W_2D};
    const D3D12_CPU_DESCRIPTOR_HANDLE color = rtv(c, target, &all);
    const UINT64 at = ID3D12Resource_GetGPUVirtualAddress(m->res);
    float places[PLACES][3][4];
    BYTE *data = pour(c, m);
    for (UINT i = 0; i < elements_in(m); ++i)
        ((UINT *)data)[i] = some_word(i);
    for (UINT i = 0; i < PLACES; ++i)
        dot(i, places[i]);
    Now now = {.size = {16, 16, 1}, .at = give(places, sizeof(places)), .to = c->note[0]};
    memcpy(now.value, paper.f, 16);
    memcpy(now.more, slant.f, 16);
    to(c, target, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(c->list, color, ground.f, 0, NULL);
    open_pass(c, 1, &color, NULL, 16, 16);
    if (c->kind != W_index) {
        const Format *f = formats + vertex_form(c);
        const UINT step = vertex_step(c);
        const UINT count = 3 * DOTS + c->startvertex + c->startindex + c->base;
        const D3D12_VERTEX_BUFFER_VIEW v = {at + HEADER, step * (c->kind == W_vertices_past_end ? 3 * CLOSED : count),
                                            c->kind == W_vertices_stride0 ? 0 : step};
        for (UINT i = 0; i < count; ++i) {
            UINT raw[4];
            pattern(f, i, 0, 0, 0, raw);
            memcpy(data + HEADER + i * step + 4, raw, f->bytes);
        }
        to(c, m, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER);
        ID3D12GraphicsCommandList_IASetVertexBuffers(c->list, 0, 1, &v);
        ID3D12GraphicsCommandList_SetPipelineState(c->list, c->pso[0]);
        ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(c->list, 0, sizeof(now) / 4, &now, 0);
        ID3D12GraphicsCommandList_IASetPrimitiveTopology(c->list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        if (c->startindex) {
            UINT indices[3 * (DOTS + 1)];
            for (UINT i = 0; i < COUNT(indices); ++i)
                indices[i] = i;
            const D3D12_INDEX_BUFFER_VIEW index = {ID3D12Resource_GetGPUVirtualAddress(upload) + give(indices, sizeof(indices)),
                                                   sizeof(indices), DXGI_FORMAT_R32_UINT};
            ID3D12GraphicsCommandList_IASetIndexBuffer(c->list, &index);
            ID3D12GraphicsCommandList_DrawIndexedInstanced(c->list, 3 * DOTS, 1, c->startindex, (INT)c->base, 0);
        } else
            ID3D12GraphicsCommandList_DrawInstanced(c->list, c->step ? 3 : 3 * DOTS, c->step ? DOTS : 1, c->startvertex, c->startinstance);
        return;
    }
    const UINT bytes = formats[c->view].bytes;
    const D3D12_INDEX_BUFFER_VIEW v = {at + c->at, bytes * 3 * DOTS, c->view};
    for (UINT i = 0; i < 3 * DOTS; ++i) {
        const UINT index = 3 * chosen(i / 3) + i % 3;
        memcpy(data + c->at + i * bytes, &index, bytes);
    }
    to(c, m, D3D12_RESOURCE_STATE_INDEX_BUFFER);
    ID3D12GraphicsCommandList_IASetIndexBuffer(c->list, &v);
    ID3D12GraphicsCommandList_SetPipelineState(c->list, c->pso[0]);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(c->list, 0, sizeof(now) / 4, &now, 0);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(c->list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_DrawIndexedInstanced(c->list, 3 * DOTS, 1, 0, 0, 0);
    bring(c, target);
}
static void points_check(Cell *c) {
    Image *target = c->image;
    const Format *f = formats + vertex_form(c);
    Check k;
    if (!open_check(&k, c, W_fetch, c->kind == W_index ? blocks_in(target) : DOTS))
        return;
    for (UINT i = 0; c->kind != W_index && i < DOTS; ++i) {     // A pixel gets what the first vertex of its triangle has.
        Value want = {{0}};                         // Behind the end every component of the format is zero.
        float slack[4] = {0};
        // Vertex ID includes the index but excludes the base. Instance ID starts at zero.
        const UINT id = 3 * i + c->startindex;
        const UINT row = c->step ? c->startinstance + i / c->step : id + c->base + c->startvertex;
        if (c->kind != W_vertices_past_end || i < CLOSED)
            texel(f, c->kind == W_vertices_stride0 ? 0 : row, 0, 0, 0, &want, slack);
        like(&k, (UINT[5]){id}, f, answer(c->note[0]) + 4 * id, &want, slack);
    }
    if (c->kind == W_index) {
        UINT at[5] = {0};
        do {
            UINT is[4], raw[4], hit = 0;
            Value want = ground;
            for (UINT i = 0; i < DOTS; ++i) {
                const UINT place = chosen(i);
                hit |= at[0] == place % 16 && at[1] == place / 16 * 5 + 2;
            }
            for (UINT n = 0; hit && n < 4; ++n)
                want.f[n] = paper.f[n] + slant.f[n] * (float)at[n & 1];
            encode(target->f, &want, raw);
            texel_of(target, at[0], at[1], 0, 0, is);
            same(&k, at, is, raw, NULL, 4);
        } while (advance(target, at));
    }
    close_check(&k, c);
}

// ---- The group

static const struct { UINT kind; Work work; } buffer_kinds[] = {
    {W_written, {NULL, change_make, change_record, change_check}}, {W_atomic, {NULL, change_make, change_record, change_check}},
    {W_root_srv, {NULL, root_make, root_record, root_check}}, {W_root_uav, {NULL, root_make, root_record, root_check}},
    {W_root_cbv, {NULL, root_make, root_record, root_check}}, {W_counter, {NULL, counter_make, counter_record, counter_check}},
    {W_vertex, {NULL, points_make, points_record, points_check}}, {W_index, {NULL, points_make, points_record, points_check}},
    {W_vertices_past_end, {NULL, points_make, points_record, points_check}},
    {W_vertices_stride0, {NULL, points_make, points_record, points_check}},
    {0, {NULL, look_make, look_record, look_check}}};
static const Work *buffer_work(const Cell *c) {
    UINT i = 0;
    while (buffer_kinds[i].kind && buffer_kinds[i].kind != c->kind)
        ++i;
    return &buffer_kinds[i].work;
}
static void buffer_make(Cell *c) { buffer_work(c)->make(c); }
static void buffer_record(Cell *c) { buffer_work(c)->record(c); }
static void buffer_check(Cell *c) { buffer_work(c)->check(c); }

static const Work buffer_works[] = {{NULL, buffer_make, buffer_record, buffer_check}};
GROUP(buffer);
#undef LAST_GROUP
#define LAST_GROUP &group_buffer
