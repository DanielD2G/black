#pragma once

// Gives back its samples to an image whose last pass did not store them. Each one
// takes the average that the resolve of that pass left in another image. It only
// runs when a game stops clearing what it had always cleared, see samples.rs, so
// what it needs is made for that one time and lives as long as the device.
typedef struct Fill12 {
    struct Fill12 *next;
    VkRenderPass pass;
    VkFramebuffer fb;
    VkSampler sampler;
    VkDescriptorSetLayout bindings;
    VkDescriptorPool pool;
    VkDescriptorSet set;
    VkPipelineLayout layout;
    VkPipeline pipeline;
} Fill12;

static void free_fills12(Gpu *g) {
    while (g->fills12) {
        Fill12 *f = g->fills12;
        g->fills12 = f->next;
        vkDestroyPipeline(g->device, f->pipeline, NULL);
        vkDestroyPipelineLayout(g->device, f->layout, NULL);
        vkDestroyDescriptorPool(g->device, f->pool, NULL);
        vkDestroyDescriptorSetLayout(g->device, f->bindings, NULL);
        vkDestroySampler(g->device, f->sampler, NULL);
        vkDestroyFramebuffer(g->device, f->fb, NULL);
        vkDestroyRenderPass(g->device, f->pass, NULL);
        free(f);
    }
}

static int fill_target12(Gpu *g, Fill12 *f, const Surface12 *s, VkFormat format, VkImageView view) {
    const VkImageLayout use = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    VkAttachmentDescription color = {
        .format = format, .samples = s->samples,
        .loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE, .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
        .stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE, .stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE,
        .initialLayout = use, .finalLayout = use};
    VkAttachmentReference ref = {0, use};
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
                                .colorAttachmentCount = 1, .pColorAttachments = &ref};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
                                   .attachmentCount = 1, .pAttachments = &color,
                                   .subpassCount = 1, .pSubpasses = &sub};
    CHECK(vkCreateRenderPass(g->device, &pass, NULL, &f->pass));
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = f->pass, .attachmentCount = 1, .pAttachments = &view,
                                  .width = s->extent.width, .height = s->extent.height, .layers = 1};
    return vkCreateFramebuffer(g->device, &fb, NULL, &f->fb);
}

static int fill_source12(Gpu *g, Fill12 *f, VkImageView view) {
    VkSamplerCreateInfo sampler = {.sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
                                   .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
                                   .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE};
    CHECK(vkCreateSampler(g->device, &sampler, NULL, &f->sampler));
    const VkDescriptorType type = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
    VkDescriptorSetLayoutBinding binding = {0, type, 1, VK_SHADER_STAGE_FRAGMENT_BIT, NULL};
    VkDescriptorSetLayoutCreateInfo bindings = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                                               .bindingCount = 1, .pBindings = &binding};
    CHECK(vkCreateDescriptorSetLayout(g->device, &bindings, NULL, &f->bindings));
    VkDescriptorPoolSize size = {type, 1};
    VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                                       .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size};
    CHECK(vkCreateDescriptorPool(g->device, &pool, NULL, &f->pool));
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                                         .descriptorPool = f->pool, .descriptorSetCount = 1,
                                         .pSetLayouts = &f->bindings};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, &f->set));
    VkDescriptorImageInfo image = {f->sampler, view, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
    VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = f->set,
                                  .descriptorCount = 1, .descriptorType = type, .pImageInfo = &image};
    vkUpdateDescriptorSets(g->device, 1, &write, 0, NULL);
    VkPushConstantRange constants = {VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(FilterConstants)};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                                         .setLayoutCount = 1, .pSetLayouts = &f->bindings,
                                         .pushConstantRangeCount = 1, .pPushConstantRanges = &constants};
    return vkCreatePipelineLayout(g->device, &layout, NULL, &f->layout);
}

int black_fill_samples12(Gpu *g, Surface12 *s, Surface12 *average, uint32_t format) {
    VkImageView from, to;
    CHECK(own_image12(g, average));
    CHECK(image_view12(g, average, format, VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_SAMPLED_BIT, &from));
    CHECK(image_view12(g, s, format, VK_IMAGE_VIEW_TYPE_2D, rgba, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &to));
    Fill12 *f = calloc(1, sizeof(*f));
    if (!f)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    f->next = g->fills12;
    g->fills12 = f;
    CHECK(fill_target12(g, f, s, dxgi_format12(format), to));
    CHECK(fill_source12(g, f, from));
    CHECK(screen_pipeline(g, upscale_bilinear, sizeof(upscale_bilinear), f->layout, f->pass, s->samples, &f->pipeline));
    CHECK(prepare_image(g, &average->target, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL));
    CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    const VkExtent2D size = {s->extent.width, s->extent.height};
    VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
        .renderPass = f->pass, .framebuffer = f->fb, .renderArea.extent = size};
    ++g->pass_serial12;
    vkCmdBeginRenderPass(g->cmd, &info, VK_SUBPASS_CONTENTS_INLINE);
    VkViewport view = {0, 0, (float)size.width, (float)size.height, 0, 1};
    vkCmdSetViewport(g->cmd, 0, 1, &view);
    vkCmdSetScissor(g->cmd, 0, 1, &info.renderArea);
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, f->pipeline);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, f->layout, 0, 1, &f->set, 0, NULL);
    // It samples the centers of the texels, so no filter changes them.
    FilterConstants constants = {.scale = {1.0f / (float)size.width, 1.0f / (float)size.height}};
    vkCmdPushConstants(g->cmd, f->layout, VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(constants), &constants);
    vkCmdDraw(g->cmd, 3, 1, 0, 0);
    vkCmdEndRenderPass(g->cmd);
    if (g->draw)
        g->draw->recorder.cmd = VK_NULL_HANDLE;
    forget_sets12(g);
    s->batch = average->batch = g->batch;
    if (g->stats.enabled)
        fprintf(stderr, "compat samples12 filled=%ux%u format=%u\n", size.width, size.height, format);
    return VK_SUCCESS;
}
