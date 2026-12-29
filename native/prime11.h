#pragma once

// D3D11 draws whose depth is laid down before any of their color, so that each
// pixel runs the expensive shader once. BLACK_DEPTH_PRIME11 in prime_device11.h
// selects it, and BLACK_GPU_STATS=1 reports which draws of each pass qualify
// and why the others do not.
//
// Consecutive draws of a pass are held in a run. Some of them are primed: when
// the run ends they are drawn first only for their depth, then every draw of
// the run follows in its order, with the primed ones testing EQUAL and leaving
// the depth alone. Both times a primed draw uses the same pipeline, and its
// pixel shader takes the discard from the same value (dxbc/prime.rs), so it
// covers the same pixels at the same depths. What changes is dynamic state and
// a push constant that ends the shader early.
//
// The final image is the same bit for bit when:
//   - A primed draw is opaque, writes depth and passes on equal depths. All of
//     them compare in one direction and write the same color channels.
//   - Any other draw in the run either does the same with a strict or an equal
//     comparison, or never writes depth and writes no other channel.
//   - The stencil bits that a run writes behave as one more channel. Every draw
//     that writes depth replaces the same bits when it passes, and does not
//     test them. Tests of other bits have the same result all along.
// Call L the last draw that writes depth and passes at a pixel in the original
// order. It passes here as well, and it replaces every channel of the run. So
// whatever a pixel went through before L does not matter, not even the color
// that the first pass may leave. From L on, depth, stencil and color are the
// original ones and each draw does what it did. Where there is no L, no primed
// draw passes the first time either and nothing is different.
//
// The first pass writes the stencil too when that leaves the bits of L, so that
// the second one has nothing to write at all. Then the GPU can drop a hidden
// pixel before its shader, which it cannot while a discard may still decide what
// happens to the stencil. It is so when draws only write the stencil where they
// pass, and those that are not primed either do not write it or compare
// strictly: the first pass leaves the bits of the last primed draw that passes,
// and a strict one behind it no longer passes. If L itself is not primed, it
// passes in the second pass and writes its own.

// What dxbc/prime.rs says about a pixel shader.
enum { SHADER_DISCARD11 = 1, SHADER_DEPTH11 = 2, SHADER_STORE11 = 4, SHADER_GRADIENT11 = 8,
       SHADER_OTHER11 = 16 };

// What decides the pixels of a draw, from dxbc/recipe.rs.
typedef struct Recipe11 {
    struct Recipe11 *next; // For another choice of the constants that it depends on.
    uint64_t hash;
    uint32_t count, operands[][3]; // The kind, the binding or location, and the word.
} Recipe11;

typedef struct Program11 {
    struct Program11 *next;
    uint32_t program, flags, cost, first_cost;
    VkShaderModule split; // The pixel shader that can stop once it knows its discards.
    VkShaderModule alone; // One that does nothing else.
    uint64_t first_hash;  // Of its words. Only for the statistics.
    Recipe11 *recipe;
    struct FadedProgram11 *faded; // See faded11.h.
} Program11;

static int priming11(const Gpu *g) {
    return g->prime11.active;
}

uint32_t black_gpu_prime_wanted11(const Gpu *g) {
    return gpu_gap_enabled || priming11(g);
}

static Program11 *program11(const struct Draw *d, uint32_t program) {
    Program11 *p = d->programs11[program % VARIANT_BUCKETS];
    while (p && p->program != program)
        p = p->next;
    return p;
}

static void forget_program11(Gpu *g, struct Draw *d, uint32_t program) {
    Program11 **link = &d->programs11[program % VARIANT_BUCKETS];
    while (*link && (*link)->program != program)
        link = &(*link)->next;
    Program11 *p = *link;
    if (p) {
        *link = p->next;
        vkDestroyShaderModule(g->device, p->split, NULL);
        vkDestroyShaderModule(g->device, p->alone, NULL);
        for (Recipe11 *r = p->recipe, *next; r; r = next) {
            next = r->next;
            free(r);
        }
        free(p->faded);
        free(p);
    }
}

