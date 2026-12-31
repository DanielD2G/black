#pragma once
// Some games draw a scene twice: first only its depth, for effects that read
// it, and then its color with a depth buffer that starts empty. Here the second
// pass starts from a copy of the first depth instead, so the GPU drops a hidden
// pixel before its shader. BLACK_DEPTH_SEED11 selects it:
//   0  never.
//   1  passes with many draws. The default.
//   2  every pass where it is exact, for tests.
//   3  as 1, but only half of the time with BLACK_GPU_STATS=1, to weigh it.
//
// Call P the first pass and Q the second one. The final image is the same bit
// for bit when:
//   - Both clear the depth to the same value and compare in one direction.
//   - Every draw of P that writes depth has the same signature as one in the
//     first run of Q. The signature is everything that decides which pixels a
//     draw covers and how deep they are: its recipe (dxbc/recipe.rs), what is
//     bound for it, its vertices and its fixed state.
//   - That run follows the rule of prime11.h: its draws are opaque, write the
//     same color channels and the same bits of the stencil. The draws with a
//     signature pass on equal depths and do not test the stencil.
// At any pixel the depth that P leaves is one that some draw of Q reaches as
// well, so it is never nearer than the last one, L, which wrote the depth and
// the color at the end of the run. L passes here too, and it replaces what came
// before. From L on, everything is as it was.
//
// When a few draws of P have no equal in Q, their triangles are drawn once more
// over the copy, without a pixel shader and with the depth of the clear. That
// takes away all that they could have left, and maybe more, which is only time.
//
// Whether P is all there is only known when the run ends. So Q loads its depth
// from the start, and a short buffer before it, which is recorded after it,
// either copies the one of P or clears it.
enum { SOURCES11 = 4, SEEDS11 = 2048, SEED_SLOTS11 = 2 * SEEDS11, HABITS11 = 64,
       SEED_DRAWS11 = SPLIT_DRAWS11, HOLES11 = 64, HOLE_IMAGES11 = 4, NEW_HOLES11 = 2,
       VERTEX_BINDINGS11 = 160, PROBE_PASSES11 = 400, PROBE_PERIOD11 = 8192, SEED_WAIT11 = 64 };

static int seed_mode11(void) {
    static int mode = -1;
    if (mode < 0) {
        const char *flag = getenv("BLACK_DEPTH_SEED11");
        mode = flag && *flag >= '0' && *flag <= '3' && !flag[1] ? *flag - '0' : 1;
    }
    return mode;
}

static int seeding11(const Gpu *g) {
    return seed_mode11() && priming11(g) && prime_mode11() != 3;
}

// Where a pipeline finds the operands of its recipe.
typedef struct Place11 {
    struct Place11 *next; // Of another recipe for the same program.
    uint64_t base; // The recipe and the fixed state.
    uint32_t count;
    struct { uint8_t kind, slot; uint16_t word; } at[];
} Place11;

// The recipe only holds with a constant that is zero, or that is not.
enum { PLACE_VALUE11 = 1, PLACE_WHOLE11, PLACE_OBJECT11, PLACE_ATTRIBUTE11, PLACE_ZERO11, PLACE_OTHER11 };

// A draw that writes the depth.
typedef struct {
    uint64_t sign, at; // Its place in the ring.
    const Place11 *place;
    // The images that its vertex shader may read. They must be as they were.
    struct { uint32_t id; uint64_t serial, changed; } images[HOLE_IMAGES11];
    uint32_t image_count;
} Left11;

// The depth that a pass left.
typedef struct {
    PassKey11 pass;
    uint32_t id, draws, distinct;
    uint64_t serial, changed, used;
    int greater;
    float clear;
    uint64_t signs[SEED_SLOTS11]; // Open addressing, zero is free.
    uint32_t hits[SEED_SLOTS11];  // The last pass that repeated each one.
    uint64_t batch;
    int kept; // Its draws are still in the ring. A pass that is recorded in place gives its room back.
    Left11 left[SEEDS11];
} Source11;

// What a pass was good for the last times, by its name. Those on the same images may
// have nothing in common: what comes before a scene has no use for its depth.
typedef struct {
    PassKey11 pass;
    uint64_t used;
    unsigned source, target, wait, misses;
} Habit11;

