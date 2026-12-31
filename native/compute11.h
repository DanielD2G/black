#pragma once

typedef struct ComputeProgram {
    struct ComputeProgram *next;
    VkPipeline pipeline;
    DescriptorLayout *layout;
    uint32_t program;
} ComputeProgram;

struct Compute11 {
    ComputeProgram *programs[VARIANT_BUCKETS], *retired;
    uint32_t count;
    uint64_t batch;
    VkCommandBuffer cmd;
    VkPipeline bound;
    VkDescriptorSet descriptors;
    uint32_t offsets[MAX_BINDINGS];
    // Ranges written since the last barrier, and whether a draw may have read
    // buffers since the last one.
    // One D3D11.1 dispatch can write all 64 slots, even after a flush.
    VkDescriptorBufferInfo written[MAX_BINDINGS];
    uint32_t writes, reads;
};

static void discard_compute11(Gpu *g, ComputeProgram **list) {
    while (*list) {
        ComputeProgram *item = *list;
        *list = item->next;
        vkDestroyPipeline(g->device, item->pipeline, NULL);
        free(item);
        --g->compute11->count;
    }
}

void black_gpu_retire_compute11(Gpu *g, uint32_t program) {
    struct Compute11 *c = g ? g->compute11 : NULL;
    if (!c)
        return;
    ComputeProgram **link = &c->programs[program % VARIANT_BUCKETS];
    while (*link && (*link)->program != program)
        link = &(*link)->next;
    if (*link) {
        ComputeProgram *item = *link;
        *link = item->next;
        item->next = c->retired;
        c->retired = item;
        if (idle(g))
            discard_compute11(g, &c->retired);
    }
}

static void free_compute11(Gpu *g) {
    struct Compute11 *c = g->compute11;
    if (!c)
        return;
    for (uint32_t i = 0; i < VARIANT_BUCKETS; ++i)
        discard_compute11(g, &c->programs[i]);
    discard_compute11(g, &c->retired);
    free(c);
}

static VkSubgroupFeatureFlags stage_subgroups(const Gpu *g, VkShaderStageFlagBits stage) {
    if (!g->catalog->api11)
        return 0;
    VkPhysicalDeviceProperties basic;
    vkGetPhysicalDeviceProperties(g->physical, &basic);
    if (basic.apiVersion < VK_API_VERSION_1_1)
        return 0;
    VkPhysicalDeviceSubgroupProperties subgroup = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES};
    VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = &subgroup};
    vkGetPhysicalDeviceProperties2(g->physical, &properties);
    black_profile_subgroups(&subgroup);
    if (!(subgroup.supportedStages & stage) ||
        subgroup.subgroupSize < 4 || subgroup.subgroupSize > 128)
        return 0;
    return subgroup.supportedOperations;
}

static int compute_local_size(const Gpu *g, const uint32_t *words,
                              size_t bytes) {
    if (!words || bytes % 4 || bytes < 20 || words[0] != 0x07230203)
        return 0;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    VkSubgroupFeatureFlags required = 0;
    for (size_t i = 5, count = bytes / 4; i < count;) {
        uint32_t length = words[i] >> 16;
        if (!length || length > count - i)
            return 0;
        if ((words[i] & 0xffff) == 10 && length == 9 &&
            !memcmp(words + i + 1, "SPV_KHR_maximal_reconvergence", 30) && !g->maximal)
            return 0;
        // Images without a format in the shader need a feature for each direction.
        if ((words[i] & 0xffff) == 17 && length == 2 &&
            ((words[i + 1] == 55 && !g->typed_load12) || (words[i + 1] == 56 && !g->write_any11)))
            return 0;
        // SPIR-V GroupNonUniform through GroupNonUniformShuffle map to Vulkan feature bits 0-4.
        if ((words[i] & 0xffff) == 17 && length == 2 && words[i + 1] >= 61 && words[i + 1] <= 65)
            required |= 1u << (words[i + 1] - 61);
        // The translator emits one entry point with a literal OpExecutionMode LocalSize.
        if ((words[i] & 0xffff) == 16 && length == 6 && words[i + 2] == 17) {
            uint32_t remaining = limits->maxComputeWorkGroupInvocations;
            for (uint32_t j = 0; j < 3; ++j) {
                uint32_t dim = words[i + 3 + j];
                if (!dim || dim > limits->maxComputeWorkGroupSize[j] || dim > remaining)
                    return 0;
                remaining /= dim;
            }
            return !required || (stage_subgroups(g, VK_SHADER_STAGE_COMPUTE_BIT) & required) == required;
        }
        i += length;
    }
    return 0;
}