static void free_programs11(Gpu *g, struct Draw *d) {
    for (unsigned i = 0; i < VARIANT_BUCKETS; ++i)
        while (d->programs11[i])
            forget_program11(g, d, d->programs11[i]->program);
}

int black_gpu_program11(Gpu *g, uint32_t program, uint32_t flags, uint32_t cost, uint32_t first_cost,
                        const uint32_t *split, size_t size, const uint32_t *alone, size_t alone_size) {
    if (!g->draw)
        g->draw = calloc(1, sizeof(*g->draw));
    Program11 *p = g->draw ? malloc(sizeof(*p)) : NULL;
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    forget_program11(g, g->draw, program);
    VkShaderModule modules[2] = {VK_NULL_HANDLE, VK_NULL_HANDLE};
    if (size && priming11(g)) {
        VkShaderModuleCreateInfo info[2] = {
            {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = size, .pCode = split},
            {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = alone_size, .pCode = alone}};
        for (unsigned i = 0; i < 2; ++i) {
            VkResult rc = create_shader_module(g, &info[i], &modules[i]);
            if (rc) {
                vkDestroyShaderModule(g->device, modules[0], NULL);
                free(p);
                return rc;
            }
        }
    }
    Program11 **bucket = &g->draw->programs11[program % VARIANT_BUCKETS];
    *p = (Program11){*bucket, program, flags, cost, first_cost, modules[0], modules[1], 0, NULL, NULL};
    for (size_t i = 0; gpu_gap_enabled && i < alone_size / 4; ++i)
        p->first_hash = (p->first_hash ^ alone[i]) * UINT64_C(1099511628211);
    *bucket = p;
    return VK_SUCCESS;
}

// What a draw does to the stencil. Vulkan and this packing agree: KEEP is 0,
// ZERO 1, REPLACE 2, NEVER 0 and ALWAYS 7.
typedef struct {
    uint32_t reads, writes;
    int settles; // Passing leaves bits that do not depend on the previous ones.
    int plain;   // Nothing but passing changes any.
} Stencil11;

static Stencil11 stencil_effect11(uint32_t ops, uint32_t cull, uint32_t masks_ref) {
    Stencil11 s = {.settles = 1, .plain = 1};
    if (!ops)
        return s;
    int touches = 0;
    for (unsigned face = 0; face < 2; ++face, ops >>= 12) {
        if (cull & (face ? VK_CULL_MODE_BACK_BIT : VK_CULL_MODE_FRONT_BIT))
            continue;
        uint32_t fail = ops & 7, depth_fail = (ops >> 3) & 7, pass = (ops >> 6) & 7, test = (ops >> 9) & 7;
        if (test == VK_COMPARE_OP_ALWAYS)
            fail = VK_STENCIL_OP_KEEP;
        else if (test == VK_COMPARE_OP_NEVER)
            depth_fail = pass = VK_STENCIL_OP_KEEP;
        else
            s.reads |= masks_ref & 255;
        touches |= fail | depth_fail | pass;
        s.plain &= fail == VK_STENCIL_OP_KEEP && depth_fail == VK_STENCIL_OP_KEEP;
        s.settles &= pass == VK_STENCIL_OP_ZERO || pass == VK_STENCIL_OP_REPLACE;
    }
    s.writes = touches ? (masks_ref >> 8) & 255 : 0;
    s.settles |= !s.writes;
    s.plain |= !s.writes;
    return s;
}

