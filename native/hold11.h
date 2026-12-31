#pragma once

// Writes down the draws of a D3D11 pass and holds the last ones while they may
// form a run. The rule is in prime11.h.

// Leaves in the material what the next draw binds, and keeps it for this batch.
static int settle_material(Gpu *g) {
    struct Material *m = g->material;
    if (!m->bound)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (m->active->kind == DRAW11) {
        // Map/Unmap may rename a bound constant without another SetConstantBuffers.
        // The set only names its buffer. The place in it is a dynamic offset.
        if (m->replaced11 || (m->renamed11 && !m->active->dynamic_count)) {
            uint32_t ids[MAX_BINDINGS];
            memcpy(ids, m->bound->ids, m->active->slots * sizeof(*ids));
            CHECK(black_gpu_bind(g, ids, m->active->slots));
        }
        m->renamed11 = 0;
        for (unsigned i = 0; i < m->active->dynamic_count; ++i)
            m->offsets12[i] = m->objects[m->bound->ids[m->active->dynamic_slots[i]]].uniform_offset;
    }
    m->dirty = 0;
    if (m->kept11 == m->bound && m->settled11 == g->batch)
        return VK_SUCCESS;
    m->bound->batch = g->batch;
    for (uint32_t i = 0; i < m->active->slots; ++i) {
        Resource *r = &m->objects[m->bound->ids[i]];
        r->referenced = g->batch;
        if (r->key.kind == MIP_ALIAS)
            m->objects[r->source].referenced = g->batch;
    }
    m->kept11 = m->bound;
    m->settled11 = g->batch;
    return VK_SUCCESS;
}

static void count_changes11(const Gpu *g, VkPipeline pipeline) {
    static struct { VkPipeline pipeline; const DescriptorLayout *layout; VkDescriptorSet set;
                    uint32_t ids[MAX_BINDINGS], offsets[MAX_BINDINGS]; } last;
    const struct Material *m = g->material;
    const DescriptorLayout *layout = m ? m->active : NULL;
    int first = gpu_draws_open.draws == 1, twin = !first && last.pipeline == pipeline;
    gpu_draws_open.change.pipelines += first || last.pipeline != pipeline;
    last.pipeline = pipeline;
    if (!layout || !m->bound)
        return;
    int same = !first && last.layout == layout;
    if (!same || last.set != m->bound->set) {
        twin = 0;
        ++gpu_draws_open.change.sets;
        for (uint32_t i = 0; i < layout->slots; ++i) {
            VkDescriptorType type = layout->bindings[i].descriptorType;
            int image = type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE;
            gpu_draws_open.change.slots += image;
            if (same && last.ids[i] == m->bound->ids[i])
                continue;
            ++*(image ? &gpu_draws_open.change.images : type == VK_DESCRIPTOR_TYPE_SAMPLER
                ? &gpu_draws_open.change.samplers : &gpu_draws_open.change.buffers);
        }
        memcpy(last.ids, m->bound->ids, layout->slots * sizeof(*last.ids));
    }
    size_t offsets = layout->dynamic_count * sizeof(*last.offsets);
    gpu_draws_open.change.twins += twin && !memcmp(last.offsets, m->offsets12, offsets);
    memcpy(last.offsets, m->offsets12, offsets);
    last.layout = layout;
    last.set = m->bound->set;
}

