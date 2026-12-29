#pragma once
#include "upscale_spv.h"

// The logical swap images stay at the guest's resolution. Each slot owns its
// final image. Only two-pass FSR needs a shared EASU intermediate. The slot
// still owns the IOSurface/AHB publication and fences.
typedef struct Upscale {
    VkExtent3D extent;
    VkRect2D content;
    Target output[3], intermediate;
    VkImageView source[3];
    VkDescriptorSet input[3], sharpen;
    VkDescriptorSetLayout bindings;
    VkDescriptorPool pool;
    VkSampler sampler;
    VkPipelineLayout layout;
    VkRenderPass pass;
    VkPipeline scale, rcas;
    float sharpness;
    int fsr, fused, capture;
} Upscale;

typedef struct {
    float origin[2], scale[2], sharpness;
} FilterConstants;

typedef struct {
    FilterConstants filter;
    uint32_t width, height;
} FusedConstants;

static void free_upscale(Gpu *g) {
    Upscale *u = g->upscale;
    if (!u)
        return;
    VkDevice device = g->device;
    vkDestroyPipeline(device, u->scale, NULL);
    vkDestroyPipeline(device, u->rcas, NULL);
    vkDestroyPipelineLayout(device, u->layout, NULL);
    vkDestroyDescriptorPool(device, u->pool, NULL);
    vkDestroyDescriptorSetLayout(device, u->bindings, NULL);
    vkDestroySampler(device, u->sampler, NULL);
    for (uint32_t i = 0; i <= g->target_count; ++i) {
        Target *t = i == g->target_count ? &u->intermediate : &u->output[i];
        if (i < g->target_count)
            vkDestroyImageView(device, u->source[i], NULL);
        vkDestroyFramebuffer(device, t->fb, NULL);
        vkDestroyImageView(device, t->view, NULL);
        vkDestroyImage(device, t->image, NULL);
        free_device_memory(g, t->texture);
    }
    vkDestroyRenderPass(device, u->pass, NULL);
    free(u);
}

// A triangle that covers the whole target.
static int screen_pipeline(Gpu *g, const uint32_t *code, size_t bytes, VkPipelineLayout layout,
                           VkRenderPass pass, VkSampleCountFlagBits count, VkPipeline *out) {
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                       .codeSize = sizeof(upscale_vertex), .pCode = upscale_vertex};
    VkPipelineShaderStageCreateInfo stages[2] = {
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_VERTEX_BIT, .pName = "main"},
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .pName = "main"}};
    CHECK(vkCreateShaderModule(g->device, &module, NULL, &stages[0].module));
    module.pCode = code;
    module.codeSize = bytes;
    VkResult result = vkCreateShaderModule(g->device, &module, NULL, &stages[1].module);
    if (result == VK_SUCCESS) {
        VkPipelineVertexInputStateCreateInfo vertex = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
        VkPipelineInputAssemblyStateCreateInfo assembly = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
            .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
        VkPipelineViewportStateCreateInfo viewport = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
            .viewportCount = 1, .scissorCount = 1};
        VkPipelineRasterizationStateCreateInfo raster = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1};
        VkPipelineMultisampleStateCreateInfo samples = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
            .rasterizationSamples = count};
        VkPipelineColorBlendAttachmentState color = {.colorWriteMask = 15};
        VkPipelineColorBlendStateCreateInfo blend = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
            .attachmentCount = 1, .pAttachments = &color};
        VkDynamicState states[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
        VkPipelineDynamicStateCreateInfo dynamic = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
            .dynamicStateCount = 2, .pDynamicStates = states};
        VkGraphicsPipelineCreateInfo info = {
            .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
            .stageCount = 2, .pStages = stages, .pVertexInputState = &vertex,
            .pInputAssemblyState = &assembly, .pViewportState = &viewport,
            .pRasterizationState = &raster, .pMultisampleState = &samples,
            .pColorBlendState = &blend, .pDynamicState = &dynamic,
            .layout = layout, .renderPass = pass};
        result = vkCreateGraphicsPipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, out);
        vkDestroyShaderModule(g->device, stages[1].module, NULL);
    }
    vkDestroyShaderModule(g->device, stages[0].module, NULL);
    return result;
}

static int upscale_pipeline(Gpu *g, const uint32_t *code, size_t bytes, VkPipeline *out) {
    Upscale *u = g->upscale;
    return screen_pipeline(g, code, bytes, u->layout, u->pass, VK_SAMPLE_COUNT_1_BIT, out);
}