// The rule, but for the stencil, whose masks are not part of the variant.
// D3D11 queries that count samples or primitives do not exist in this
// translator, so no draw can be inside one.
static uint32_t prime_reasons11(const Gpu *g, const Variant *v) {
    const Program11 *p = program11(g->draw, v->program);
    uint32_t why = 0, op = v->depth & 15;
    if (v->depth <= 1)
        why |= 1u << PRIME_NO_TEST;
    else if (!(v->depth & 16))
        why |= 1u << PRIME_READ_ONLY;
    else if (op == 3 || op == 6)
        why |= 1u << PRIME_FIRST_WINS; // Strict tests keep the first of a tie. EQUAL would keep the last.
    else if (op != 5 && op != 8)
        why |= 1u << PRIME_COMPARE;
    for (unsigned i = 0; i < v->outputs11; ++i) {
        const uint32_t *target = i ? v->more_blends11[i - 1] : v->blend;
        if (target[0] && target[7])
            why |= 1u << PRIME_BLEND;
    }
    if (!v->masks11)
        why |= 1u << PRIME_NO_COLOR;
    if (draw_samples(g) != VK_SAMPLE_COUNT_1_BIT)
        why |= 1u << PRIME_SAMPLES;
    if (v->manual_slots)
        why |= 1u << PRIME_INSTANCES;
    uint32_t flags = p ? p->flags : SHADER_DISCARD11 | SHADER_OTHER11;
    if (flags & SHADER_STORE11 || (v->descriptors && v->descriptors->pixel_store))
        why |= 1u << PRIME_UAV;
    if (flags & SHADER_DEPTH11)
        why |= 1u << PRIME_SV_DEPTH;
    if (flags & SHADER_GRADIENT11)
        why |= 1u << PRIME_DISCARD_GRADIENT;
    if (flags & SHADER_OTHER11)
        why |= 1u << PRIME_DISCARD_OTHER;
    return why;
}

static void count_prime11(const Gpu *g, const Variant *v, uint64_t vertices, uint32_t cull,
                          uint32_t masks_ref) {
    GpuPrime *c = &gpu_draws_open.prime;
    const Program11 *p = program11(g->draw, v->program);
    uint32_t cost = p ? p->cost : 0, why = v->prime11;
    Stencil11 stencil = stencil_effect11(v->stencil, cull, masks_ref);
    if (!stencil.settles)
        why |= 1u << PRIME_STENCIL_OP;
    if (stencil.reads & stencil.writes)
        why |= 1u << PRIME_STENCIL_TEST;
    if (v->stencil) {
        // Seen from the face that is drawn, or the front one.
        uint32_t ops = v->stencil >> (cull & VK_CULL_MODE_FRONT_BIT ? 12 : 0);
        c->stencil_func += ((ops >> 9) & 7) != VK_COMPARE_OP_ALWAYS;
        c->stencil_fail += (ops & 7) != VK_STENCIL_OP_KEEP;
        c->stencil_zfail += ((ops >> 3) & 7) != VK_STENCIL_OP_KEEP;
        c->stencil_pass += ((ops >> 6) & 7) != VK_STENCIL_OP_KEEP;
        c->stencil_replace += ((ops >> 6) & 7) == VK_STENCIL_OP_REPLACE;
        if (c->stencil++) {
            c->stencil_masks += ((c->masks_ref ^ masks_ref) & 0xffff) != 0;
            c->stencil_ref += (c->masks_ref ^ masks_ref) >> 16 != 0;
        }
        c->masks_ref = masks_ref;
        c->stencil_ops = v->stencil;
    }
    ++c->draws;
    c->discard += p && p->flags & SHADER_DISCARD11;
    c->bare += v->bare11;
    c->cost += cost;
    if (cost > c->cost_max)
        c->cost_max = cost;
    if (!why) {
        ++c->eligible;
        c->vertices += vertices;
        c->eligible_cost += cost;
        c->first_cost += p ? p->first_cost : 0;
    }
    for (; why; why &= why - 1)
        ++c->why[__builtin_ctz(why)];
}

// Four bits per color target.
static uint32_t color_masks11(const Variant *v) {
    uint32_t masks = 0;
    for (unsigned i = 0; i < v->outputs11; ++i)
        masks |= ((i ? v->more_blends11[i - 1] : v->blend)[7] & 15) << (4 * i);
    return masks;
}

// The first pass repeats the vertices and what decides the discards. It pays
// when the rest of the shader is long next to that. The numbers are guesses
// about any GPU, in the units of dxbc/prime.rs where a sample is worth 8.
enum { PRIME_SHADER_COST = 64, PRIME_FIRST_RATIO = 4, PRIME_DRAWS = 4, PRIME_VERTEX_COST = 512 };

