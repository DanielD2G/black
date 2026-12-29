#pragma once
#include "resolve12_spv.h"

// Vulkan resolves with a transfer only between images of one format, and only to
// the average. Every other resolve of Direct3D 12 is a draw that reads the samples.
enum { RESOLVE_FLOAT12, RESOLVE_UINT12, RESOLVE_SINT12, RESOLVE_DEPTH12 };

typedef struct {
    VkFormat format;
    uint32_t kind, mode, samples, decode, encode;
} ResolveKey12;

typedef struct ResolvePipeline12 {
    struct ResolvePipeline12 *next;
    ResolveKey12 key;
    VkPipeline pipeline;
} ResolvePipeline12;

typedef struct ResolvePool12 {
    struct ResolvePool12 *next;
    VkDescriptorPool pool;
    uint64_t batch;
    uint32_t used;
} ResolvePool12;

typedef struct Resolver12 {
    VkDescriptorSetLayout sets;
    VkPipelineLayout layout;
    ResolvePipeline12 *pipelines;
    ResolvePool12 *pools;
} Resolver12;

static void free_resolver12(Gpu *g) {
    Resolver12 *r = g->resolver12;
    if (!r)
        return;
    while (r->pipelines) {
        ResolvePipeline12 *p = r->pipelines;
        r->pipelines = p->next;
        vkDestroyPipeline(g->device, p->pipeline, NULL);
        free(p);
    }
    while (r->pools) {
        ResolvePool12 *p = r->pools;
        r->pools = p->next;
        vkDestroyDescriptorPool(g->device, p->pool, NULL);
        free(p);
    }
    vkDestroyPipelineLayout(g->device, r->layout, NULL);
    vkDestroyDescriptorSetLayout(g->device, r->sets, NULL);
    free(r);
    g->resolver12 = NULL;
}

static int init_resolver12(Gpu *g) {
    if (g->resolver12)
        return VK_SUCCESS;
    Resolver12 *r = g->resolver12 = calloc(1, sizeof(*r));
    if (!r)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, 1, VK_SHADER_STAGE_FRAGMENT_BIT, NULL};
    VkDescriptorSetLayoutCreateInfo set = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = 1, .pBindings = &binding};
    int rc = vkCreateDescriptorSetLayout(g->device, &set, NULL, &r->sets);
    if (!rc) {
        VkPushConstantRange range = {VK_SHADER_STAGE_FRAGMENT_BIT, 0, 8};
        VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
            .setLayoutCount = 1, .pSetLayouts = &r->sets, .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
        rc = vkCreatePipelineLayout(g->device, &layout, NULL, &r->layout);
    }
    if (rc)
        free_resolver12(g);
    return rc;
}