static int fused_pipeline(Gpu *g) {
    Upscale *u = g->upscale;
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                       .codeSize = sizeof(upscale_fused), .pCode = upscale_fused};
    VkComputePipelineCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                  .stage = VK_SHADER_STAGE_COMPUTE_BIT, .pName = "main"},
        .layout = u->layout};
    CHECK(vkCreateShaderModule(g->device, &module, NULL, &info.stage.module));
    VkResult result = vkCreateComputePipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, &u->scale);
    vkDestroyShaderModule(g->device, info.stage.module, NULL);
    return result;
}

static int upscale_image(Gpu *g, Target *t, VkExtent3D extent, int guest) {
    VkImageCreateInfo image = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D,
        .format = VK_FORMAT_R8G8B8A8_UNORM, .extent = extent, .mipLevels = 1, .arrayLayers = 1,
        .samples = VK_SAMPLE_COUNT_1_BIT, .tiling = VK_IMAGE_TILING_OPTIMAL,
        .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT};
    if (guest) {
        image.usage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        if (g->mutable_swap)
            image.flags = VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    }
    CHECK(black_create_image(g->physical, g->device, &image, &t->image));
    VkMemoryRequirements req;
    vkGetImageMemoryRequirements(g->device, t->image, &req);
    CHECK(allocate(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &t->texture));
    return vkBindImageMemory(g->device, t->image, t->texture, 0);
}

static int upscale_view(Gpu *g, VkImage image, VkImageView *view) {
    VkImageViewCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = image, .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = VK_FORMAT_R8G8B8A8_UNORM, .subresourceRange = rgba};
    return vkCreateImageView(g->device, &info, NULL, view);
}

static int upscale_attachment(Gpu *g, Target *t, VkExtent3D extent) {
    CHECK(upscale_view(g, t->image, &t->view));
    if (g->upscale->fused)
        return VK_SUCCESS;
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = g->upscale->pass,
                                  .attachmentCount = 1, .pAttachments = &t->view,
                                  .width = extent.width, .height = extent.height, .layers = 1};
    return vkCreateFramebuffer(g->device, &fb, NULL, &t->fb);
}

static int upscale_input(Gpu *g, VkImageView view, VkImageView dst, VkDescriptorSet *set) {
    Upscale *u = g->upscale;
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                                         .descriptorPool = u->pool, .descriptorSetCount = 1,
                                         .pSetLayouts = &u->bindings};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, set));
    VkDescriptorImageInfo input = {u->sampler, view, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
    VkDescriptorImageInfo output = {VK_NULL_HANDLE, dst, VK_IMAGE_LAYOUT_GENERAL};
    VkWriteDescriptorSet writes[] = {
        {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = *set, .descriptorCount = 1,
         .descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, .pImageInfo = &input},
        {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = *set, .dstBinding = 1,
         .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, .pImageInfo = &output}};
    vkUpdateDescriptorSets(g->device, u->fused ? 2 : 1, writes, 0, NULL);
    return VK_SUCCESS;
}

static int fused_supported(Gpu *g) {
    const Adapter *a = g->adapter;
    if (!a->storage_rgba8 || !(a->queue_flags & VK_QUEUE_COMPUTE_BIT) ||
        a->limits.maxComputeWorkGroupInvocations < 256)
        return 0;
#ifdef BLACK_DISPLAY
    // The gralloc combination of storage and compositor overlay can fail even
    // with RGBA8 storage support. Keep the first slot if allocation succeeds.
    if (g->display && (!g->local_gpu || g->presenter))
        return allocate_framebuffer(g, g->upscale->extent, 1) == VK_SUCCESS;
#endif
    return 1;
}

static int cubic_supported(Gpu *g) {
    if (!g->filter_cubic)
        return 0;
    VkFormatProperties rgba;
    black_format_properties(g->physical, VK_FORMAT_R8G8B8A8_UNORM, &rgba);
    if (!(rgba.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_CUBIC_BIT_EXT))
        return 0;
    VkPhysicalDeviceImageViewImageFormatInfoEXT view = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_VIEW_IMAGE_FORMAT_INFO_EXT,
        .imageViewType = VK_IMAGE_VIEW_TYPE_2D};
    VkPhysicalDeviceImageFormatInfo2 info = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2, .pNext = &view,
        .format = VK_FORMAT_R8G8B8A8_UNORM, .type = VK_IMAGE_TYPE_2D, .tiling = VK_IMAGE_TILING_OPTIMAL,
        .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT |
                 VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT};
    VkFilterCubicImageViewImageFormatPropertiesEXT cubic = {
        .sType = VK_STRUCTURE_TYPE_FILTER_CUBIC_IMAGE_VIEW_IMAGE_FORMAT_PROPERTIES_EXT};
    VkImageFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2, .pNext = &cubic};
    if (vkGetPhysicalDeviceImageFormatProperties2(g->physical, &info, &props) || !cubic.filterCubic)
        return 0;
    // The export path may still disable mutable swap images during allocation.
    if (!g->adapter->color11[1])
        return 1;
    info.flags = VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    return !vkGetPhysicalDeviceImageFormatProperties2(g->physical, &info, &props) && cubic.filterCubic;
}

