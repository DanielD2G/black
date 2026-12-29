#pragma once
#include "gsr2_spv.h"

// Snapdragon Game Super Resolution 2 in the place of the upscaler that a game asked for. The first
// pass takes the nearest vector and finds what was hidden before, at the size that the game drew.
// The second one puts the new image on top of the earlier ones at the size that it wanted.
enum { GSR_INVERTED12 = 1, GSR_MASK12 = 2, GSR_RANGE12 = 4, GSR_EXPOSURE12 = 8, GSR_RESET12 = 16 };

// The same as Images and Frame in upscale.rs.
typedef struct {
    Surface12 *color, *motion, *depth, *mask, *exposure, *output;
} GsrImages12;

typedef struct {
    uint64_t context;
    uint32_t render[2], size[2];
    uint32_t color_base[2], motion_base[2], depth_base[2], mask_base[2], output_base[2];
    float motion_scale[2], motion_ratio[2], jitter[2];
    float light, mask_limit, fov;
    uint32_t flags;
} GsrFrame12;

typedef struct GsrHistory12 {
    struct GsrHistory12 *next;
    uint64_t context;
    uint32_t size[2], latest;
    int valid;
    Surface12 *colors[2], *motion;
} GsrHistory12;

typedef struct GsrPipeline12 {
    struct GsrPipeline12 *next;
    VkFormat format; // undefined for the first pass
    uint32_t flags;
    VkPipeline pipeline;
} GsrPipeline12;

typedef struct {
    float render[2], motion_scale[2], motion_ratio[2];
    int32_t depth_base[2], motion_base[2], mask_base[2];
    float fov, mask_limit;
} GsrConvert12;

typedef struct {
    float render[2], size[2], jitter[2], ratio[2], motion_share[2];
    int32_t color_base[2];
    float exposure, kept;
    uint32_t reset;
} GsrUpscale12;

enum { GSR_IMAGES12 = 4, GSR_FORMAT12 = 10 }; // R16G16B16A16_FLOAT

typedef struct Gsr12 {
    VkDescriptorSetLayout sets;
    VkPipelineLayout layout;
    VkSampler nearest, linear;
    GsrPipeline12 *pipelines;
    ResolvePool12 *pools;
    GsrHistory12 *histories;
} Gsr12;

static void free_history12(Gpu *g, GsrHistory12 *h) {
    for (unsigned i = 0; i < 2; ++i)
        if (h->colors[i])
            black_surface_release12(g, h->colors[i]);
    if (h->motion)
        black_surface_release12(g, h->motion);
    free(h);
}

// The device frees the images on its own.
static void free_gsr12(Gpu *g) {
    Gsr12 *u = g->gsr12;
    if (!u)
        return;
    while (u->histories) {
        GsrHistory12 *h = u->histories;
        u->histories = h->next;
        free(h);
    }
    while (u->pipelines) {
        GsrPipeline12 *p = u->pipelines;
        u->pipelines = p->next;
        vkDestroyPipeline(g->device, p->pipeline, NULL);
        free(p);
    }
    while (u->pools) {
        ResolvePool12 *p = u->pools;
        u->pools = p->next;
        vkDestroyDescriptorPool(g->device, p->pool, NULL);
        free(p);
    }
    vkDestroySampler(g->device, u->nearest, NULL);
    vkDestroySampler(g->device, u->linear, NULL);
    vkDestroyPipelineLayout(g->device, u->layout, NULL);
    vkDestroyDescriptorSetLayout(g->device, u->sets, NULL);
    free(u);
    g->gsr12 = NULL;
}

