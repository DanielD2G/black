#pragma once

// The shader stages, render pass and fragment interface stay together. They
// can be reused when only a vertex stride changes. Keeping both shader halves
// together also works without independent interpolation decoration.
typedef struct Link12 {
    struct Link12 *next;
    VkPipelineLayout layout;
    VkPipeline parts[2], fast;
    _Atomic(VkPipeline) optimized;
    atomic_uint refs;
    int shared;
} Link12;

static void release_link12(Gpu *g, Link12 *link) {
    if (atomic_fetch_sub_explicit(&link->refs, 1, memory_order_acq_rel) != 1)
        return;
    vkDestroyPipeline(g->device, link->fast, NULL);
    vkDestroyPipeline(g->device, atomic_load(&link->optimized), NULL);
    vkDestroyPipeline(g->device, link->parts[0], NULL);
    if (!link->shared)
        vkDestroyPipeline(g->device, link->parts[1], NULL);
    free(link);
}

static void free_variant_pipeline12(Gpu *g, Variant *v) {
    if (v->link)
        release_link12(g, v->link);
    else
        vkDestroyPipeline(g->device, v->pipeline, NULL);
}

// BLACK_GPU_STATS: the bound pipeline is still the unoptimized library link.
static int fast_link12(const Variant *v, VkPipeline bound) {
    return v->link && bound == v->link->fast;
}

// Only the recording lane updates active pipelines. Recorded command buffers
// may retain the fast executable until their last fence, just like the variant.
static void promote_variant12(Variant *v) {
    if (v->link && v->pipeline == v->link->fast) {
        VkPipeline ready = atomic_load_explicit(&v->link->optimized, memory_order_acquire);
        if (ready)
            v->pipeline = ready;
    }
}

static VkResult link_graphics12(Gpu *g, const Link12 *job, VkPipelineCreateFlags flags, VkPipeline *out) {
    VkPipelineLibraryCreateInfoKHR libraries = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_LIBRARY_CREATE_INFO_KHR,
        .libraryCount = 2, .pLibraries = job->parts};
    VkGraphicsPipelineCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
        .pNext = &libraries, .flags = flags, .layout = job->layout, .basePipelineIndex = -1};
    return vkCreateGraphicsPipelines(g->device, g->cache12, 1, &info, NULL, out);
}

static VkResult libraries12(Gpu *g, Link12 *job, const VkGraphicsPipelineCreateInfo *info,
                            _Atomic(VkPipeline) *shared) {
    VkGraphicsPipelineLibraryCreateInfoEXT part = {
        .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_LIBRARY_CREATE_INFO_EXT,
        .flags = VK_GRAPHICS_PIPELINE_LIBRARY_VERTEX_INPUT_INTERFACE_BIT_EXT};
    VkGraphicsPipelineCreateInfo input = {
        .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &part,
        .flags = VK_PIPELINE_CREATE_LIBRARY_BIT_KHR |
                 VK_PIPELINE_CREATE_RETAIN_LINK_TIME_OPTIMIZATION_INFO_BIT_EXT,
        .pVertexInputState = info->pVertexInputState,
        .pInputAssemblyState = info->pInputAssemblyState,
        // The topology is set for each draw, and only this part can say so.
        .pDynamicState = info->pDynamicState, .basePipelineIndex = -1};
    CHECK(vkCreateGraphicsPipelines(g->device, g->cache12, 1, &input, NULL, &job->parts[0]));
    VkPipeline shaders = shared ? atomic_load_explicit(shared, memory_order_acquire) : VK_NULL_HANDLE;
    if (!shaders) {
        part.flags = VK_GRAPHICS_PIPELINE_LIBRARY_PRE_RASTERIZATION_SHADERS_BIT_EXT |
                     VK_GRAPHICS_PIPELINE_LIBRARY_FRAGMENT_SHADER_BIT_EXT |
                     VK_GRAPHICS_PIPELINE_LIBRARY_FRAGMENT_OUTPUT_INTERFACE_BIT_EXT;
        part.pNext = info->pNext;
        VkGraphicsPipelineCreateInfo stages = *info;
        stages.pNext = &part;
        stages.flags = input.flags;
        stages.pVertexInputState = NULL;
        stages.pInputAssemblyState = NULL;
        CHECK(vkCreateGraphicsPipelines(g->device, g->cache12, 1, &stages, NULL, &shaders));
        if (shared) {
            VkPipeline empty = VK_NULL_HANDLE;
            if (!atomic_compare_exchange_strong(shared, &empty, shaders)) {
                vkDestroyPipeline(g->device, shaders, NULL);
                shaders = empty;
            }
        }
    }
    job->shared = !!shared;
    job->parts[1] = shaders;
    job->layout = info->layout;
    return link_graphics12(g, job, 0, &job->fast);
}

// The queue owns its own reference. Fixed-register shaders can be retired
// while the optimizer is running. Their layouts live until device shutdown.
// A working stage library rules out a blanket failure for this device.
// Shared libraries are built by workers and never participate in this test.
enum { FIXED_FAILURE_LIMIT = 4 };

static VkResult graphics_executable12(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info,
                                      _Atomic(VkPipeline) *shared) {
    Compiler12 *c = g->compiler12;
    v->link = NULL;
    int failed_stages = 0;
    VkResult full = VK_SUCCESS;
    if (!shared && c && c->fixed_failures == FIXED_FAILURE_LIMIT) {
        full = vkCreateGraphicsPipelines(g->device, g->cache12, 1, info, NULL, &v->pipeline);
        if (full == VK_SUCCESS || full == VK_ERROR_DEVICE_LOST) {
            ++c->fixed_skipped;
            return full;
        }
        // Another variant may still work with libraries. Give it the original
        // path once, without submitting the same monolithic build twice.
        c->fixed_failures = 0;
    }
    if (g->graphics_library12 && c && c->count) {
        Link12 *link = calloc(1, sizeof(*link));
        if (link) {
            atomic_init(&link->refs, 1);
            atomic_init(&link->optimized, VK_NULL_HANDLE);
            VkResult rc = libraries12(g, link, info, shared);
            if (!shared && link->parts[1]) {
                c->fixed_stages = 1;
                c->fixed_failures = 0;
            }
            failed_stages = rc == VK_ERROR_UNKNOWN && link->parts[0] && !link->parts[1];
            if (rc == VK_SUCCESS) {
                v->link = link;
                v->pipeline = link->fast;
                atomic_fetch_add_explicit(&link->refs, 1, memory_order_relaxed);
                pthread_mutex_lock(&c->lock);
                if (c->last)
                    c->last->next = link;
                else
                    c->first = link;
                c->last = link;
                pthread_cond_signal(&c->work);
                pthread_mutex_unlock(&c->lock);
                return VK_SUCCESS;
            }
            release_link12(g, link);
            if (rc == VK_ERROR_DEVICE_LOST)
                return rc;
        }
    }
    if (full != VK_SUCCESS)
        return full;
    VkResult rc = vkCreateGraphicsPipelines(g->device, g->cache12, 1, info, NULL, &v->pipeline);
    if (!shared && c && !c->fixed_stages) {
        c->fixed_failures = failed_stages && rc == VK_SUCCESS ? c->fixed_failures + 1 : 0;
        if (c->fixed_failures == FIXED_FAILURE_LIMIT)
            c->fixed_cutoff_seen = 1;
    }
    return rc;
}