static void count_draw(Gpu *g, uint64_t vertices, uint32_t masks_ref) {
    const struct Draw *d = g->draw;
    VkPipeline pipeline = draw_pipeline11(g->material, d->active);
    ++gpu_draws_open.draws;
    ++g->stats.profile_draws;
    // The SPIR-V path explicitly clears fixed12 when it binds a D3D12 PSO.
    g->stats.profile_api |= (d->fixed12 || d->spirv12) ? 2u : 1u;
    gpu_draws_open.depth += d->active->depth > 1 || (d->active->depth & 16) || d->active->stencil;
    gpu_draws_open.equal += (d->active->depth & 15) == 4; // D3D numbers EQUAL 3 and Raster adds one.
    gpu_draws_open.writes += (d->active->depth & 16) || d->active->stencil;
    gpu_draws_open.fast += fast_link12(d->active, pipeline);
    gpu_draws_open.vertices += vertices;
    if (!d->fixed12) {
        count_prime11(g, d->active, vertices, d->cull, masks_ref);
        count_changes11(g, pipeline);
    }
    uint32_t pso = d->fixed12 || d->spirv12 ? gpu_pso_bound : d->active->program;
    if (gpu_draws_open.draws == 1 || gpu_draws_open.pso_last != pso)
        ++gpu_draws_open.psos;
    if (gpu_draws_open.draws == 1)
        gpu_draws_open.pso_first = pso;
    gpu_draws_open.pso_last = pso;
}

static int worthwhile11(const struct Draw *d) {
    const Run11 *r = &d->run;
    if (prime_mode11() == 2)
        return 1;
    uint64_t pixels = (uint64_t)d->area.extent.width * d->area.extent.height;
    // Hiding one layer of the area must save more than its vertices cost again.
    return r->primed >= PRIME_DRAWS && r->vertices * PRIME_VERTEX_COST <= pixels * (r->cost / r->primed);
}

// Ends the open run and decides whether its depth goes first.
static void flush_prime11(Gpu *g) {
    struct Draw *d = g->draw;
    if (!d || !d->run.count)
        return;
    Run11 *r = &d->run;
    struct Record11 *q = g->record11;
    int primed = worthwhile11(d);
    if (r->lengthy) {
        if (q->known || (q->known = keep_pass11(&q->memory, &q->pass, g->batch)))
            judge_run11(q->known, q->runs, primed);
        ++q->runs;
    }
    const int first = (q->way & DEPTH_FIRST11) != 0;
    if (primed && prime_mode11() == 1)
        q->offers |= DEPTH_FIRST11;
    primed = primed && first;
    if (r->streamed)
        primed = r->first;
    else
        r->op->primed = primed, r->op->settled = !r->unsettled;
    q->drawn |= primed ? DEPTH_FIRST11 : 0;
    push11(g, END_RUN11, sizeof(Op11));
    if (gpu_gap_enabled) {
        GpuPrime *c = &gpu_draws_open.prime;
        ++c->runs;
        c->held += r->count;
        c->primed += primed ? r->primed : 0;
        c->settled += primed && r->stencil && !r->unsettled ? r->primed : 0;
    }
    int streamed = r->streamed;
    memset(r, 0, sizeof(*r));
    advance11(g);
    if (streamed && q->sent != q->write)
        send11(q);
}

// The other thread can start with a long run before its last draw arrives. What
// is best for the run is only known then, so it does what was best for the same
// run the last time.
static void stream_run11(Gpu *g) {
    struct Record11 *q = g->record11;
    Run11 *r = &g->draw->run;
    if (!record_mode11() || !enough11(q))
        return;
    if (!r->streamed) {
        r->lengthy = 1;
        int worth = q->way & DEPTH_FIRST11 ? run_worth11(q->known, q->runs) : 0;
        if (worth < 0 && record_mode11() == 2)
            worth = worthwhile11(g->draw);
        if (worth < 0 || (!q->threaded && !(q->threaded = split11(g))))
            return;
        r->first = worth;
        r->op->primed = r->first;
        r->op->settled = !r->unsettled;
        r->streamed = 1;
    }
    settle_open11(g, 0);
    send11(q);
}