static int init_upscale(Gpu *g, uint32_t width, uint32_t height) {
    const char *mode = getenv("BLACK_UPSCALE"), *size = getenv("BLACK_OUTPUT_SIZE");
    if (!mode || !*mode)
        return VK_SUCCESS;
    // SurfaceControl already scales the registered AHB to the Android window.
    // A capture sees that original buffer, before any compositor processing.
    if (!strcmp(mode, "surface")) {
        fprintf(stderr, "Vulkan upscale=surface input=%ux%u passes=0\n", width, height);
        return VK_SUCCESS;
    }
    int fused = !strcmp(mode, "fsr1-fused");
    int fsr = fused || !strcmp(mode, "fsr1");
    int cubic = !strcmp(mode, "cubic");
    unsigned w, h, hz;
    char extra;
    if (!size || !*size) {
        // BLACK_RENDER_SCALE shrinks the guest desktop. Recover the requested
        // output mode here without applying that factor to guest textures.
        if ((!fused && !cubic) || !getenv("BLACK_RENDER_SCALE"))
            return VK_SUCCESS;
        const char *display = getenv("BLACK_DISPLAY_MODE");
        if (!display)
            display = "1920x1080@60";
        if (sscanf(display, "%4ux%4u@%3u%c", &w, &h, &hz, &extra) != 3 ||
            w < 320 || h < 200 || hz < 24 || hz > 360)
            return VK_ERROR_INITIALIZATION_FAILED;
    } else if (sscanf(size, "%4ux%4u%c", &w, &h, &extra) != 2)
        return VK_ERROR_INITIALIZATION_FAILED;
    if ((!fsr && !cubic && strcmp(mode, "bilinear")) || !w || !h || w > 4096 || h > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (width == w && height == h)
        return VK_SUCCESS;
    Upscale *u = g->upscale = calloc(1, sizeof(*u));
    if (!u)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    u->fsr = fsr;
    u->extent = (VkExtent3D){w, h, 1};
    uint32_t cw = w, ch = h;
    if (w * height > h * width)
        cw = (h * width + height / 2) / height;
    else
        ch = (w * height + width / 2) / width;
    // The nearest representable rectangle still needs at least one texel per axis.
    if (!cw)
        cw = 1;
    if (!ch)
        ch = 1;
    u->content = (VkRect2D){{(w - cw) / 2, (h - ch) / 2}, {cw, ch}};
    const char *value = getenv("BLACK_SHARPNESS");
    char *end;
    u->sharpness = 0.5f;
    if (fsr && value && *value) {
        u->sharpness = strtof(value, &end);
        if (*end || !(u->sharpness >= 0 && u->sharpness <= 1))
            return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (fused && u->sharpness && !(u->fused = fused_supported(g))) {
        fprintf(stderr, "Vulkan fsr1-fused storage unavailable, falling back to fsr1\n");
        mode = "fsr1";
    }
    if (cubic && !cubic_supported(g)) {
        fprintf(stderr, "Vulkan cubic unavailable, falling back to bilinear\n");
        mode = "bilinear";
        cubic = 0;
    }
    fprintf(stderr, "Vulkan upscale=%s input=%ux%u output=%ux%u content=%ux%u+%d+%d sharpness=%.3f\n",
            mode, width, height, w, h, cw, ch, u->content.offset.x, u->content.offset.y,
            fsr ? u->sharpness : 0);
    VkAttachmentDescription color = {
        .format = VK_FORMAT_R8G8B8A8_UNORM, .samples = VK_SAMPLE_COUNT_1_BIT,
        .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
        .stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE, .stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE,
        .initialLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        .finalLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    VkAttachmentReference ref = {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
                                .colorAttachmentCount = 1, .pColorAttachments = &ref};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
                                   .attachmentCount = 1, .pAttachments = &color,
                                   .subpassCount = 1, .pSubpasses = &sub};
    if (!u->fused)
        CHECK(create_draw_pass(g->device, &g->stats, &pass, &u->pass));
    VkFilter filter = cubic ? VK_FILTER_CUBIC_EXT : VK_FILTER_LINEAR;
    VkSamplerCreateInfo sampler = {.sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
                                   .magFilter = filter, .minFilter = filter,
                                   .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE};
    CHECK(vkCreateSampler(g->device, &sampler, NULL, &u->sampler));
    VkShaderStageFlags stage = u->fused ? VK_SHADER_STAGE_COMPUTE_BIT : VK_SHADER_STAGE_FRAGMENT_BIT;
    VkDescriptorSetLayoutBinding binding[] = {
        {0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1, stage, NULL},
        {1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 1, stage, NULL}};
    VkDescriptorSetLayoutCreateInfo bindings = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                                               .bindingCount = u->fused ? 2 : 1, .pBindings = binding};
    CHECK(vkCreateDescriptorSetLayout(g->device, &bindings, NULL, &u->bindings));
    VkDescriptorPoolSize count[] = {{binding[0].descriptorType, g->target_count + 1},
                                    {binding[1].descriptorType, g->target_count}};
    VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                                       .maxSets = count[0].descriptorCount, .poolSizeCount = bindings.bindingCount,
                                       .pPoolSizes = count};
    CHECK(vkCreateDescriptorPool(g->device, &pool, NULL, &u->pool));
    VkPushConstantRange constants = {stage, 0, u->fused ? sizeof(FusedConstants) : sizeof(FilterConstants)};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                                         .setLayoutCount = 1, .pSetLayouts = &u->bindings,
                                         .pushConstantRangeCount = 1, .pPushConstantRanges = &constants};
    CHECK(vkCreatePipelineLayout(g->device, &layout, NULL, &u->layout));
    if (u->fused)
        return fused_pipeline(g);
    if (!fsr)
        return upscale_pipeline(g, upscale_bilinear, sizeof(upscale_bilinear), &u->scale);
    CHECK(upscale_pipeline(g, upscale_easu, sizeof(upscale_easu), &u->scale));
    if (!u->sharpness)
        return VK_SUCCESS;
    VkExtent3D inner = {cw, ch, 1};
    CHECK(upscale_image(g, &u->intermediate, inner, 0));
    CHECK(upscale_attachment(g, &u->intermediate, inner));
    CHECK(upscale_input(g, u->intermediate.view, VK_NULL_HANDLE, &u->sharpen));
    return upscale_pipeline(g, upscale_rcas, sizeof(upscale_rcas), &u->rcas);
}

