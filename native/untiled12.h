#pragma once
// A tiler splits a pass that has some geometry into tiles, and then reads and
// writes back all of its images one tile at a time, whatever little is drawn. The
// driver of an Adreno chooses that from two draws on, but not for a pass with a
// geometry shader, which it draws directly into memory. An empty draw with one,
// recorded once the pass is known, makes it do the same with any other pass.
// It has neither vertices nor a rasterizer, so it changes no image.
//   #version 460
//   void main() { gl_Position = vec4(0); }
static const uint32_t untiled_vertex12[] = {
    0x7230203, 0x10300, 0x8000b, 0x14, 0x0, 0x20011, 0x1, 0x6000b, 0x1, 0x4c534c47, 0x6474732e, 0x3035342e,
    0x0, 0x3000e, 0x0, 0x1, 0x6000f, 0x0, 0x4, 0x6e69616d, 0x0, 0xd, 0x30047, 0xb, 0x2, 0x50048, 0xb, 0x0,
    0xb, 0x0, 0x50048, 0xb, 0x1, 0xb, 0x1, 0x50048, 0xb, 0x2, 0xb, 0x3, 0x50048, 0xb, 0x3, 0xb, 0x4, 0x20013,
    0x2, 0x30021, 0x3, 0x2, 0x30016, 0x6, 0x20, 0x40017, 0x7, 0x6, 0x4, 0x40015, 0x8, 0x20, 0x0, 0x4002b, 0x8,
    0x9, 0x1, 0x4001c, 0xa, 0x6, 0x9, 0x6001e, 0xb, 0x7, 0x6, 0xa, 0xa, 0x40020, 0xc, 0x3, 0xb, 0x4003b, 0xc,
    0xd, 0x3, 0x40015, 0xe, 0x20, 0x1, 0x4002b, 0xe, 0xf, 0x0, 0x4002b, 0x6, 0x10, 0x0, 0x7002c, 0x7, 0x11,
    0x10, 0x10, 0x10, 0x10, 0x40020, 0x12, 0x3, 0x7, 0x50036, 0x2, 0x4, 0x0, 0x3, 0x200f8, 0x5, 0x50041, 0x12,
    0x13, 0xd, 0xf, 0x3003e, 0x13, 0x11, 0x100fd, 0x10038,
};
//   #version 460
//   layout(points) in; layout(points, max_vertices = 1) out;
//   void main() { gl_Position = vec4(0); EmitVertex(); }
static const uint32_t untiled_geometry12[] = {
    0x7230203, 0x10300, 0x8000b, 0x14, 0x0, 0x20011, 0x2, 0x6000b, 0x1, 0x4c534c47, 0x6474732e, 0x3035342e,
    0x0, 0x3000e, 0x0, 0x1, 0x6000f, 0x3, 0x4, 0x6e69616d, 0x0, 0xd, 0x30010, 0x4, 0x13, 0x40010, 0x4, 0x0,
    0x1, 0x30010, 0x4, 0x1b, 0x40010, 0x4, 0x1a, 0x1, 0x30047, 0xb, 0x2, 0x50048, 0xb, 0x0, 0xb, 0x0, 0x50048,
    0xb, 0x1, 0xb, 0x1, 0x50048, 0xb, 0x2, 0xb, 0x3, 0x50048, 0xb, 0x3, 0xb, 0x4, 0x20013, 0x2, 0x30021, 0x3,
    0x2, 0x30016, 0x6, 0x20, 0x40017, 0x7, 0x6, 0x4, 0x40015, 0x8, 0x20, 0x0, 0x4002b, 0x8, 0x9, 0x1, 0x4001c,
    0xa, 0x6, 0x9, 0x6001e, 0xb, 0x7, 0x6, 0xa, 0xa, 0x40020, 0xc, 0x3, 0xb, 0x4003b, 0xc, 0xd, 0x3, 0x40015,
    0xe, 0x20, 0x1, 0x4002b, 0xe, 0xf, 0x0, 0x4002b, 0x6, 0x10, 0x0, 0x7002c, 0x7, 0x11, 0x10, 0x10, 0x10,
    0x10, 0x40020, 0x12, 0x3, 0x7, 0x50036, 0x2, 0x4, 0x0, 0x3, 0x200f8, 0x5, 0x50041, 0x12, 0x13, 0xd, 0xf,
    0x3003e, 0x13, 0x11, 0x100da, 0x100fd, 0x10038,
};

typedef struct UntiledHint12 {
    struct UntiledHint12 *next;
    TileLayout targets;
    int legacy; // For a VkRenderPass.
    VkPipeline pipeline; // Null when the driver refused it.
} UntiledHint12;

static void free_untiled12(Gpu *g) {
    struct Draw *d = g->draw;
    while (d->untiled12) {
        UntiledHint12 *hint = d->untiled12;
        d->untiled12 = hint->next;
        vkDestroyPipeline(g->device, hint->pipeline, NULL);
        free(hint);
    }
    vkDestroyPipelineLayout(g->device, d->untiled_layout12, NULL);
}

static void count_sync12(Gpu *g, Variant *v, uint64_t start, int fixed);