// Whether the next draw joins a run, which may be a new one.
static int hold11(Gpu *g, uint32_t masks_ref) {
    struct Draw *d = g->draw;
    Run11 *r = &d->run;
    const Variant *v = d->active;
    int greater = (v->depth & 15) >= 6;
    int overlay = v->role11 == ROLE_OVERLAY;
    Stencil11 stencil = stencil_effect11(v->stencil, d->cull, masks_ref);
    // What an overlay does to the stencil may depend on it, like a blend on the color.
    int steady = overlay || (stencil.settles && !(stencil.reads & stencil.writes));
    int strict = (v->depth & 15) == 3 || (v->depth & 15) == 6;
    int settled = !stencil.writes || (stencil.plain && (v->role11 == ROLE_PRIMED || (!overlay && strict)));
    if (r->count) {
        int color = overlay ? !(v->masks11 & ~r->masks) : v->masks11 == r->masks;
        int bits = overlay ? !(stencil.writes & ~r->stencil) : stencil.writes == r->stencil;
        int order = overlay || greater == r->greater;
        int alone = v->role11 == ROLE_ALONE || !steady;
        // Its stencil may be there already.
        bits &= settled || !r->streamed || !r->first || r->unsettled;
        if (alone || !color || !bits || !order || r->count == HELD11 ||
            g->record11->write - r->at > RING11 / 2) {
            if (gpu_gap_enabled)
                ++*(alone ? &gpu_draws_open.prime.cut_alone : !color ? &gpu_draws_open.prime.cut_color
                    : !bits ? &gpu_draws_open.prime.cut_stencil : &gpu_draws_open.prime.cut_order);
            flush_prime11(g);
        }
    }
    if (!r->count) {
        if (v->role11 != ROLE_PRIMED || !steady)
            return 0;
        r->masks = v->masks11;
        r->greater = greater;
        r->stencil = stencil.writes;
        r->op = push11(g, RUN11, sizeof(*r->op));
        r->at = g->record11->write;
    }
    r->unsettled |= !settled;
    return 1;
}

static DrawOp11 *push_draw11(Gpu *g, const float *viewport, const Stream streams[STREAMS], uint32_t first,
                        uint32_t count, const Index *index, const VkRect2D *scissor, uint32_t instances,
                        uint32_t base, uint32_t instance_start, const uint32_t *factors, uint32_t masks_ref) {
    const struct Draw *d = g->draw;
    const struct Material *m = g->material;
    const Variant *v = d->active;
    const DescriptorLayout *layout = m ? m->active : NULL;
    uint32_t offsets = layout ? layout->dynamic_count : 0, slots = __builtin_popcount(v->slots);
    DrawOp11 *op = push11(g, DRAW_OP11, sizeof(*op) + slots * sizeof(Bound) + offsets * sizeof(uint32_t));
    op->variant = v;
    op->pipeline = draw_pipeline11(m, v);
    op->set = layout ? m->bound->set : VK_NULL_HANDLE;
    op->layout = layout ? layout->pipeline : VK_NULL_HANDLE;
    memcpy(op->viewport, viewport, sizeof(op->viewport));
    op->scissor = scissor ? *scissor : d->area;
    if (factors)
        memcpy(op->factors, factors, sizeof(op->factors));
    else
        memset(op->factors, 0, sizeof(op->factors));
    op->cull = d->cull;
    op->ccw = d->ccw;
    op->masks_ref = masks_ref;
    op->first = first;
    op->count = count;
    op->instances = instances;
    op->instance = base;
    op->format = index ? index->format : 0;
    op->base = index ? index->base : 0;
    op->offset_count = offsets;
    if (index)
        op->indices = index_bound(g, index);
    Bound *bound = op->vertices;
    for (uint32_t mask = v->slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        uint32_t element = 0;
        if (v->instance_slots & (1u << i))
            element = instance_start + (v->manual_slots & (1u << i) ? base / v->rates[i] : 0);
        *bound++ = stream_bound(g, streams, i, element);
    }
    if (offsets)
        memcpy(bound, m->offsets12, offsets * sizeof(uint32_t));
    return op;
}