int black_gpu_maximal12(const Gpu *g, const uint32_t *words, size_t bytes) {
    return g && g->device && g->maximal && compute_local_size(g, words, bytes);
}

static VkResult fixed_compute12(Gpu *g, const VkComputePipelineCreateInfo *info, VkPipeline *out,
                                const uint32_t *words, size_t bytes);

static int compute_pipeline(Gpu *g, uint32_t program, const uint32_t *words, size_t bytes,
                            const Binding *bindings, uint32_t count, LayoutKind kind,
                            ComputeProgram **out) {
    if (!g->compute11)
        g->compute11 = calloc(1, sizeof(struct Compute11));
    struct Compute11 *c = g->compute11;
    if (!c)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    ComputeProgram **bucket = &c->programs[program % VARIANT_BUCKETS];
    for (ComputeProgram *item = *bucket; item; item = item->next) {
        if (item->program == program && item->layout->kind == kind) {
            if (item->layout->slots != count)
                return VK_ERROR_INITIALIZATION_FAILED;
            *out = item;
            return VK_SUCCESS;
        }
    }
    if (c->count == MAX_VARIANTS)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (!compute_local_size(g, words, bytes))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (kind == DISPATCH11 && dumps11())
        dump_words11(program, "cs.spv", words, bytes);
    DescriptorLayout *layout;
    CHECK(material_layout(g, bindings, count, kind, &layout));
    if (!layout->pipeline)
        CHECK(pipeline_layout(g, layout, &layout->pipeline));
    VkShaderModuleCreateInfo module = {
        .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = bytes, .pCode = words};
    VkShaderModule shader;
    CHECK(create_shader_module(g, &module, &shader));
    VkComputePipelineCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                  .stage = VK_SHADER_STAGE_COMPUTE_BIT,
                  .module = shader,
                  .pName = "main"},
        .layout = layout->pipeline};
    VkPipeline pipeline;
    VkResult status = fixed_compute12(g, &info, &pipeline, words, bytes);
    vkDestroyShaderModule(g->device, shader, NULL);
    if (status != VK_SUCCESS)
        return status;
    ComputeProgram *item = malloc(sizeof(*item));
    if (!item) {
        vkDestroyPipeline(g->device, pipeline, NULL);
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    *item = (ComputeProgram){*bucket, pipeline, layout, program};
    *out = *bucket = item;
    ++c->count;
    return VK_SUCCESS;
}

static void issue_dispatch12(Gpu *g, uint32_t x, uint32_t y, uint32_t z) {
    const IndirectCommands12 *a = &g->indirect;
    for (unsigned times = times12(); times; --times) {
        if (!a->args)
            vkCmdDispatch(g->cmd, x, y, z);
        else
            for (uint32_t i = 0; i < a->rows; ++i)
                vkCmdDispatchIndirect(g->cmd, a->args, a->offset + (uint64_t)i * a->stride);
    }
}

static void dispatch_compute(Gpu *g, ComputeProgram *item, Descriptors *descriptors,
                             const uint32_t *offsets, uint32_t x, uint32_t y, uint32_t z) {
    DescriptorLayout *layout = item->layout;
    descriptors->batch = g->batch;
    struct Compute11 *c = g->compute11;
    if (c->batch != g->batch || c->cmd != g->cmd || c->bound != item->pipeline) {
        ++g->stats.frame.pipelines;
        vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, item->pipeline);
        c->bound = item->pipeline;
        c->batch = g->batch;
        c->cmd = g->cmd;
        c->descriptors = VK_NULL_HANDLE;
    }
    size_t bytes = layout->dynamic_count * sizeof(*offsets);
    if (bytes && memcmp(c->offsets, offsets, bytes)) {
        memcpy(c->offsets, offsets, bytes);
        c->descriptors = VK_NULL_HANDLE;
    }
    if (c->descriptors != descriptors->set) {
        forget_sets12(g);
        vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout->pipeline,
                                0, 1, &descriptors->set, layout->dynamic_count, offsets);
        c->descriptors = descriptors->set;
    }
    issue_dispatch12(g, x, y, z);
}