// Decides the part that a new variant can play in a run. A primed one gets the
// pixel shader that serves both passes. The others keep theirs.
static VkShaderModule classify11(Gpu *g, Variant *v) {
    v->role11 = ROLE_ALONE;
    v->prime11 = v->masks11 = v->bare11 = 0;
    if (!gpu_gap_enabled && !priming11(g))
        return VK_NULL_HANDLE;
    v->masks11 = color_masks11(v);
    uint32_t why = v->prime11 = prime_reasons11(g, v);
    // Without color, a store or a depth of its own, a pixel can only be discarded.
    // With several samples the rest of the shader may still set how often it runs.
    const Program11 *p = program11(g->draw, v->program);
    if (priming11(g) && !v->masks11 && !(why & (1u << PRIME_UAV | 1u << PRIME_SAMPLES)) && p && p->alone) {
        v->bare11 = 1;
        return p->alone;
    }
    uint32_t apart = 1u << PRIME_SAMPLES | 1u << PRIME_UAV | 1u << PRIME_INSTANCES;
    if (!priming11(g) || why & apart)
        return VK_NULL_HANDLE;
    if (!(v->depth & 16)) {
        v->role11 = ROLE_OVERLAY;
        return VK_NULL_HANDLE;
    }
    if (why & (1u << PRIME_COMPARE | 1u << PRIME_BLEND | 1u << PRIME_NO_COLOR))
        return VK_NULL_HANDLE;
    v->role11 = ROLE_WRITER;
    if (why || !p || !p->split ||
        (prime_mode11() == 1 && !v->stencil && (p->cost < PRIME_SHADER_COST || p->first_cost > p->cost / PRIME_FIRST_RATIO)))
        return VK_NULL_HANDLE;
    v->role11 = ROLE_PRIMED;
    v->cost11 = p->cost - p->first_cost;
    return p->split;
}

static int stencil_writes12(uint32_t ops) {
    return ((ops | ops >> 12) & 0x1ff) != 0;
}

static unsigned prime_states11(const Gpu *g, const Variant *v, VkDynamicState *states) {
    unsigned n = 0;
    if (v->role11 != ROLE_PRIMED && !v->sticky11)
        return 0;
    if (v->sticky11)
        states[n++] = VK_DYNAMIC_STATE_DEPTH_TEST_ENABLE_EXT;
    states[n++] = VK_DYNAMIC_STATE_DEPTH_WRITE_ENABLE_EXT;
    states[n++] = VK_DYNAMIC_STATE_DEPTH_COMPARE_OP_EXT;
    if (v->stencil || v->sticky11) {
        states[n++] = VK_DYNAMIC_STATE_STENCIL_TEST_ENABLE_EXT;
        states[n++] = VK_DYNAMIC_STATE_STENCIL_OP_EXT;
    }
    if (v->role11 != ROLE_PRIMED)
        return n;
    if (g->prime11.color == COLOR_ENABLE11)
        states[n++] = VK_DYNAMIC_STATE_COLOR_WRITE_ENABLE_EXT;
    else if (g->prime11.color == COLOR_MASK11)
        states[n++] = VK_DYNAMIC_STATE_COLOR_WRITE_MASK_EXT;
    return n;
}

// The first pass of a primed draw with nothing but its discards. The shader that
// serves both passes can do it too, but it takes the GPU much longer to start.
static VkResult first_pipeline11(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info) {
    VkPipelineShaderStageCreateInfo stages[2] = {info->pStages[0], info->pStages[1]};
    stages[1].module = program11(g->draw, v->program)->alone;
    VkPipelineColorBlendAttachmentState writes[MAX_COLORS11] = {0};
    VkPipelineColorBlendStateCreateInfo blend = *info->pColorBlendState;
    blend.pAttachments = writes;
    VkDynamicState states[16];
    VkPipelineDynamicStateCreateInfo dynamic = *info->pDynamicState;
    dynamic.pDynamicStates = states;
    dynamic.dynamicStateCount = 0;
    for (uint32_t i = 0; i < info->pDynamicState->dynamicStateCount; ++i) {
        VkDynamicState state = info->pDynamicState->pDynamicStates[i];
        if (state != VK_DYNAMIC_STATE_COLOR_WRITE_ENABLE_EXT && state != VK_DYNAMIC_STATE_COLOR_WRITE_MASK_EXT)
            states[dynamic.dynamicStateCount++] = state;
    }
    VkGraphicsPipelineCreateInfo first = *info;
    first.pStages = stages;
    first.pColorBlendState = &blend;
    first.pDynamicState = &dynamic;
    return vkCreateGraphicsPipelines(g->device, g->cache12, 1, &first, NULL, &v->first11);
}