// Whether the draws of a pass repeat those of the last one that had some, in
// order: the same vertices, and the same way to decide the discards.
static void count_repeats11(const Gpu *g, const DrawOp11 *d) {
    enum { REPEATS = 1024 };
    static struct { uint64_t place, first; } last[REPEATS], now[REPEATS];
    static unsigned pushed, before;
    if (gpu_draws_open.draws == 1) {
        if (pushed > 1)
            memcpy(last, now, sizeof(*last) * (before = pushed));
        pushed = 0;
    }
    if (pushed == REPEATS)
        return;
    uint64_t place = UINT64_C(14695981039346656037);
#define MIX(p, n) for (size_t i_ = 0; i_ < (n); ++i_) place = (place ^ ((const uint8_t *)(p))[i_]) * UINT64_C(1099511628211)
    MIX(&d->first, sizeof(d->first));
    MIX(&d->count, sizeof(d->count));
    MIX(&d->instances, sizeof(d->instances));
    MIX(&d->base, sizeof(d->base));
    MIX(&d->cull, sizeof(d->cull));
    MIX(d->viewport, sizeof(d->viewport));
    MIX(&d->scissor, sizeof(d->scissor));
    if (d->format) {
        MIX(&d->indices.buffer, sizeof(d->indices.buffer));
        MIX(&d->indices.offset, sizeof(d->indices.offset));
    }
    if (d->variant->slots) { // The first has the positions. The others vary with the shader.
        MIX(&d->vertices->buffer, sizeof(d->vertices->buffer));
        MIX(&d->vertices->offset, sizeof(d->vertices->offset));
    }
#undef MIX
    const Program11 *p = program11(g->draw, d->variant->program);
    now[pushed].place = place;
    now[pushed].first = p ? p->first_hash : 0;
    if (pushed < before) {
        gpu_draws_open.repeats += last[pushed].place == place;
        gpu_draws_open.repeats_first += last[pushed].place == place && last[pushed].first == now[pushed].first;
    }
    ++pushed;
}

// D3D starts SV_InstanceID at zero. Only the input fetch uses StartInstanceLocation.
// A zero-stride binding broadcasts one element. Split only at boundaries
// where an emulated input changes. firstInstance keeps SV_InstanceID intact.
static uint32_t same_inputs(const Variant *v, uint32_t base, uint32_t instances) {
    uint32_t run = instances - base;
    for (uint32_t mask = v->manual_slots; mask; mask &= mask - 1) {
        uint32_t rate = v->rates[__builtin_ctz(mask)];
        uint32_t left = rate - base % rate;
        if (run > left)
            run = left;
    }
    return run;
}

static int draw11(Gpu *g, const float *viewport, const Stream streams[STREAMS], uint32_t first,
                  uint32_t count, const Index *index, const VkRect2D *scissor, uint32_t instances,
                  uint32_t instance_start, const uint32_t *factors, uint32_t masks_ref) {
    struct Draw *d = g->draw;
    struct Record11 *q = g->record11;
    const Variant *v = d->active;
    struct Material *m = g->material;
    if (m && m->active && (m->dirty || m->settled11 != g->batch))
        CHECK(settle_material(g));
    int held = priming11(g) && prime_mode11() != 3;
    if (held && v->manual_slots && instances > HELD11) {
        // It can take an operation for each instance, more than the ring holds.
        flush_prime11(g);
        held = 0;
    }
    held = held && hold11(g, masks_ref);
    if (gpu_gap_enabled)
        count_draw(g, (uint64_t)count * instances, masks_ref);
    for (uint32_t base = 0, run; base != instances; base += run) {
        run = same_inputs(v, base, instances);
        q->uses |= depth_uses11(v);
        const DrawOp11 *op = push_draw11(g, viewport, streams, first, count, index, scissor, run, base,
                                         instance_start, factors, masks_ref);
        seed_draw11(g, op, streams, index);
        if (gpu_gap_enabled)
            count_repeats11(g, op), dump_draw11(g, op);
        ++q->draws;
        ++q->unsent;
        if (!held)
            advance11(g);
    }
    if (!held)
        return VK_SUCCESS;
    Run11 *r = &d->run;
    ++r->count;
    if (v->role11 == ROLE_PRIMED) {
        ++r->primed;
        r->cost += v->cost11;
        r->vertices += (uint64_t)count * instances;
    }
    stream_run11(g);
    return VK_SUCCESS;
}