struct Seed11 {
    uint64_t clock, probed;
    unsigned probe;
    Source11 sources[SOURCES11], *building; // What this pass may become.
    Habit11 habits[HABITS11];
    // The open pass, as one that repeats another.
    Source11 *from;
    PassKey11 pass;
    uint32_t stamp, found, stencil, masks;
    uint64_t cost;
    int began, cut, greater, whole;
    uint32_t hole_count;
    uint64_t holes[HOLES11]; // Draws of the source that this pass lacks, by their place in the ring.
    // When it loads the depth already.
    int loads, slot;
    TrialMark11 trial;
    uint32_t target;
    VkClearDepthStencilValue clear;
    VkImageAspectFlags aspects;
};

static uint64_t sign_words11(uint64_t h, const void *words, size_t bytes) {
    uint32_t w;
    for (size_t i = 0; i < bytes; i += 4) {
        memcpy(&w, (const uint8_t *)words + i, 4);
        h = sign_mix11(h, w);
    }
    return h;
}

int black_gpu_recipe11(Gpu *g, uint32_t program, uint64_t hash, const uint32_t (*operands)[3], uint32_t count) {
    Program11 *p = g->draw ? program11(g->draw, program) : NULL;
    if (!p || !count || !seed_mode11())
        return VK_SUCCESS;
    size_t size = count * sizeof(*operands);
    for (const Recipe11 *old = p->recipe; old; old = old->next)
        if (old->hash == hash && old->count == count && !memcmp(old->operands, operands, size))
            return VK_SUCCESS;
    Recipe11 *r = malloc(sizeof(*r) + size);
    if (!r)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    r->hash = hash;
    r->count = count;
    memcpy(r->operands, operands, size);
    r->next = p->recipe;
    p->recipe = r;
    return VK_SUCCESS;
}

static void free_places11(Place11 *all) {
    for (Place11 *next; all; all = next) {
        next = all->next;
        free(all);
    }
}

static Place11 *place_one11(const Variant *v, const Recipe11 *r, const Attribute *attrs, uint32_t count) {
    Place11 *out = malloc(sizeof(*out) + r->count * sizeof(*out->at));
    if (!out)
        return NULL;
    uint64_t h = sign_mix11(r->hash, v->lines);
    h = sign_mix11(h, v->depth_clamp);
    h = sign_mix11(h, (uint32_t)v->bias);
    h = sign_words11(h, &v->slope, 4);
    h = sign_words11(h, &v->bias_clamp, 4);
    out->count = r->count;
    for (uint32_t i = 0; i < r->count; ++i) {
        const uint32_t *o = r->operands[i];
        uint32_t at = 0, end = 0;
        if (o[0] == PLACE_ATTRIBUTE11) {
            for (end = count; at < end && attrs[at].location != o[1];)
                ++at;
            if (at < end) {
                const Attribute *a = &attrs[at];
                h = sign_mix11(h, (uint64_t)a->format << 32 | a->offset);
                h = sign_mix11(h, (uint64_t)a->rate << 32 | v->strides[a->slot]);
                // Only the buffers of the slots in use follow a draw, in order.
                at = (uint32_t)__builtin_popcount(v->slots & ((1u << a->slot) - 1));
                end = at + 1;
            }
        } else if (v->descriptors) {
            const DescriptorLayout *l = v->descriptors;
            for (end = l->slots; at < end && l->bindings[at].binding != o[1];)
                ++at;
            if (at < end) {
                VkDescriptorType ty = l->bindings[at].descriptorType;
                int uniform = ty == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC;
                if (o[0] != PLACE_OBJECT11 ? !uniform || o[2] > UINT16_MAX
                                           : ty != VK_DESCRIPTOR_TYPE_SAMPLER && ty != VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE)
                    at = end;
            }
        }
        if (at >= end) {
            free(out);
            return NULL;
        }
        out->at[i].kind = (uint8_t)o[0];
        out->at[i].slot = (uint8_t)at;
        out->at[i].word = (uint16_t)o[2];
    }
    out->base = h;
    return out;
}

// Null when a draw with this pipeline cannot be told by its signature.
static Place11 *place_recipe11(Gpu *g, const Variant *v, const Attribute *attrs, uint32_t count) {
    const Program11 *p = program11(g->draw, v->program);
    Place11 *all = NULL;
    if (!p || !seeding11(g) || !(v->depth & 16) || draw_samples(g) != VK_SAMPLE_COUNT_1_BIT)
        return NULL;
    for (const Recipe11 *r = p->recipe; r; r = r->next) {
        Place11 *one = place_one11(v, r, attrs, count);
        if (one) {
            one->next = all;
            all = one;
        }
    }
    return all;
}

static uint64_t changed11(const struct Material *m, const Resource *r) {
    return (r->key.kind == MIP_ALIAS ? &m->objects[r->source] : r)->changed;
}