static int init_gsr12(Gpu *g) {
    if (g->gsr12)
        return VK_SUCCESS;
    Gsr12 *u = g->gsr12 = calloc(1, sizeof(*u));
    if (!u)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkDescriptorSetLayoutBinding bindings[GSR_IMAGES12];
    for (uint32_t i = 0; i < GSR_IMAGES12; ++i)
        bindings[i] = (VkDescriptorSetLayoutBinding){i, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1,
                                                    VK_SHADER_STAGE_FRAGMENT_BIT, NULL};
    const VkDescriptorSetLayoutCreateInfo set = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = GSR_IMAGES12, .pBindings = bindings};
    int rc = vkCreateDescriptorSetLayout(g->device, &set, NULL, &u->sets);
    if (!rc) {
        const VkPushConstantRange range = {VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(GsrConvert12) > sizeof(GsrUpscale12) ?
                                           sizeof(GsrConvert12) : sizeof(GsrUpscale12)};
        const VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
            .setLayoutCount = 1, .pSetLayouts = &u->sets, .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
        rc = vkCreatePipelineLayout(g->device, &layout, NULL, &u->layout);
    }
    VkSamplerCreateInfo sampler = {.sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
                                   .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE};
    if (!rc)
        rc = vkCreateSampler(g->device, &sampler, NULL, &u->nearest);
    sampler.magFilter = sampler.minFilter = VK_FILTER_LINEAR;
    if (!rc)
        rc = vkCreateSampler(g->device, &sampler, NULL, &u->linear);
    if (rc)
        free_gsr12(g);
    return rc;
}

// Both passes take two switches, which are the only flags that `flags` has.
static int gsr_pipeline12(Gpu *g, VkFormat format, uint32_t flags, VkPipeline *out) {
    Gsr12 *u = g->gsr12;
    for (GsrPipeline12 *p = u->pipelines; p; p = p->next)
        if (p->format == format && p->flags == flags) {
            *out = p->pipeline;
            return VK_SUCCESS;
        }
    const int upscale = format != VK_FORMAT_UNDEFINED;
    const VkBool32 constants[] = {(flags & (upscale ? GSR_RANGE12 : GSR_INVERTED12)) != 0,
                                  (flags & (upscale ? GSR_EXPOSURE12 : GSR_MASK12)) != 0};
    static const VkSpecializationMapEntry entries[] = {{0, 0, 4}, {1, 4, 4}};
    const VkSpecializationInfo special = {2, entries, sizeof(constants), constants};
    VkPipelineShaderStageCreateInfo stages[2] = {
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_VERTEX_BIT, .pName = "main"},
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .pName = "main", .pSpecializationInfo = &special}};
    GsrPipeline12 *p = calloc(1, sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                       .codeSize = sizeof(gsr2_vertex), .pCode = gsr2_vertex};
    int rc = vkCreateShaderModule(g->device, &module, NULL, &stages[0].module);
    module.codeSize = upscale ? sizeof(gsr2_upscale) : sizeof(gsr2_convert);
    module.pCode = upscale ? gsr2_upscale : gsr2_convert;
    if (!rc)
        rc = vkCreateShaderModule(g->device, &module, NULL, &stages[1].module);
    if (!rc) {
        const TileLayout targets = {.count = upscale ? 2 : 1, .samples = VK_SAMPLE_COUNT_1_BIT,
            .formats = {VK_FORMAT_R16G16B16A16_SFLOAT, format}, .depth = VK_FORMAT_UNDEFINED};
        const VkPipelineRenderingCreateInfoKHR rendering = tile_pipeline(&targets);
        const VkPipelineVertexInputStateCreateInfo vertex = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
        const VkPipelineInputAssemblyStateCreateInfo assembly = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
            .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
        const VkPipelineViewportStateCreateInfo viewport = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .scissorCount = 1};
        const VkPipelineRasterizationStateCreateInfo raster = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1};
        const VkPipelineMultisampleStateCreateInfo samples = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
            .rasterizationSamples = VK_SAMPLE_COUNT_1_BIT};
        const VkPipelineDepthStencilStateCreateInfo depth = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO};
        const VkPipelineColorBlendAttachmentState colors[] = {{.colorWriteMask = 15}, {.colorWriteMask = 15}};
        const VkPipelineColorBlendStateCreateInfo blend = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
            .attachmentCount = targets.count, .pAttachments = colors};
        const VkDynamicState states[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
        const VkPipelineDynamicStateCreateInfo dynamic = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
            .dynamicStateCount = 2, .pDynamicStates = states};
        const VkGraphicsPipelineCreateInfo info = {
            .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &rendering,
            .stageCount = 2, .pStages = stages, .pVertexInputState = &vertex, .pInputAssemblyState = &assembly,
            .pViewportState = &viewport, .pRasterizationState = &raster, .pMultisampleState = &samples,
            .pDepthStencilState = &depth, .pColorBlendState = &blend, .pDynamicState = &dynamic,
            .layout = u->layout};
        rc = vkCreateGraphicsPipelines(g->device, g->cache12, 1, &info, NULL, &p->pipeline);
    }
    for (unsigned i = 0; i < 2; ++i)
        vkDestroyShaderModule(g->device, stages[i].module, NULL);
    if (rc) {
        free(p);
        return rc;
    }
    p->format = format;
    p->flags = flags;
    p->next = u->pipelines;
    u->pipelines = p;
    *out = p->pipeline;
    return VK_SUCCESS;
}