static int upscale_target(Gpu *g, uint32_t width, uint32_t height) {
    if (g->current->image || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    unsigned index = g->current - g->targets;
    if (g->target_count > 1 && !index)
        CHECK(init_upscale(g, width, height));
    Upscale *u = g->upscale;
    if (!u)
        return black_gpu_target11(g, width, height, 28);

    // Allocate the final image through the same native export path as 1:1.
    CHECK(create_target(g, u->extent.width, u->extent.height, 28, u->fused));
    Target *slot = g->current, *out = &u->output[index];
    out->image = slot->image;
    out->texture = slot->texture;
#ifdef BLACK_DISPLAY
    out->frame = slot->frame; // Borrowed for the foreign queue ownership transfer.
#endif
    slot->image = VK_NULL_HANDLE;
    slot->texture = VK_NULL_HANDLE;
    g->extent = (VkExtent3D){width, height, 1};
    CHECK(upscale_attachment(g, out, u->extent));
    CHECK(upscale_image(g, slot, g->extent, 1));
    CHECK(upscale_view(g, slot->image, &u->source[index]));
    return upscale_input(g, u->source[index], out->view, &u->input[index]);
}

static int fused_pass(Gpu *g, Target *dst, VkDescriptorSet input) {
    Upscale *u = g->upscale;
    CHECK(prepare_image(g, dst, VK_IMAGE_LAYOUT_GENERAL));
    VkExtent2D area = {u->extent.width, u->extent.height};
#ifdef BLACK_GPU_PASS_TIMING
    gpu_pass_begin(&g->stats, g->cmd, area, &dst->view, 1, VK_NULL_HANDLE, (AttachmentOps){0});
#else
    ++g->stats.frame.passes;
#endif
    ++g->stats.frame.pipelines;
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, u->scale);
    forget_sets12(g);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, u->layout, 0, 1, &input, 0, NULL);
    VkRect2D r = u->content;
    FusedConstants constants = {{{r.offset.x, r.offset.y},
                                 {(float)g->extent.width / r.extent.width, (float)g->extent.height / r.extent.height},
                                 u->sharpness}, r.extent.width, r.extent.height};
    vkCmdPushConstants(g->cmd, u->layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof(constants), &constants);
    vkCmdDispatch(g->cmd, (area.width + 13) / 14, (area.height + 13) / 14, 1);