// Four bytes of a constant buffer. Those after its end read as zero.
static uint32_t constant11(const Resource *r, uint32_t word) {
    uint32_t value = 0, at = word * 4u;
    if (at < r->key.width)
        memcpy(&value, uniform_slice11(r) + at, sizeof(value));
    return value;
}

// The recipe for the constants of this draw.
static const Place11 *chosen11(const struct Material *m, const Place11 *p) {
    for (; p; p = p->next) {
        uint32_t i = 0;
        for (; i < p->count && p->at[i].kind >= PLACE_ZERO11; ++i) {
            const Resource *r = &m->objects[m->bound->ids[p->at[i].slot]];
            if (!r->shadowed)
                return NULL;
            uint32_t value = constant11(r, p->at[i].word);
            // A GPU may take a denormal for a zero or not.
            int holds = p->at[i].kind == PLACE_ZERO11 ? !(value << 1) : (value & 0x7f800000) != 0;
            if (!holds)
                break;
        }
        if (i == p->count || p->at[i].kind < PLACE_ZERO11)
            return p;
    }
    return NULL;
}

static uint64_t sign_buffer11(Gpu *g, uint64_t h, const Bound *b, uint32_t id) {
    const GeometryBuffer *buffer = geometry_buffer(g, id);
    if (!buffer)
        return 0;
    h = sign_mix11(h, (uint64_t)(uintptr_t)b->buffer);
    h = sign_mix11(h, b->offset);
    return sign_mix11(h, buffer->content);
}

// A program that batches its meshes writes the same ones again for each pass, in
// another place. What it writes itself therefore counts by its values, which the
// check of this draw has just read. Its vertices are [low, last], if known.
static uint64_t sign_indices11(Gpu *g, uint64_t h, const DrawOp11 *d, const Index *index, uint32_t *low,
                               uint32_t *last) {
    const GeometryBuffer *b = geometry_buffer(g, index->id);
    if (!b)
        return 0;
    uint32_t width = d->format == 57 ? 2 : 4, start = index->offset + d->first * width;
    const IndexRange *r = index_range(g, b, start, d->count, width);
    if (r->version != b->version || r->start != start || r->count != d->count || r->width != width)
        return sign_buffer11(g, sign_mix11(h, d->first), &d->indices, index->id);
    *low = r->min + (uint32_t)d->base;
    *last = r->max + (uint32_t)d->base;
    return sign_mix11(h, r->content);
}

static uint64_t sign_vertices11(Gpu *g, uint64_t h, const DrawOp11 *d, const Stream *streams, unsigned slot,
                                uint32_t low, uint32_t last) {
    const Stream *s = &streams[slot];
    const Variant *v = d->variant;
    const GeometryBuffer *b = geometry_buffer(g, s->id);
    const uint8_t *data = b && b->mirror ? b->mirror->shadow :
        b && b->page->chunk && b->page->chunk->guest ? b->page->storage.mapped : NULL;
    if (!data || v->rates[slot] || low > last)
        return sign_buffer11(g, h, &d->vertices[__builtin_popcount(v->slots & ((1u << slot) - 1))], s->id);
    uint64_t start = s->offset + (uint64_t)low * s->stride;
    uint64_t end = s->offset + (uint64_t)last * s->stride + v->widths[slot];
    return end > b->size ? 0 : sign_bytes11(sign_mix11(h, end - start), data + start, end - start);
}

// Everything that decides the pixels and the depths of a draw, or zero.
static uint64_t sign11(Gpu *g, const DrawOp11 *d, const Stream *streams, const Index *index) {
    const Variant *v = d->variant;
    const struct Material *m = g->material;
    const Place11 *p = chosen11(m, v->place11);
    if (!p)
        return 0;
    uint64_t h = sign_mix11(p->base, (uint64_t)(index ? 0 : d->first) << 32 | d->count);
    h = sign_mix11(h, (uint64_t)d->instances << 32 | d->instance);
    h = sign_mix11(h, (uint64_t)d->cull << 40 | (uint64_t)d->ccw << 32 | (uint32_t)d->base);
    h = sign_mix11(h, d->format);
    h = sign_words11(h, d->viewport, sizeof(d->viewport));
    h = sign_words11(h, &d->scissor, sizeof(d->scissor));
    uint32_t low = 1, last = 0;
    if (!index)
        low = d->first, last = d->first + d->count - 1;
    else if (!(h = sign_indices11(g, h, d, index, &low, &last)))
        return 0;
    uint32_t slots[STREAMS], n = 0, signed11 = 0;
    for (uint32_t mask = v->slots; mask; mask &= mask - 1)
        slots[n++] = __builtin_ctz(mask);
    for (uint32_t i = 0; i < p->count; ++i) {
        unsigned slot = p->at[i].slot, kind = p->at[i].kind;
        if (kind == PLACE_ATTRIBUTE11) {
            h = sign_mix11(h, slot);
            if (!(signed11 & 1u << slot) && !(h = sign_vertices11(g, h, d, streams, slots[slot], low, last)))
                return 0;
            signed11 |= 1u << slot;
            continue;
        }
        if (kind >= PLACE_ZERO11)
            continue;
        const Resource *r = &m->objects[m->bound->ids[slot]];
        if (kind == PLACE_OBJECT11) {
            if (m->bound->sampled_depth11 & UINT64_C(1) << slot)
                return 0;
            h = sign_mix11(h, (uint64_t)m->bound->ids[slot] << 32 | kind);
            h = sign_mix11(h, r->serial);
            h = sign_mix11(h, changed11(m, r));
            continue;
        }
        if (!r->shadowed)
            return 0;
        h = kind == PLACE_WHOLE11 ? sign_words11(h, uniform_slice11(r), r->key.width)
                                  : sign_mix11(h, constant11(r, p->at[i].word));
    }
    return h ? h : 1;
}