// Independent dispatches, such as one per skinned mesh, run together. A barrier
// waits until a later command touches a range that one of them wrote.
static void order_buffers11(Gpu *g, const DescriptorLayout *layout, const uint32_t *ids) {
    struct Compute11 *c = g->compute11;
    VkDescriptorBufferInfo used[MAX_BINDINGS];
    uint32_t count = 0, writes = 0, conflict = 0;
    for (unsigned pass = 0; pass < 2; ++pass)
        for (uint32_t i = 0; i < layout->slots; ++i) {
            if (layout->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_STORAGE_BUFFER ||
                (storage_bind11(layout, i) == 0x80) == pass)
                continue;
            const Resource *r = &g->material->objects[ids[i]];
            storage_range11(g, layout, i, r, &used[count]);
            writes += !pass;
            if (r->key.kind == GEOMETRY_ALIAS11) {
                GeometryBuffer *b = geometry_buffer(g, r->source);
                b->page->used = g->batch;
                b->shader_written |= !pass;
                if (!pass)
                    b->content = b->version = ++g->geometry->version;
            }
            for (uint32_t j = 0; j < c->writes; ++j)
                conflict |= used[count].buffer == c->written[j].buffer &&
                            used[count].offset < c->written[j].offset + c->written[j].range &&
                            c->written[j].offset < used[count].offset + used[count].range;
            ++count;
        }
    if (conflict || (writes && c->reads) || c->writes + writes > MAX_BINDINGS) {
        VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                                   .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
                                   .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT |
                                                    VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT |
                                                    VK_ACCESS_INDEX_READ_BIT};
        VkPipelineStageFlags stages = VK_PIPELINE_STAGE_VERTEX_INPUT_BIT | g->adapter->shader_stages;
        vkCmdPipelineBarrier(g->cmd, stages, stages, 0, 1, &barrier, 0, NULL, 0, NULL);
        c->writes = c->reads = 0;
    }
    memcpy(c->written + c->writes, used, writes * sizeof(*used));
    c->writes += writes;
}

static void finish_buffers11(Gpu *g) {
    struct Compute11 *c = g->compute11;
    if (!c)
        return;
    c->reads = 1;
    if (!c->writes)
        return;
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                               .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
                               .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT |
                                                VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT | VK_ACCESS_INDEX_READ_BIT};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                         VK_PIPELINE_STAGE_VERTEX_INPUT_BIT | g->adapter->shader_stages,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    c->writes = 0;
}

int black_gpu_compute11(Gpu *g, uint32_t program, const uint32_t *words, size_t size_bytes,
                        const Binding *bindings, uint32_t count, const uint32_t *ids,
                        uint32_t x, uint32_t y, uint32_t z, uint32_t repeats) {
    if (!repeats || repeats > 256 || !g || !ids || !bindings || !count || count > MAX_BINDINGS || !g->material)
        return VK_ERROR_INITIALIZATION_FAILED;
    const uint32_t *max = g->adapter->limits.maxComputeWorkGroupCount;
    if (!(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) || x > max[0] || y > max[1] || z > max[2])
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (!x || !y || !z)
        return VK_SUCCESS;
    ComputeProgram *item;
    CHECK(compute_pipeline(g, program, words, size_bytes, bindings, count, DISPATCH11, &item));
    DescriptorLayout *layout = item->layout;
    Descriptors *descriptors;
    CHECK(descriptor_set(g, layout, ids, count, &descriptors));
    CHECK(begin(g));
    end_draw(g);
    if (descriptors->sampled_depth11)
        CHECK(prepare_depth_reads11(g, descriptors));

    order_buffers11(g, layout, ids);
    uint32_t buffers = g->compute11->writes;
    VkImageMemoryBarrier write[MAX_BINDINGS];
    uint32_t writes = prepare_storage11(g, layout, ids, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, write);
    uint32_t prior = gpu_pso_bound;
    if (g->stats.time)
        gpu_pso_bound = program;
    dispatch_compute(g, item, descriptors, NULL, x, y, z);
    // Consecutive dispatches keep the same UAVs in GENERAL until the last write.
    for (uint32_t i = 1; i < repeats; ++i) {
        if (writes || buffers) {
            VkMemoryBarrier dependency = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                                          .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
                                          .dstAccessMask = VK_ACCESS_SHADER_READ_BIT |
                                                           VK_ACCESS_SHADER_WRITE_BIT};
            vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                                 VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 1, &dependency,
                                 0, NULL, 0, NULL);
        }
        vkCmdDispatch(g->cmd, x, y, z);
    }
    gpu_pso_bound = prior;
    finish_storage11(g, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, write, writes);
    return VK_SUCCESS;
}