static int gsr_inputs12(Gpu *g, const VkDescriptorImageInfo *images, VkDescriptorSet *set) {
    enum { SETS = 8 };
    Gsr12 *u = g->gsr12;
    ResolvePool12 *p = u->pools;
    while (p && (p->batch == g->batch ? p->used == SETS : is_held12(g, p->batch)))
        p = p->next;
    if (!p) {
        const VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, SETS * GSR_IMAGES12};
        const VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
            .maxSets = SETS, .poolSizeCount = 1, .pPoolSizes = &size};
        p = calloc(1, sizeof(*p));
        if (!p)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        int rc = vkCreateDescriptorPool(g->device, &pool, NULL, &p->pool);
        if (rc) {
            free(p);
            return rc;
        }
        p->next = u->pools;
        u->pools = p;
    } else if (p->batch != g->batch) {
        CHECK(vkResetDescriptorPool(g->device, p->pool, 0));
        p->used = 0;
    }
    p->batch = g->batch;
    const VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = p->pool, .descriptorSetCount = 1, .pSetLayouts = &u->sets};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, set));
    ++p->used;
    VkWriteDescriptorSet writes[GSR_IMAGES12];
    for (uint32_t i = 0; i < GSR_IMAGES12; ++i)
        writes[i] = (VkWriteDescriptorSet){.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = *set,
            .dstBinding = i, .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            .pImageInfo = &images[i]};
    vkUpdateDescriptorSets(g->device, GSR_IMAGES12, writes, 0, NULL);
    return VK_SUCCESS;
}

// The typed format that says what an image holds.
static uint32_t gsr_format12(const Surface12 *s) {
    uint32_t convert = 0;
    if (depth_image12(s))
        return resolve_view12(s, s->format12, 1, &convert);
    switch (s->format12) {
    case 1: return 2;
    case 5: return 6;
    case 9: return 10;
    case 15: return 16;
    case 23: return 24;
    case 27: return 28;
    case 33: return 34;
    case 39: return 41;
    case 48: return 49;
    case 53: return 54;
    case 60: return 61;
    case 90: return 87;
    default: return s->format12;
    }
}

static int covers12(const Surface12 *s, const uint32_t *base, uint32_t w, uint32_t h) {
    return s->samples == VK_SAMPLE_COUNT_1_BIT && s->type == VK_IMAGE_TYPE_2D &&
           resolve_kind12(gsr_format12(s)) == RESOLVE_FLOAT12 && base[0] <= s->extent.width &&
           base[1] <= s->extent.height && w <= s->extent.width - base[0] && h <= s->extent.height - base[1];
}