static uint32_t find_sign11(const Source11 *s, uint64_t sign) {
    uint32_t at = (uint32_t)(sign >> 7) % SEED_SLOTS11;
    while (s->signs[at] && s->signs[at] != sign)
        at = (at + 1) % SEED_SLOTS11;
    return at;
}

static Habit11 *habit11(struct Seed11 *s, const PassKey11 *pass) {
    Habit11 *oldest = s->habits;
    for (unsigned i = 0; i < HABITS11; ++i) {
        if (!memcmp(&s->habits[i].pass, pass, sizeof(*pass)))
            return &s->habits[i];
        if (s->habits[i].used < oldest->used)
            oldest = &s->habits[i];
    }
    *oldest = (Habit11){.pass = *pass};
    // New targets come with a new scene.
    if (s->clock - s->probed > 2 * PROBE_PASSES11)
        s->probe = PROBE_PASSES11, s->probed = s->clock;
    return oldest;
}

static int passes_stencil11(uint32_t ops) {
    return !ops || (((ops >> 9) & 7) == VK_COMPARE_OP_ALWAYS && ((ops >> 21) & 7) == VK_COMPARE_OP_ALWAYS);
}

// A pass that ends the first run early may still have shown all of the source.
static void cut_seed11(struct Seed11 *s) {
    if (s->from && !s->cut) {
        s->cut = 1;
        s->whole = s->found == s->from->distinct;
    }
}

// Only close_seed11 pairs the recorded draws with the new depth and batch.
// Never reuse partial signatures with the previous occupant's identity.
static void abandon_source11(struct Seed11 *s) {
    if (s->building)
        s->building->distinct = 0;
    s->building = NULL;
}

// Something other than a draw touches the depth or the color of the open pass.
static void break_seed11(Gpu *g) {
    struct Seed11 *s = g->record11->seed;
    if (s) {
        cut_seed11(s);
        abandon_source11(s);
    }
}

static void build_source11(Gpu *g, struct Seed11 *s, const DrawOp11 *d, uint64_t sign) {
    Source11 *b = s->building;
    const Variant *v = d->variant;
    uint32_t op = v->depth & 15;
    if (!(v->depth & 16))
        return; // It leaves the depth alone.
    int greater = op == 6 || op == 8;
    if (!sign || !(greater || op == 3 || op == 5) || (b->draws && b->greater != greater) ||
        b->draws == SEEDS11 || !passes_stencil11(v->stencil)) {
        abandon_source11(s);
        return;
    }
    b->greater = greater;
    const struct Material *m = g->material;
    Left11 *left = &b->left[b->draws++];
    *left = (Left11){.sign = sign, .at = g->record11->write - d->op.bytes, .place = chosen11(m, v->place11)};
    for (uint32_t i = 0; i < left->place->count; ++i) {
        unsigned slot = left->place->at[i].slot;
        if (left->place->at[i].kind != PLACE_OBJECT11 || v->descriptors->bindings[slot].binding >= VERTEX_BINDINGS11)
            continue;
        if (left->image_count < HOLE_IMAGES11) {
            uint32_t id = m->bound->ids[slot];
            const Resource *r = &m->objects[id];
            left->images[left->image_count].id = id;
            left->images[left->image_count].serial = r->serial;
            left->images[left->image_count].changed = changed11(m, r);
        }
        ++left->image_count;
    }
    uint32_t at = find_sign11(b, sign);
    b->distinct += !b->signs[at];
    b->signs[at] = sign;
}

