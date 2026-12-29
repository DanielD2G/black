#pragma once

static uint64_t fence_clock(void);
static void count_sync12(Gpu *g, Variant *v, uint64_t start, int fixed);

// DXBC emits an optional boolean SpecId for each Texture2D.Load register.
// Its default keeps the guards. Specialize just once per pipeline, with
// all eligible registers on, and require their views to match at draw time.
static VkResult fetch_pipeline11(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info,
                                 const uint32_t *ps, size_t bytes) {
    const DescriptorLayout *layout = v->descriptors;
    if (!layout || !ps || bytes < 5 * sizeof(*ps) || info->stageCount != 2 ||
        info->pStages[1].module != g->draw->ps || info->pStages[1].pSpecializationInfo)
        return VK_SUCCESS;
    enum { FETCH_SPEC11 = 0x100 };
    const VkBool32 enabled = VK_TRUE;
    VkSpecializationMapEntry entries[MAX_BINDINGS];
    uint32_t count = 0;
    uint64_t slots = 0;
    const uint32_t *end = ps + bytes / sizeof(*ps);
    // Only the annotations, before OpTypeVoid. No instructions in the body.
    for (const uint32_t *p = ps + 5; p < end; p += *p >> 16) {
        uint32_t n = *p >> 16, op = *p & 0xffff;
        if (!n || n > (size_t)(end - p))
            return VK_SUCCESS;
        if (op == 19)
            break;
        if (op != 71 || n != 4 || p[2] != 1 || p[3] - FETCH_SPEC11 >= 128)
            continue;
        uint32_t binding = 160 + (p[3] - FETCH_SPEC11);
        uint32_t i = 0;
        while (i < layout->slots && layout->bindings[i].binding != binding)
            ++i;
        if (i == layout->slots || layout->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE ||
            layout->layers[i] != 1 || (slots & (UINT64_C(1) << i)))
            return VK_SUCCESS;
        slots |= UINT64_C(1) << i;
        entries[count++] = (VkSpecializationMapEntry){p[3], 0, sizeof(enabled)};
    }
    if (!slots)
        return VK_SUCCESS;
    VkSpecializationInfo spec = {count, entries, sizeof(enabled), &enabled};
    VkPipelineShaderStageCreateInfo stages[] = {info->pStages[0], info->pStages[1]};
    stages[1].pSpecializationInfo = &spec;
    VkGraphicsPipelineCreateInfo specialized = *info;
    specialized.pStages = stages;
    VkPipeline pipeline = VK_NULL_HANDLE;
    uint64_t start = g->pipeline_stats12 ? fence_clock() : 0;
    VkResult rc = vkCreateGraphicsPipelines(g->device, g->cache12, 1, &specialized, NULL, &pipeline);
    // A separate fixed pipeline. Only the original variant may have a library link.
    count_sync12(g, NULL, start, 1);
    if (rc == VK_SUCCESS) {
        v->fetch11 = pipeline;
        v->fetch_slots11 = slots;
    }
    return rc == VK_ERROR_DEVICE_LOST ? rc : VK_SUCCESS;
}

// The producer chooses before sending a DrawOp11. The recorder never reads
// mutable bindings or looks up a resource by an ID that may have been reused.
static VkPipeline draw_pipeline11(const struct Material *m, const Variant *v) {
    if (v->fetch11 && m && m->bound && m->active == v->descriptors &&
        !(v->fetch_slots11 & ~m->bound->rgba11))
        return v->fetch11;
    return v->pipeline;
}