// Leaves an input as a shader reads it.
static int read_gsr12(Gpu *g, Surface12 *s, VkDescriptorImageInfo *out) {
    CHECK(image_view12(g, s, gsr_format12(s), VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_SAMPLED_BIT, &out->imageView));
    flush_tile_target(g, &s->target);
    if (undefined_part12(s, 0, 0)) {
        CHECK(initialize_mips12(g, s, 1, 0));
        flush_tile_target(g, &s->target);
    }
    out->sampler = g->gsr12->nearest;
    out->imageLayout = depth_image12(s) ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL : table_layout12(s, 0);
    CHECK(prepare_transfer12(g, s, 0, 0, out->imageLayout, out->imageLayout != VK_IMAGE_LAYOUT_GENERAL));
    s->batch = g->batch;
    return VK_SUCCESS;
}

static int gsr_history12(Gpu *g, const GsrFrame12 *f, GsrHistory12 **out) {
    enum { KEPT = 4 };
    Gsr12 *u = g->gsr12;
    GsrHistory12 **at = &u->histories;
    unsigned before = 0;
    while (*at && ((*at)->context != f->context)) {
        at = &(*at)->next;
        ++before;
    }
    GsrHistory12 *h = *at;
    if (h) {
        *at = h->next;
        if (h->size[0] != f->size[0] || h->size[1] != f->size[1]) {
            free_history12(g, h);
            h = NULL;
        }
    } else if (before >= KEPT) {
        // The one that has gone unused for the longest is the last.
        for (at = &u->histories; (*at)->next;)
            at = &(*at)->next;
        free_history12(g, *at);
        *at = NULL;
    }
    if (!h) {
        h = calloc(1, sizeof(*h));
        if (!h)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        h->context = f->context;
        memcpy(h->size, f->size, sizeof(h->size));
        int rc = VK_SUCCESS;
        for (unsigned i = 0; !rc && i < 2; ++i)
            rc = black_surface_create12(g, f->size[0], f->size[1], GSR_FORMAT12, 1, &h->colors[i]);
        if (rc) {
            free_history12(g, h);
            return rc;
        }
    }
    h->next = u->histories;
    u->histories = h;
    // Games change the size that they draw at from one image to the next. The largest one stays.
    Surface12 *m = h->motion;
    if (!m || m->extent.width < f->render[0] || m->extent.height < f->render[1]) {
        uint32_t w = f->render[0], tall = f->render[1];
        if (m) {
            w = m->extent.width > w ? m->extent.width : w;
            tall = m->extent.height > tall ? m->extent.height : tall;
            black_surface_release12(g, m);
            h->motion = NULL;
        }
        CHECK(black_surface_create12(g, w, tall, GSR_FORMAT12, 1, &h->motion));
    }
    *out = h;
    return VK_SUCCESS;
}

static void gsr_pass12(Gpu *g, VkPipeline pipeline, VkDescriptorSet set, uint32_t count, const VkImageView *views,
                       const uint32_t *size, const void *constants, uint32_t bytes) {
    VkRenderingAttachmentInfoKHR colors[2];
    for (uint32_t i = 0; i < count; ++i)
        colors[i] = (VkRenderingAttachmentInfoKHR){.sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO_KHR,
            .imageView = views[i], .imageLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            .loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE, .storeOp = VK_ATTACHMENT_STORE_OP_STORE};
    const VkRect2D rect = {{0, 0}, {size[0], size[1]}};
    const VkRenderingInfoKHR info = {.sType = VK_STRUCTURE_TYPE_RENDERING_INFO_KHR, .renderArea = rect,
        .layerCount = 1, .colorAttachmentCount = count, .pColorAttachments = colors};
    black_stats_render(g, &info);
    begin_rendering12(g->tiles.begin, g->cmd, &info);
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, g->gsr12->layout, 0, 1, &set, 0, NULL);
    const VkViewport viewport = {0, 0, (float)size[0], (float)size[1], 0, 1};
    vkCmdSetViewport(g->cmd, 0, 1, &viewport);
    vkCmdSetScissor(g->cmd, 0, 1, &rect);
    vkCmdPushConstants(g->cmd, g->gsr12->layout, VK_SHADER_STAGE_FRAGMENT_BIT, 0, bytes, constants);
    vkCmdDraw(g->cmd, 3, 1, 0, 0);
    end_rendering12(g->tiles.end, g->cmd);
    gpu_pass_end(&g->stats, g->cmd);
}