static void match_source11(Gpu *g, struct Seed11 *s, const DrawOp11 *d, uint64_t sign) {
    const Variant *v = d->variant;
    uint32_t op = v->depth & 15;
    Stencil11 stencil = stencil_effect11(v->stencil, d->cull, d->masks_ref);
    int overlay = v->role11 == ROLE_OVERLAY, greater = op >= 6;
    int steady = overlay || (stencil.settles && !(stencil.reads & stencil.writes));
    if (!s->began && !overlay) {
        s->began = 1;
        s->masks = v->masks11;
        s->stencil = stencil.writes;
        s->greater = greater;
    }
    int color = overlay ? !(v->masks11 & ~s->masks) : v->masks11 == s->masks;
    int bits = overlay ? !(stencil.writes & ~s->stencil) : stencil.writes == s->stencil;
    if (!s->began || v->role11 == ROLE_ALONE || !steady || !color || !bits ||
        !(overlay || greater == s->greater) || s->greater != s->from->greater) {
        cut_seed11(s);
        return;
    }
    const Program11 *p = program11(g->draw, v->program);
    s->cost += p ? p->cost : 0;
    if (!sign || !(op == 5 || op == 8) || overlay || !passes_stencil11(v->stencil))
        return;
    uint32_t at = find_sign11(s->from, sign);
    if (s->from->signs[at] && s->from->hits[at] != s->stamp) {
        s->from->hits[at] = s->stamp;
        ++s->found;
    }
}

static void seed_draw11(Gpu *g, const DrawOp11 *d, const Stream *streams, const Index *index) {
    struct Seed11 *s = g->record11->seed;
    int match = s && s->from && !s->cut;
    if (!s || (!match && !s->building))
        return;
    uint64_t sign = sign11(g, d, streams, index);
    if (s->building)
        build_source11(g, s, d, sign);
    if (match)
        match_source11(g, s, d, sign);
}

// A shader wrote buffers that a draw may read as vertices.
static void forget_sources11(Gpu *g) {
    struct Seed11 *s = g->record11 ? g->record11->seed : NULL;
    for (unsigned i = 0; s && i < SOURCES11; ++i)
        s->sources[i].distinct = 0;
}