static int resolve_pipeline12(Gpu *g, const ResolveKey12 *key, VkPipeline *out) {
    Resolver12 *r = g->resolver12;
    for (ResolvePipeline12 *p = r->pipelines; p; p = p->next)
        if (!memcmp(&p->key, key, sizeof(*key))) {
            *out = p->pipeline;
            return VK_SUCCESS;
        }
    static const struct {
        const uint32_t *words;
        size_t bytes;
    } codes[] = {{resolve12_float, sizeof(resolve12_float)}, {resolve12_uint, sizeof(resolve12_uint)},
                 {resolve12_sint, sizeof(resolve12_sint)}, {resolve12_depth, sizeof(resolve12_depth)}};
    static const VkSpecializationMapEntry entries[] = {{0, 0, 4}, {1, 4, 4}, {2, 8, 4}, {3, 12, 4}};
    const uint32_t constants[] = {key->samples, key->mode, key->decode, key->encode};
    const VkSpecializationInfo special = {4, entries, sizeof(constants), constants};
    VkPipelineShaderStageCreateInfo stages[2] = {
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_VERTEX_BIT, .pName = "main"},
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .pName = "main", .pSpecializationInfo = &special}};
    ResolvePipeline12 *p = calloc(1, sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                       .codeSize = sizeof(resolve12_vertex), .pCode = resolve12_vertex};
    int rc = vkCreateShaderModule(g->device, &module, NULL, &stages[0].module);
    module.codeSize = codes[key->kind].bytes;
    module.pCode = codes[key->kind].words;
    if (!rc)
        rc = vkCreateShaderModule(g->device, &module, NULL, &stages[1].module);
    if (!rc) {
        const TileLayout targets = {.count = key->kind != RESOLVE_DEPTH12, .samples = VK_SAMPLE_COUNT_1_BIT,
            .formats = {key->kind != RESOLVE_DEPTH12 ? key->format : VK_FORMAT_UNDEFINED},
            .depth = key->kind == RESOLVE_DEPTH12 ? key->format : VK_FORMAT_UNDEFINED};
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
            .sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,
            .depthTestEnable = VK_TRUE, .depthWriteEnable = VK_TRUE, .depthCompareOp = VK_COMPARE_OP_ALWAYS};
        const VkPipelineColorBlendAttachmentState color = {.colorWriteMask = 15};
        const VkPipelineColorBlendStateCreateInfo blend = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
            .attachmentCount = targets.count, .pAttachments = &color};
        const VkDynamicState states[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
        const VkPipelineDynamicStateCreateInfo dynamic = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
            .dynamicStateCount = 2, .pDynamicStates = states};
        const VkGraphicsPipelineCreateInfo info = {
            .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &rendering,
            .stageCount = 2, .pStages = stages, .pVertexInputState = &vertex, .pInputAssemblyState = &assembly,
            .pViewportState = &viewport, .pRasterizationState = &raster, .pMultisampleState = &samples,
            .pDepthStencilState = &depth, .pColorBlendState = &blend, .pDynamicState = &dynamic,
            .layout = r->layout};
        rc = vkCreateGraphicsPipelines(g->device, g->cache12, 1, &info, NULL, &p->pipeline);
    }
    for (unsigned i = 0; i < 2; ++i)
        vkDestroyShaderModule(g->device, stages[i].module, NULL);
    if (rc) {
        free(p);
        return rc;
    }
    p->key = *key;
    p->next = r->pipelines;
    r->pipelines = p;
    *out = p->pipeline;
    return VK_SUCCESS;
}

static int resolve_input12(Gpu *g, VkImageView view, VkImageLayout layout, VkDescriptorSet *set) {
    enum { SETS = 32 };
    Resolver12 *r = g->resolver12;
    ResolvePool12 *p = r->pools;
    while (p && (p->batch == g->batch ? p->used == SETS : is_held12(g, p->batch)))
        p = p->next;
    if (!p) {
        const VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, SETS};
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
        p->next = r->pools;
        r->pools = p;
    } else if (p->batch != g->batch) {
        CHECK(vkResetDescriptorPool(g->device, p->pool, 0));
        p->used = 0;
    }
    p->batch = g->batch;
    const VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = p->pool, .descriptorSetCount = 1, .pSetLayouts = &r->sets};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, set));
    ++p->used;
    const VkDescriptorImageInfo image = {VK_NULL_HANDLE, view, layout};
    const VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = *set,
        .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, .pImageInfo = &image};
    vkUpdateDescriptorSets(g->device, 1, &write, 0, NULL);
    return VK_SUCCESS;
}

static uint32_t resolve_kind12(uint32_t format) {
    switch (format) {
    case 3: case 12: case 17: case 25: case 30: case 36: case 42: case 50: case 57: case 62:
        return RESOLVE_UINT12;
    case 4: case 14: case 18: case 32: case 38: case 43: case 52: case 59: case 64:
        return RESOLVE_SINT12;
    default:
        return RESOLVE_FLOAT12;
    }
}

// The view of an image that is nearest to the format of the resolve. The shader
// converts when only one of the two is sRGB.
static uint32_t resolve_view12(const Surface12 *s, uint32_t format, int read, uint32_t *convert) {
    if (depth_image12(s)) {
        uint32_t base = s->format12;
        return base == 19 || base == 20 ? (read ? 21 : 20) : base == 39 || base == 40 ? (read ? 41 : 40) :
               base == 44 || base == 45 ? (read ? 46 : 45) : read ? 56 : 55;
    }
    if (compatible_view12(s->format12, format))
        return format;
    *convert = srgb_view12(format) == s->format12;
    return s->format12;
}