static VkResult create_untiled12(Gpu *g, UntiledHint12 *hint, VkRenderPass pass) {
    struct Draw *d = g->draw;
    if (!d->untiled_layout12) {
        VkPipelineLayoutCreateInfo empty = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
        CHECK(vkCreatePipelineLayout(g->device, &empty, NULL, &d->untiled_layout12));
    }
    VkShaderModule modules[2] = {VK_NULL_HANDLE, VK_NULL_HANDLE};
    VkShaderModuleCreateInfo code = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
        .codeSize = sizeof(untiled_vertex12), .pCode = untiled_vertex12};
    VkResult rc = vkCreateShaderModule(g->device, &code, NULL, &modules[0]);
    code.codeSize = sizeof(untiled_geometry12);
    code.pCode = untiled_geometry12;
    if (!rc)
        rc = vkCreateShaderModule(g->device, &code, NULL, &modules[1]);
    if (!rc) {
        const VkPipelineShaderStageCreateInfo stages[2] = {
            {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
             .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = modules[0], .pName = "main"},
            {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
             .stage = VK_SHADER_STAGE_GEOMETRY_BIT, .module = modules[1], .pName = "main"}};
        VkPipelineVertexInputStateCreateInfo vi = {.sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
        VkPipelineInputAssemblyStateCreateInfo ia = {.sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
            .topology = VK_PRIMITIVE_TOPOLOGY_POINT_LIST};
        VkPipelineRasterizationStateCreateInfo rs = {.sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
            .rasterizerDiscardEnable = VK_TRUE, .lineWidth = 1};
        VkPipelineRenderingCreateInfoKHR rendering = tile_pipeline(&hint->targets);
        VkGraphicsPipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
            .pNext = pass ? NULL : &rendering, .renderPass = pass, .stageCount = 2, .pStages = stages, .pVertexInputState = &vi,
            .pInputAssemblyState = &ia, .pRasterizationState = &rs, .layout = d->untiled_layout12};
        rc = vkCreateGraphicsPipelines(g->device, g->cache12, 1, &info, NULL, &hint->pipeline);
        // A trial asks for it when the rest may be compiled and saved already.
        count_sync12(g, NULL, 0, 0);
    }
    for (unsigned i = 0; i < 2; ++i)
        vkDestroyShaderModule(g->device, modules[i], NULL);
    return rc;
}

static VkPipeline untiled_pass12(Gpu *g, const TileLayout *targets, VkRenderPass pass) {
    struct Draw *d = g->draw;
    for (UntiledHint12 *hint = d->untiled12; hint; hint = hint->next)
        if (hint->legacy == !!pass && !memcmp(&hint->targets, targets, sizeof(*targets)))
            return hint->pipeline;
    UntiledHint12 *hint = calloc(1, sizeof(*hint));
    if (!hint)
        return VK_NULL_HANDLE;
    hint->targets = *targets;
    hint->legacy = !!pass;
    if (create_untiled12(g, hint, pass))
        hint->pipeline = VK_NULL_HANDLE;
    hint->next = d->untiled12;
    d->untiled12 = hint;
    return hint->pipeline;
}

static VkPipeline untiled_pipeline12(Gpu *g, const TileLayout *targets) {
    return untiled_pass12(g, targets, VK_NULL_HANDLE);
}

// BLACK_UNTILED11: 0 leaves the choice to the driver, 1 draws a Direct3D 11 pass
// directly where trial11.h finds that it takes less time, and 2 every pass.
// BLACK_TRIAL12 can change between them.
static int untiled_mode11(const Gpu *g) {
    static int mode = -1;
    if (mode < 0) {
        const char *flag = getenv("BLACK_UNTILED11");
        mode = flag && *flag >= '0' && *flag <= '2' && !flag[1] ? *flag - '0' : 1;
    }
    if (!g->tiles.adreno || !g->geometry12 || !mode)
        return 0;
    return trial_off12(TRIAL_UNTILED12) ? 0 : trial_off12(TRIAL_ALL_UNTILED12) ? 2 : mode;
}

// BLACK_UNTILED12: up to how many vertices a pass is drawn directly. 0 leaves
// the choice to the driver. Without it tuner12.h chooses.
static uint64_t untiled_limit12(void) {
    static int64_t limit = -1;
    if (limit < 0) {
        const char *text = getenv("BLACK_UNTILED12");
        limit = text ? strtoll(text, NULL, 10) : INT64_MAX;
        if (limit < 0)
            limit = 0;
    }
    return (uint64_t)limit;
}

static int wants_untiled12(const Gpu *g) {
    const PassLoad12 *load = &g->tiles.load;
    if (!g->tiles.adreno || !g->geometry12 || !untiled_limit12() || load->draws < 2)
        return 0;
    if (trial_off12(TRIAL_UNTILED12) || (trial_off12(TRIAL_DEPTH_ONLY12) && !g->draw->targets.layout.count))
        return 0;
    return trial_off12(TRIAL_ALL_UNTILED12) || (load->vertices <= untiled_limit12() && !leaves_to_driver12(g));
}

// Called with the pass still open.
static void end_untiled12(Gpu *g) {
    choose_tuner12(g);
    if (!wants_untiled12(g))
        return;
    VkPipeline pipeline = untiled_pipeline12(g, &g->draw->targets.layout);
    if (g->draw->tuner12)
        *(pipeline ? &g->draw->tuner12->drawn : &g->draw->tuner12->refused) = 1;
    if (!pipeline)
        return;
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    vkCmdDraw(g->cmd, 1, 0, 0, 0);
    // Its fixed state takes the place of what the last draw had set.
    g->draw->recorder.cmd = VK_NULL_HANDLE;
}