// Before a pass opens. Returns whether it is likely to repeat a source.
static int open_seed11(Gpu *g, const Opening11 *o) {
    struct Record11 *q = g->record11;
    if (!seeding11(g))
        return 0;
    if (!q->seed && !(q->seed = calloc(1, sizeof(*q->seed))))
        return 0;
    struct Seed11 *s = q->seed;
    if (!(s->clock++ % PROBE_PERIOD11))
        s->probe = PROBE_PASSES11, s->probed = s->clock;
    int probe = seed_mode11() == 2 || s->probe;
    s->probe -= s->probe != 0;
    s->building = s->from = NULL;
    s->loads = 0;
    s->pass = short_name11(q->pass);
    Resource *depth = depth_resource11(g, g->depth_id11);
    if (!depth || !(o->mask & DEPTH_CLEAR) || g->depth_read11 || o->layout.samples != VK_SAMPLE_COUNT_1_BIT ||
        depth->key.layers != 1 || depth->levels > 1)
        return 0;
    float clear = o->values[o->attachments - 1].depthStencil.depth;
    Habit11 *h = habit11(s, &s->pass);
    h->used = s->clock;
    h->source -= h->source != 0;
    h->wait -= h->wait != 0;
    Source11 *oldest = s->sources;
    for (unsigned i = 0; i < SOURCES11; ++i) {
        Source11 *c = &s->sources[i];
        const Resource *r = c->distinct ? depth_resource11(g, c->id) : NULL;
        int valid = r && r->serial == c->serial && r->changed == c->changed && r != depth;
        if (!valid)
            c->distinct = c->used = 0;
        // The last one that fits is the likely one.
        if (valid && c->clear == clear && r->width == depth->width && r->height == depth->height &&
            r->format == depth->format && (!s->from || c->used > s->from->used))
            s->from = c;
    }
    int hopeful = h->target && !h->wait;
    if (!probe && !hopeful)
        s->from = NULL;
    for (unsigned i = 1; i < SOURCES11; ++i)
        if (oldest == s->from || (&s->sources[i] != s->from && s->sources[i].used < oldest->used))
            oldest = &s->sources[i];
    if (probe || h->source) {
        s->building = oldest;
        memset(oldest->signs, 0, sizeof(oldest->signs));
        memset(oldest->hits, 0, sizeof(oldest->hits));
        oldest->pass = s->pass;
        oldest->draws = oldest->distinct = 0;
        oldest->clear = clear;
    }
    if (!s->from)
        return 0;
    ++s->stamp;
    s->found = s->masks = s->stencil = 0;
    s->cost = 0;
    s->began = s->cut = s->whole = 0;
    s->target = g->depth_id11;
    s->clear = o->values[o->attachments - 1].depthStencil;
    s->aspects = VK_IMAGE_ASPECT_DEPTH_BIT | (o->mask & STENCIL_CLEAR ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    s->aspects &= depth_range11(depth->format).aspectMask;
    if (seed_mode11() == 3 && g->stats.time && g->stats.time->frame / 64 % 2)
        return 0;
    return record_mode11() && (hopeful || seed_mode11() == 2);
}

static void load_seed11(struct Record11 *q, OpenOp11 *op) {
    q->seed->loads = 1;
    q->seed->slot = op->slot;
    q->seed->trial = op->trial;
    op->trial.begun = 1;
}

// Its own depth hides as much for less time, see trial11.h. So nothing looks at the
// draws of these passes until the next probe.
static void rest_seed11(struct Record11 *q) {
    q->seed->from = NULL;
    habit11(q->seed, &q->seed->pass)->target = 0;
}

// The render pass that draws the holes: a depth and nothing else.
static VkResult hole_pass11(Gpu *g, VkFormat format, VkRenderPass *out) {
    unsigned at = 0;
    while (at < HOLE_FORMATS11 && g->hole_passes11[at].pass && g->hole_passes11[at].format != format)
        ++at;
    if (at == HOLE_FORMATS11)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (!g->hole_passes11[at].pass) {
        int stencil = (depth_range11(format).aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT) != 0;
        VkImageLayout layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
        VkAttachmentDescription depth = {.format = format, .samples = VK_SAMPLE_COUNT_1_BIT,
            .loadOp = VK_ATTACHMENT_LOAD_OP_LOAD, .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
            .stencilLoadOp = stencil ? VK_ATTACHMENT_LOAD_OP_LOAD : VK_ATTACHMENT_LOAD_OP_DONT_CARE,
            .stencilStoreOp = stencil ? VK_ATTACHMENT_STORE_OP_STORE : VK_ATTACHMENT_STORE_OP_DONT_CARE,
            .initialLayout = layout, .finalLayout = layout};
        VkAttachmentReference place = {0, layout};
        VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
                                    .pDepthStencilAttachment = &place};
        VkRenderPassCreateInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
            .attachmentCount = 1, .pAttachments = &depth, .subpassCount = 1, .pSubpasses = &sub};
        CHECK(vkCreateRenderPass(g->device, &info, NULL, &g->hole_passes11[at].pass));
        g->hole_passes11[at].format = format;
    }
    *out = g->hole_passes11[at].pass;
    return VK_SUCCESS;
}

// The triangles of a pipeline, wherever they are, at the depth of the viewport.
static VkResult hole_pipeline11(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info) {
    v->hole = HOLE_FAILED11;
    const Resource *depth = depth_resource11(g, g->depth_id11);
    VkRenderPass pass;
    if (!depth)
        return VK_SUCCESS;
    CHECK(hole_pass11(g, depth->format, &pass));
    VkPipelineRasterizationStateCreateInfo raster = *info->pRasterizationState;
    raster.depthBiasEnable = VK_FALSE;
    VkPipelineDepthStencilStateCreateInfo always = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,
        .depthTestEnable = VK_TRUE, .depthWriteEnable = VK_TRUE, .depthCompareOp = VK_COMPARE_OP_ALWAYS};
    VkPipelineColorBlendStateCreateInfo blend = {.sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    VkDynamicState states[4] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR,
                                VK_DYNAMIC_STATE_CULL_MODE_EXT, VK_DYNAMIC_STATE_FRONT_FACE_EXT};
    VkPipelineDynamicStateCreateInfo dynamic = {.sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
        .dynamicStateCount = g->tiles.cull ? 4 : 2, .pDynamicStates = states};
    VkGraphicsPipelineCreateInfo hole = *info;
    hole.pNext = NULL;
    hole.stageCount = 1;
    hole.pRasterizationState = &raster;
    hole.pDepthStencilState = &always;
    hole.pColorBlendState = &blend;
    hole.pDynamicState = &dynamic;
    hole.renderPass = pass;
    if (vkCreateGraphicsPipelines(g->device, g->cache12, 1, &hole, NULL, &v->hole11) == VK_SUCCESS)
        v->hole = HOLE_READY11;
    return VK_SUCCESS;
}