// Copies every sample.
static int copy_samples12(Gpu *g, Surface12 *dst, Surface12 *src, const uint32_t *area) {
    const int same = dst == src;
    if (same && area[0] == area[2] && area[1] == area[3])
        return VK_SUCCESS;
    if (dst->samples != src->samples || dst->format != src->format || dst->layers != 1 || dst->target.levels != 1 ||
        depth_image12(dst) != depth_image12(src) ||
        (same && area[0] < area[2] + area[4] && area[2] < area[0] + area[4] &&
         area[1] < area[3] + area[5] && area[3] < area[1] + area[5]))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    flush_tile_target(g, &src->target);
    flush_tile_target(g, &dst->target);
    if (undefined_part12(src, 0, 0))
        CHECK(initialize_mips12(g, src, 1, 0));
    if (undefined_part12(dst, 0, 0))
        CHECK(initialize_mips12(g, dst, 1, 0));
    const VkImageLayout from = same ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    const VkImageLayout to = same ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    CHECK(prepare_transfer12(g, src, 0, 0, from, 0));
    if (!same)
        CHECK(prepare_transfer12(g, dst, 0, 0, to, 0));
    const VkImageAspectFlags aspect = depth_image12(src) ? dsv_range12(src).aspectMask : VK_IMAGE_ASPECT_COLOR_BIT;
    const VkImageCopy copy = {.srcSubresource = {aspect, 0, src->target.slice, 1},
                              .srcOffset = {(int32_t)area[0], (int32_t)area[1], 0},
                              .dstSubresource = {aspect, 0, dst->target.slice, 1},
                              .dstOffset = {(int32_t)area[2], (int32_t)area[3], 0},
                              .extent = {area[4], area[5], 1}};
    vkCmdCopyImage(g->cmd, src->target.image, from, dst->target.image, to, 1, &copy);
    src->batch = dst->batch = g->batch;
    return VK_SUCCESS;
}