// The part of a primed draw. The stencil goes with the depth or with the color.
typedef enum { DRAW_WHOLE11, DRAW_DEPTH11, DRAW_COLOR_STENCIL11, DRAW_DEPTH_STENCIL11, DRAW_COLOR11 } DrawPart11;

static int first_part11(DrawPart11 part) {
    return part == DRAW_DEPTH11 || part == DRAW_DEPTH_STENCIL11;
}

static int writes_stencil11(DrawPart11 part) {
    return part != DRAW_DEPTH11 && part != DRAW_COLOR11;
}

// Off when it would neither test nor write. One that does not write keeps the
// bits in every case, which says more to a driver than an empty mask.
static void use_stencil11(const PrimeDevice11 *p, VkCommandBuffer cmd, uint32_t ops, int writes) {
    int always = ((ops >> 9) & 7) == VK_COMPARE_OP_ALWAYS && ((ops >> 21) & 7) == VK_COMPARE_OP_ALWAYS;
    set_stencil_test12(p->stencil_test, cmd, ops && (writes || !always));
    for (unsigned face = 0; face < 2; ++face, ops >>= 12) {
        uint32_t kept = writes ? ops : 0;
        set_stencil_op12(p->stencil_op, cmd, face ? VK_STENCIL_FACE_BACK_BIT : VK_STENCIL_FACE_FRONT_BIT, kept & 7,
                         (kept >> 6) & 7, (kept >> 3) & 7, (ops >> 9) & 7);
    }
}

// Sets what tells apart the passes of a primed pipeline.
static void use_part11(const Gpu *g, VkCommandBuffer cmd, const Variant *v, DrawPart11 part) {
    const PrimeDevice11 *p = &g->prime11;
    uint32_t first = first_part11(part), color = part != DRAW_WHOLE11 && !first;
    if (v->sticky11)
        set_depth_test12(p->depth_test, cmd, v->depth > 1);
    set_depth_write12(p->depth_write, cmd, !color && v->depth & 16);
    // Nothing is nearer than what the first pass left, so its own comparison says the same as EQUAL.
    set_depth_compare12(p->depth_compare, cmd, color && !trial_off12(TRIAL_EQUAL11) ? VK_COMPARE_OP_EQUAL
                             : v->depth > 1 ? (VkCompareOp)((v->depth & 15) - 2) : VK_COMPARE_OP_ALWAYS);
    if (v->stencil || v->sticky11)
        use_stencil11(p, cmd, v->stencil, writes_stencil11(part));
    if (v->role11 != ROLE_PRIMED)
        return;
    VkPipelineLayout layout = v->descriptors ? v->descriptors->pipeline : g->draw->layout;
    vkCmdPushConstants(cmd, layout, VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(first), &first);
    if (first && v->first11)
        return; // That pipeline has no color to turn off, and it is not a dynamic state of it.
    if (p->color == COLOR_ENABLE11) {
        VkBool32 on[MAX_COLORS11];
        for (unsigned i = 0; i < v->outputs11; ++i)
            on[i] = !first;
        set_color_enables12(p->color_enable, cmd, v->outputs11, on);
    } else if (p->color == COLOR_MASK11) {
        VkColorComponentFlags masks[MAX_COLORS11];
        for (unsigned i = 0; i < v->outputs11; ++i)
            masks[i] = first ? 0 : (v->masks11 >> (4 * i)) & 15;
        set_color_masks12(p->color_mask, cmd, v->outputs11, masks);
    }
}