// Whether the draws that the source has of its own can be taken from its depth.
// The first time it asks for their pipelines, and then it is worth to wait.
static int find_holes11(Gpu *g, struct Seed11 *s, int *soon) {
    const Source11 *b = s->from;
    const struct Material *m = g->material;
    const struct Record11 *q = g->record11;
    int ready = 1, asked = 0;
    s->hole_count = 0;
    // Any other depth may not come out of a triangle as it does of a clear.
    if (s->clear.depth != 0 && s->clear.depth != 1)
        return 0;
    if (!s->found || !b->kept || b->batch != g->batch ||
        b->left[0].at < q->overwritten || q->write - b->left[0].at > RING11 / 2)
        return 0;
    for (uint32_t i = 0; i < b->draws; ++i) {
        const Left11 *left = &b->left[i];
        if (b->hits[find_sign11(b, left->sign)] == s->stamp)
            continue;
        Variant *v = (Variant *)((const DrawOp11 *)op11(q, left->at))->variant;
        if (s->hole_count == HOLES11 || left->image_count > HOLE_IMAGES11 || v->hole == HOLE_FAILED11)
            return 0;
        for (uint32_t j = 0; j < left->image_count; ++j) {
            const Resource *r = &m->objects[left->images[j].id];
            if (r->serial != left->images[j].serial || changed11(m, r) != left->images[j].changed)
                return 0;
        }
        if (v->hole != HOLE_READY11) {
            // A few pipelines in each frame, or the player sees it stop.
            if (v->hole == HOLE_NONE11 && (asked++ < NEW_HOLES11 || seed_mode11() == 2))
                v->hole = HOLE_WANTED11;
            ready = 0;
        }
        s->holes[s->hole_count++] = left->at;
    }
    if (seed_mode11() != 2 && s->hole_count * 8 > b->draws)
        return 0;
    *soon = !ready;
    return ready;
}

static VkResult record_holes11(Gpu *g, const struct Seed11 *s, VkCommandBuffer cmd) {
    const Resource *to = &g->material->objects[s->target];
    VkRenderPass pass;
    VkFramebuffer fb;
    CHECK(hole_pass11(g, to->format, &pass));
    CHECK(shared_framebuffer(g, &to->view, 0, to->view, (VkExtent3D){to->width, to->height, 1}, pass, &fb));
    VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO, .renderPass = pass,
                                  .framebuffer = fb, .renderArea = {{0, 0}, {to->width, to->height}}};
    Recorder r = {.cmd = cmd};
    vkCmdBeginRenderPass(cmd, &info, VK_SUBPASS_CONTENTS_INLINE);
    for (uint32_t i = 0; i < s->hole_count; ++i) {
        const DrawOp11 *d = (const DrawOp11 *)op11(g->record11, s->holes[i]);
        _Alignas(DrawOp11) uint8_t copy[sizeof(DrawOp11) + STREAMS * sizeof(Bound) + (MAX_BINDINGS + 2) * 4];
        DrawOp11 *hole = (DrawOp11 *)copy;
        if (d->op.bytes > sizeof(copy))
            return VK_ERROR_INITIALIZATION_FAILED;
        Variant v = *d->variant;
        v.role11 = ROLE_ALONE;
        v.sticky11 = 0;
        v.stencil = v.dynamic_blend = 0;
        v.first11 = VK_NULL_HANDLE;
        memcpy(copy, d, d->op.bytes);
        hole->variant = &v;
        hole->pipeline = v.hole11;
        hole->viewport[4] = hole->viewport[5] = s->clear.depth;
        play_draw11(g, &r, hole, DRAW_WHOLE11);
    }
    vkCmdEndRenderPass(cmd);
    VkMemoryBarrier turn = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT | VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT};
    VkPipelineStageFlags users = VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT | VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT;
    vkCmdPipelineBarrier(cmd, users, users, 0, 1, &turn, 0, NULL, 0, NULL);
    return VK_SUCCESS;
}