static int draw_resolve12(Gpu *g, Surface12 *dst, Surface12 *src, uint32_t format, uint32_t mode,
                          uint32_t mip, uint32_t layer, const uint32_t *area) {
    if (!g->tiles.begin)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    const int depth = depth_image12(dst), from_depth = depth_image12(src);
    uint32_t decode = 0, encode = 0;
    const uint32_t in = resolve_view12(src, format, 1, &decode), out = resolve_view12(dst, format, 0, &encode);
    if (!depth && !(dst->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)) {
        Surface12 *flat;
        CHECK(black_surface_create12(g, area[4], area[5], out, 1, &flat));
        const uint32_t part[] = {area[0], area[1], 0, 0, area[4], area[5]};
        int rc = draw_resolve12(g, flat, src, format, mode, 0, 0, part);
        const int whole = area[4] == mip_size(dst->extent.width, mip) && area[5] == mip_size(dst->extent.height, mip);
        if (!rc && !whole && undefined_part12(dst, mip, layer))
            rc = initialize_mips12(g, dst, 1u << mip, layer);
        if (!rc)
            rc = prepare_image(g, &flat->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        if (!rc)
            rc = prepare_transfer12(g, dst, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0);
        if (!rc) {
            const VkImageCopy copy = {.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                                      .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, layer + dst->target.slice, 1},
                                      .dstOffset = {(int32_t)area[2], (int32_t)area[3], 0},
                                      .extent = {area[4], area[5], 1}};
            vkCmdCopyImage(g->cmd, flat->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                           dst->target.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
            dst->batch = g->batch;
            dst->missing_mips &= ~(1u << mip);
        }
        black_surface_release12(g, flat);
        return rc;
    }
    ResolveKey12 key = {depth ? dst->format : dxgi_format12(out), depth ? RESOLVE_DEPTH12 : resolve_kind12(out),
                        mode, src->samples, decode, encode};
    if (resolve_kind12(in) != (depth ? RESOLVE_FLOAT12 : key.kind))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    CHECK(init_resolver12(g));
    VkPipeline pipeline;
    CHECK(resolve_pipeline12(g, &key, &pipeline));
    VkImageSubresourceRange range = rgba;
    VkImageView samples, target;
    CHECK(image_view12(g, src, in, VK_IMAGE_VIEW_TYPE_2D, range, VK_IMAGE_USAGE_SAMPLED_BIT, &samples));
    range.baseMipLevel = mip;
    range.baseArrayLayer = layer;
    CHECK(image_view12(g, dst, out, VK_IMAGE_VIEW_TYPE_2D, range, depth ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT
                       : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &target));
    CHECK(begin(g));
    end_draw(g);
    flush_tile_target(g, &src->target);
    flush_tile_target(g, &dst->target);
    if (undefined_part12(src, 0, 0)) {
        CHECK(initialize_mips12(g, src, 1, 0));
        flush_tile_target(g, &src->target);
    }
    const int whole = area[4] == mip_size(dst->extent.width, mip) && area[5] == mip_size(dst->extent.height, mip);
    if ((!whole || depth) && undefined_part12(dst, mip, layer)) {
        CHECK(initialize_mips12(g, dst, 1u << mip, layer));
        flush_tile_target(g, &dst->target);
    }
    const VkImageLayout read = from_depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL
                                          : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    const VkImageLayout write = depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL
                                      : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    CHECK(prepare_transfer12(g, src, 0, 0, read, 0));
    CHECK(prepare_transfer12(g, dst, layer, mip, write, 0));
    VkDescriptorSet set;
    CHECK(resolve_input12(g, samples, read, &set));
    const VkRect2D rect = {{(int32_t)area[2], (int32_t)area[3]}, {area[4], area[5]}};
    const VkRenderingAttachmentInfoKHR attachment = {.sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO_KHR,
        .imageView = target, .imageLayout = write, .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
        .loadOp = whole ? VK_ATTACHMENT_LOAD_OP_DONT_CARE : VK_ATTACHMENT_LOAD_OP_LOAD};
    const int stencil = depth && (dsv_range12(dst).aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT);
    VkRenderingAttachmentInfoKHR kept = attachment;
    kept.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
    const VkRenderingInfoKHR info = {.sType = VK_STRUCTURE_TYPE_RENDERING_INFO_KHR, .renderArea = rect,
        .layerCount = 1, .colorAttachmentCount = !depth, .pColorAttachments = depth ? NULL : &attachment,
        .pDepthAttachment = depth ? &attachment : NULL, .pStencilAttachment = stencil ? &kept : NULL};
    black_stats_render(g, &info);
    ++g->pass_serial12;
    begin_rendering12(g->tiles.begin, g->cmd, &info);
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, g->resolver12->layout, 0, 1, &set, 0, NULL);
    const VkViewport viewport = {(float)area[2], (float)area[3], (float)area[4], (float)area[5], 0, 1};
    vkCmdSetViewport(g->cmd, 0, 1, &viewport);
    vkCmdSetScissor(g->cmd, 0, 1, &rect);
    const int32_t move[] = {(int32_t)area[0] - (int32_t)area[2], (int32_t)area[1] - (int32_t)area[3]};
    vkCmdPushConstants(g->cmd, g->resolver12->layout, VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(move), move);
    vkCmdDraw(g->cmd, 3, 1, 0, 0);
    end_rendering12(g->tiles.end, g->cmd);
    gpu_pass_end(&g->stats, g->cmd);
    // The next draw binds all its state again.
    if (g->draw)
        g->draw->recorder.cmd = VK_NULL_HANDLE;
    forget_sets12(g);
    ++g->stats.frame.ops.resolves;
    src->batch = dst->batch = g->batch;
    dst->missing_mips &= ~(1u << mip);
    return VK_SUCCESS;
}