#ifdef BLACK_GPU_PASS_TIMING
    gpu_pass_end(&g->stats, g->cmd);
#endif
    return VK_SUCCESS;
}

static int upscale_pass(Gpu *g, Target *dst, VkDescriptorSet input, VkPipeline pipeline) {
    Upscale *u = g->upscale;
    CHECK(prepare_image(g, dst, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    VkRect2D rect = u->content;
    VkExtent2D area = {u->extent.width, u->extent.height};
    if (dst == &u->intermediate) {
        area = rect.extent;
        rect.offset = (VkOffset2D){0, 0};
    }
    VkClearValue black = {.color.float32 = {0, 0, 0, 1}};
    VkRenderPassBeginInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
                                  .renderPass = u->pass, .framebuffer = dst->fb,
                                  .renderArea.extent = area,
                                  .clearValueCount = 1, .pClearValues = &black};
    count_draw_pass(&g->stats, g->cmd, area, &dst->view, 1, VK_NULL_HANDLE, u->pass);
    ++g->pass_serial12;
    vkCmdBeginRenderPass(g->cmd, &pass, VK_SUBPASS_CONTENTS_INLINE);
    ++g->stats.frame.pipelines;
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    forget_sets12(g);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, u->layout, 0, 1, &input, 0, NULL);
    VkViewport viewport = {rect.offset.x, rect.offset.y, rect.extent.width, rect.extent.height, 0, 1};
    vkCmdSetViewport(g->cmd, 0, 1, &viewport);
    vkCmdSetScissor(g->cmd, 0, 1, &rect);
    FilterConstants constants = {{viewport.x, viewport.y},
                                 {(u->fsr ? g->extent.width : 1) / viewport.width,
                                  (u->fsr ? g->extent.height : 1) / viewport.height},
                                 u->sharpness};
    vkCmdPushConstants(g->cmd, u->layout, VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(constants), &constants);
    vkCmdDraw(g->cmd, 3, 1, 0, 0);
    vkCmdEndRenderPass(g->cmd);
    gpu_pass_end(&g->stats, g->cmd);
    return VK_SUCCESS;
}

static int record_upscale(Gpu *g) {
    // Preserve the unscaled Present error for a slot that was never rendered.
    if (g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED)
        return VK_ERROR_INITIALIZATION_FAILED;
    Upscale *u = g->upscale;
    unsigned index = g->current - g->targets;
    Target *out = &u->output[index];
    CHECK(prepare(g, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL));
    if (u->fused)
        CHECK(fused_pass(g, out, u->input[index]));
    else
        CHECK(upscale_pass(g, u->rcas ? &u->intermediate : out, u->input[index], u->scale));
    if (u->rcas) {
        CHECK(prepare_image(g, &u->intermediate, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL));
        CHECK(upscale_pass(g, out, u->sharpen, u->rcas));
    }
    if (u->capture) {
        VkBufferImageCopy copy;
        uint32_t pitch = u->extent.width * 4;
        CHECK(placed(&g->readback, 0, pitch, u->extent, (TexelBlock){4, 1}, &copy));
        CHECK(prepare_image(g, out, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
        ++g->stats.frame.full_copies;
        vkCmdCopyImageToBuffer(g->cmd, out->image, out->layout, g->readback.buffer, 1, &copy);
        g->offset = 0;
        g->pitch = pitch;
        g->copied = 1;
        u->capture = 0;
    }
    return VK_SUCCESS;
}

static VkExtent3D output_extent(const Gpu *g) {
    return g->upscale ? g->upscale->extent : g->extent;
}

// Explicit frame captures are independent of guest-visible readback requests.
int black_gpu_capture_staging(Gpu *g, uint32_t *width, uint32_t *height) {
    VkExtent3D size = output_extent(g);
    *width = size.width;
    *height = size.height;
    size_t bytes = (size_t)size.width * size.height * 4;
    // The buffer of the first capture serves the others of the same chain.
    if (g->readback.mapped && g->readback.size == bytes)
        return VK_SUCCESS;
    return black_gpu_staging_bytes(g, bytes);
}

int black_gpu_capture_request(Gpu *g) {
    if (!g->upscale)
        return black_gpu_copy(g);
    if (g->copied || g->upscale->capture)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->upscale->capture = 1;
    return VK_SUCCESS;
}