// The buffer that runs right before a pass that loads its depth.
static VkResult record_seed11(Gpu *g, struct Seed11 *s, int copies) {
    Splits11 *splits = &g->splits11;
    VkCommandBuffer *cmd = &splits->seeds[s->slot];
    if (!*cmd)
        CHECK(batch_buffer12(g, VK_COMMAND_BUFFER_LEVEL_PRIMARY, cmd));
    VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                     .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    CHECK(vkBeginCommandBuffer(*cmd, &info));
    if (s->trial.pool)
        vkCmdWriteTimestamp(*cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, s->trial.pool, s->trial.first);
    Resource *to = &g->material->objects[s->target], *from = copies ? &g->material->objects[s->from->id] : NULL;
    VkImageLayout attached = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    VkImageMemoryBarrier turn[2] = {
        {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT,
         .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .oldLayout = attached,
         .newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
         .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED, .image = to->image,
         .subresourceRange = depth_range11(to->format)}};
    if (from) {
        turn[1] = turn[0];
        turn[1].dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
        turn[1].oldLayout = from->depth_layout;
        turn[1].newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        turn[1].image = from->image;
    }
    VkPipelineStageFlags users = VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT | VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT;
    VkPipelineStageFlags readers = users | (from ? g->adapter->shader_stages : 0);
    vkCmdPipelineBarrier(*cmd, readers, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1 + !!from, turn);
    if (from) {
        VkImageCopy copy = {.srcSubresource = {s->aspects, 0, 0, 1}, .dstSubresource = {s->aspects, 0, 0, 1},
                            .extent = {to->width, to->height, 1}};
        vkCmdCopyImage(*cmd, from->image, turn[1].newLayout, to->image, turn[0].newLayout, 1, &copy);
        from->referenced = g->batch;
    } else {
        VkImageSubresourceRange range = {VK_IMAGE_ASPECT_DEPTH_BIT, 0, 1, 0, 1};
        vkCmdClearDepthStencilImage(*cmd, to->image, turn[0].newLayout, &s->clear, 1, &range);
    }
    for (unsigned i = 0; i < 2; ++i) {
        VkImageLayout old = turn[i].oldLayout;
        turn[i].oldLayout = turn[i].newLayout;
        turn[i].newLayout = old;
        turn[i].srcAccessMask = i ? 0 : VK_ACCESS_TRANSFER_WRITE_BIT;
        turn[i].dstAccessMask = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT |
                                (i ? VK_ACCESS_SHADER_READ_BIT : VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT);
    }
    vkCmdPipelineBarrier(*cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, readers, 0, 0, NULL, 0, NULL, 1 + !!from, turn);
    if (from && s->hole_count)
        CHECK(record_holes11(g, s, *cmd));
    splits->seeded |= UINT32_C(1) << s->slot;
    return vkEndCommandBuffer(*cmd);
}

// The draws of the pass are known. Nothing moves the depth of the source while
// one is open, so its layout is still the one that the pass will find.
static void close_seed11(Gpu *g) {
    struct Record11 *q = g->record11;
    struct Seed11 *s = q->seed;
    if (!s)
        return;
    unsigned least = seed_mode11() == 2 ? 1 : SEED_DRAWS11;
    int pays = 0;
    if (s->from) {
        cut_seed11(s);
        int soon = 0;
        s->hole_count = 0;
        if (!s->whole && s->began && find_holes11(g, s, &soon))
            s->whole = 1;
        pays = (s->whole || soon) && s->from->draws >= least &&
               (seed_mode11() == 2 || s->cost >= (uint64_t)PRIME_SHADER_COST * q->draws);
        Habit11 *h = habit11(s, &s->pass);
        // When a frame clears the depth of a scene and draws none, the clear goes to
        // what the next one draws first, and the name of the scene with it. So one miss
        // says nothing yet, but two in a row do.
        h->misses = pays ? 0 : h->misses + 1;
        if (h->misses != 1)
            h->target = pays;
        if (s->loads && h->misses > 1)
            h->wait = SEED_WAIT11;
        if (pays)
            habit11(s, &s->from->pass)->source = 16;
    }
    if (s->loads) {
        VkResult rc = record_seed11(g, s, s->whole);
        if (rc)
            g->tiles.error = rc;
        if (!s->whole)
            q->drawn &= ~SEEDED11;
    }
    if (gpu_gap_enabled && s->from) {
        GpuPrime *c = &gpu_draws_open.prime;
        c->seed_draws = s->from->distinct;
        c->seed_found = s->found;
        c->seeded = s->loads ? 1 + s->whole : 0;
        c->seed_holes = s->whole ? s->hole_count : 0;
    }
    Source11 *b = s->building;
    if (b && b->draws >= least) {
        const Resource *r = &g->material->objects[g->depth_id11];
        b->id = g->depth_id11;
        b->serial = r->serial;
        b->changed = r->changed;
        b->used = s->clock;
        b->batch = g->batch;
        b->kept = q->threaded;
    } else if (b) {
        b->distinct = 0;
    }
    s->building = s->from = NULL;
    s->loads = 0;
}