static int draw_gsr12(Gpu *g, const GsrImages12 *in, const GsrFrame12 *f, Surface12 *output) {
    GsrHistory12 *h;
    VkPipeline convert, upscale;
    VkImageView views[2], motion;
    const uint32_t format = gsr_format12(output);
    CHECK(init_gsr12(g));
    CHECK(gsr_history12(g, f, &h));
    CHECK(gsr_pipeline12(g, VK_FORMAT_UNDEFINED, f->flags & (GSR_INVERTED12 | GSR_MASK12), &convert));
    CHECK(gsr_pipeline12(g, dxgi_format12(format), f->flags & (GSR_RANGE12 | GSR_EXPOSURE12), &upscale));
    Surface12 *old = h->colors[h->latest], *next = h->colors[!h->latest];
    CHECK(image_view12(g, h->motion, GSR_FORMAT12, VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &motion));
    CHECK(image_view12(g, next, GSR_FORMAT12, VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &views[0]));
    CHECK(image_view12(g, output, format, VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &views[1]));
    CHECK(begin(g));
    end_draw(g);

    // Every binding needs an image, even those that the shader leaves alone.
    VkDescriptorImageInfo first[GSR_IMAGES12], second[GSR_IMAGES12];
    VkDescriptorSet set;
    CHECK(read_gsr12(g, in->depth, &first[0]));
    CHECK(read_gsr12(g, in->motion, &first[1]));
    first[2] = first[3] = first[1];
    if (in->mask)
        CHECK(read_gsr12(g, in->mask, &first[2]));
    CHECK(read_gsr12(g, in->color, &second[2]));
    second[3] = second[2];
    if (in->exposure)
        CHECK(read_gsr12(g, in->exposure, &second[3]));
    CHECK(prepare_image(g, &h->motion->target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(gsr_inputs12(g, first, &set));
    GsrConvert12 c = {.fov = f->fov, .mask_limit = f->mask_limit};
    for (unsigned i = 0; i < 2; ++i) {
        c.render[i] = (float)f->render[i];
        c.motion_scale[i] = f->motion_scale[i];
        c.motion_ratio[i] = f->motion_ratio[i];
        c.depth_base[i] = (int32_t)f->depth_base[i];
        c.motion_base[i] = (int32_t)f->motion_base[i];
        c.mask_base[i] = (int32_t)f->mask_base[i];
    }
    gsr_pass12(g, convert, set, 1, &motion, f->render, &c, sizeof(c));
    h->motion->missing_mips = 0;

    const int reset = (f->flags & GSR_RESET12) || !h->valid;
    if (reset && undefined_part12(old, 0, 0))
        CHECK(initialize_mips12(g, old, 1, 0));
    CHECK(read_gsr12(g, old, &second[0]));
    CHECK(read_gsr12(g, h->motion, &second[1]));
    second[0].sampler = second[1].sampler = g->gsr12->linear;
    flush_tile_target(g, &output->target);
    CHECK(prepare_image(g, &next->target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    CHECK(prepare_transfer12(g, output, 0, 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, 0));
    CHECK(gsr_inputs12(g, second, &set));
    const float x = (float)f->size[0] / (float)f->render[0], y = (float)f->size[1] / (float)f->render[1];
    const float cube = x * y * x * y * x * y;
    GsrUpscale12 p = {.ratio = {x < 1.99f ? x : 1.99f, cube < 20 ? cube : 20}, .exposure = f->light, .kept = 0.3f,
                      .reset = (uint32_t)reset};
    for (unsigned i = 0; i < 2; ++i) {
        p.render[i] = (float)f->render[i];
        p.size[i] = (float)f->size[i];
        p.jitter[i] = f->jitter[i];
        p.color_base[i] = (int32_t)f->color_base[i];
    }
    p.motion_share[0] = p.render[0] / (float)h->motion->extent.width;
    p.motion_share[1] = p.render[1] / (float)h->motion->extent.height;
    gsr_pass12(g, upscale, set, 2, views, f->size, &p, sizeof(p));

    // The next draw binds all its state again.
    if (g->draw)
        g->draw->recorder.cmd = VK_NULL_HANDLE;
    forget_sets12(g);
    next->batch = output->batch = g->batch;
    next->missing_mips = 0;
    output->missing_mips &= ~1u;
    h->latest = !h->latest;
    h->valid = 1;
    return VK_SUCCESS;
}

int black_gsr12(Gpu *g, const GsrImages12 *in, const GsrFrame12 *f) {
    if (!g || !in->color || !in->motion || !in->depth || !in->output || !f->render[0] || !f->render[1] ||
        !f->size[0] || !f->size[1])
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!g->tiles.begin)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    static const uint32_t none[2];
    const uint32_t vectors[] = {(uint32_t)((float)f->render[0] * f->motion_ratio[0] + 0.5f),
                                (uint32_t)((float)f->render[1] * f->motion_ratio[1] + 0.5f)};
    Surface12 *out = in->output;
    if (!covers12(in->color, f->color_base, f->render[0], f->render[1]) ||
        !covers12(in->depth, f->depth_base, f->render[0], f->render[1]) ||
        !covers12(in->motion, f->motion_base, vectors[0], vectors[1]) ||
        (in->mask && !covers12(in->mask, f->mask_base, f->render[0], f->render[1])) ||
        (in->exposure && !covers12(in->exposure, none, 1, 1)) ||
        !covers12(out, f->output_base, f->size[0], f->size[1]))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    CHECK(own_image12(g, in->color));
    CHECK(own_image12(g, out));
    const int whole = f->size[0] == out->extent.width && f->size[1] == out->extent.height;
    if (whole && (out->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT))
        return draw_gsr12(g, in, f, out);
    // A pass cannot draw on it, or only on a part that is not where the history has it.
    Surface12 *flat;
    CHECK(black_surface_create12(g, f->size[0], f->size[1], gsr_format12(out), 1, &flat));
    int rc = draw_gsr12(g, in, f, flat);
    if (!rc && !whole && undefined_part12(out, 0, 0))
        rc = initialize_mips12(g, out, 1, 0);
    if (!rc)
        rc = prepare_image(g, &flat->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
    flush_tile_target(g, &out->target);
    if (!rc)
        rc = prepare_transfer12(g, out, 0, 0, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0);
    if (!rc) {
        const VkImageCopy copy = {.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                                  .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, out->target.slice, 1},
                                  .dstOffset = {(int32_t)f->output_base[0], (int32_t)f->output_base[1], 0},
                                  .extent = {f->size[0], f->size[1], 1}};
        vkCmdCopyImage(g->cmd, flat->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                       out->target.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
        out->batch = g->batch;
        out->missing_mips &= ~1u;
    }
    black_surface_release12(g, flat);
    return rc;
}

// The game is done with an upscaler, or takes its own back.
void black_gsr_forget12(Gpu *g, uint64_t context) {
    for (GsrHistory12 **at = g && g->gsr12 ? &g->gsr12->histories : NULL; at && *at; at = &(*at)->next)
        if ((*at)->context == context) {
            GsrHistory12 *h = *at;
            *at = h->next;
            free_history12(g, h);
            return;
        }
}
