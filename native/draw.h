#pragma once
#include <math.h>

enum { VARIANT_BUCKETS = 256, MAX_VARIANTS = 4096 };
enum { COLOR_FORMATS = 4 + EXTRA_COLORS12, MSAA_PASSES = 6 * COLOR_FORMATS,
       MRT11 = 9 * COLOR_FORMATS, DEPTH_ONLY11 = MRT11 + 2 * (9 + 27 + 81),
       DEPTH_ONLY12 = DEPTH_ONLY11 + 4, MRT12, PASS_COUNT = MRT12 + MAX_VARIANTS };
typedef struct {
    uint32_t program, cull, ccw, write_mask, depth, lines;
    int32_t bias;
    float slope;
    uint32_t depth_clamp, depth_only;
    struct {
        uint32_t count, formats[MAX_COLORS12], writes[MAX_COLORS12], depth;
    } mrt;
} Raster;

typedef struct {
    const uint32_t *hull, *domain;
    size_t hull_size, domain_size;
    uint32_t points;
} Patch12;

typedef struct Variant {
    struct Variant *next;
    VkPipeline pipeline;
    DescriptorLayout *descriptors;
    unsigned pass;
    uint32_t blend[8], dynamic_blend, depth, stencil, cull, ccw, lines;
    uint32_t depth_clamp, points;
    uint32_t strides[STREAMS], widths[STREAMS], rates[STREAMS], slots, instance_slots, program;
} Variant;

struct Draw {
    VkShaderModule vs, ps, hull, domain;
    VkPipelineCache cache;
    Variant *variants[VARIANT_BUCKETS], *active, *retired;
    uint32_t count, modules;
    float factors[4];
    uint32_t stencil_masks_ref;
    VkRect2D area, scissor;
    VkRenderPass *pass, clear[MRT12];
    unsigned pass_count;
    VkPipelineLayout layout;
    VkPipeline bound;
    uint64_t batch;
};

typedef struct {
    uint32_t location, offset, format, slot, rate;
} Attribute;

static void discard_variants(Gpu *g, Variant **list) {
    while (*list) {
        Variant *item = *list;
        *list = item->next;
        vkDestroyPipeline(g->device, item->pipeline, NULL);
        free(item);
        --g->draw->count;
    }
}

void black_gpu_retire11(Gpu *g, uint32_t program) {
    struct Draw *d = g->draw;
    if (!d)
        return;
    Variant **link = &d->variants[program % VARIANT_BUCKETS];
    while (*link) {
        Variant *item = *link;
        if (item->program != program) {
            link = &item->next;
            continue;
        }
        if (d->active == item)
            d->active = NULL;
        *link = item->next;
        item->next = d->retired;
        d->retired = item;
    }
    if (!g->recording && !g->pending)
        discard_variants(g, &d->retired);
}

static void free_draw(Gpu *g) {
    struct Draw *d = g->draw;
    if (!d)
        return;
    for (uint32_t i = 0; i < VARIANT_BUCKETS; ++i)
        discard_variants(g, &d->variants[i]);
    discard_variants(g, &d->retired);
    vkDestroyShaderModule(g->device, d->vs, NULL);
    vkDestroyShaderModule(g->device, d->ps, NULL);
    vkDestroyShaderModule(g->device, d->hull, NULL);
    vkDestroyShaderModule(g->device, d->domain, NULL);
    vkDestroyPipelineCache(g->device, d->cache, NULL);
    vkDestroyPipelineLayout(g->device, d->layout, NULL);
    discard_depth_pairs(g, VK_NULL_HANDLE, VK_NULL_HANDLE);
    for (uint32_t i = 0; i < g->target_count; ++i) {
        vkDestroyFramebuffer(g->device, g->targets[i].fb, NULL);
        vkDestroyFramebuffer(g->device, g->targets[i].srgb_fb, NULL);
        vkDestroyImageView(g->device, g->targets[i].view, NULL);
        vkDestroyImageView(g->device, g->targets[i].srgb_view, NULL);
    }
    for (unsigned i = 0; i < d->pass_count; ++i)
        vkDestroyRenderPass(g->device, d->pass[i], NULL);
    for (unsigned i = 0; i < MRT12; ++i)
        vkDestroyRenderPass(g->device, d->clear[i], NULL);
    free(d->pass);
    free(d);
}

static VkSampleCountFlagBits draw_samples(const Gpu *g) {
    if (g->format11 == VK_FORMAT_D32_SFLOAT_S8_UINT && g->depth_id11 != UINT32_MAX)
        return (VkSampleCountFlagBits)g->material->objects[g->depth_id11].key.samples;
    return g->draw_surface ? g->draw_surface->samples : VK_SAMPLE_COUNT_1_BIT;
}

static unsigned pass_index(const Gpu *g, VkFormat format) {
    // A D3D12 program fixes every RTV and DSV format, mask and depth write mode.
    if (g->colors12.count)
        return MRT12 + g->colors12.program - 1;
    if (g->colors11.count) {
        // Three possible typed views per offscreen color, in SV_Target order.
        unsigned index = 0;
        for (unsigned j = 0; j < g->colors11.count; ++j) {
            VkFormat f = g->colors11.formats[j];
            index = index * 3 + (f == VK_FORMAT_R8G8B8A8_UNORM ? 0 :
                                 f == VK_FORMAT_R8G8B8A8_SRGB ? 1 : 2);
        }
        index += g->colors11.count == 4 ? 36 : g->colors11.count == 3 ? 9 : 0;
        return MRT11 + 2 * index + (g->depth_id11 != UINT32_MAX);
    }
    if (format == VK_FORMAT_D32_SFLOAT_S8_UINT)
        return DEPTH_ONLY11 + __builtin_ctz(draw_samples(g));
    if (format == VK_FORMAT_D32_SFLOAT)
        return DEPTH_ONLY12;
    unsigned i = format == VK_FORMAT_R8G8B8A8_UNORM ? 0 :
                 format == VK_FORMAT_B8G8R8A8_UNORM ? 1 :
                 format == VK_FORMAT_R8G8B8A8_SRGB ? 2 :
                 format == VK_FORMAT_R16G16B16A16_SFLOAT ? 3 : 4 + extra_color12(format);
    // Four samples support no DSV, writable D32 or read-only D32.
    if (draw_samples(g) == VK_SAMPLE_COUNT_4_BIT)
        return MSAA_PASSES + i + (g->draw_depth12 ? (1 + g->depth_read12) * COLOR_FORMATS : 0);
    if (g->draw_depth12) {
        unsigned base = g->draw_depth12->format == VK_FORMAT_D32_SFLOAT_S8_UINT ? 4 : 2;
        return i + (base + g->depth_read12) * COLOR_FORMATS;
    }
    return g->depth_id11 == UINT32_MAX ? i : i + COLOR_FORMATS;
}

static int render_pass(Gpu *g, struct Draw *d, VkFormat format) {
    unsigned i = pass_index(g, format);
    int depth_only = i >= DEPTH_ONLY11 && i <= DEPTH_ONLY12;
    if (i >= d->pass_count) {
        if (i >= PASS_COUNT)
            return VK_ERROR_INITIALIZATION_FAILED;
        unsigned capacity = (i + 128) & ~127u;
        if (capacity > PASS_COUNT)
            capacity = PASS_COUNT;
        VkRenderPass *passes = realloc(d->pass, sizeof(*passes) * capacity);
        if (!passes)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        memset(passes + d->pass_count, 0, sizeof(*passes) * (capacity - d->pass_count));
        d->pass = passes;
        d->pass_count = capacity;
    }
    if (i >= MRT11 ? d->pass[i] : d->clear[i])
        return VK_SUCCESS;
    VkImageLayout depth_layout = g->draw_depth12 && g->depth_read12
        ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL : VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    VkFormat depth_format = g->draw_depth12 ? g->draw_depth12->format : VK_FORMAT_D32_SFLOAT_S8_UINT;
    int stencil = depth_format == VK_FORMAT_D32_SFLOAT_S8_UINT;
    VkSampleCountFlagBits samples = draw_samples(g);
    VkAttachmentDescription attachment[MAX_COLORS12 + 1] = {
        {.format = format,
         .samples = samples,
         .loadOp = VK_ATTACHMENT_LOAD_OP_LOAD,
         .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
         .stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE,
         .stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE,
         .initialLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
         .finalLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL},
        {.format = depth_format,
         .samples = samples,
         .loadOp = VK_ATTACHMENT_LOAD_OP_LOAD,
         .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
         .stencilLoadOp = stencil ? VK_ATTACHMENT_LOAD_OP_LOAD : VK_ATTACHMENT_LOAD_OP_DONT_CARE,
         .stencilStoreOp = stencil ? VK_ATTACHMENT_STORE_OP_STORE : VK_ATTACHMENT_STORE_OP_DONT_CARE,
         .initialLayout = depth_layout,
         .finalLayout = depth_layout}};
    int depth = g->draw_depth12 || g->depth_id11 != UINT32_MAX;
    uint32_t count = g->colors12.count ? g->colors12.count :
                     g->colors11.count ? g->colors11.count : !depth_only;
    VkAttachmentReference color[MAX_COLORS12];
    VkAttachmentReference dsv = {count, attachment[1].initialLayout};
    attachment[count] = attachment[1];
    for (unsigned j = 0; j < count; ++j) {
        attachment[j] = attachment[0];
        if (g->colors12.count)
            attachment[j].format = g->colors12.targets[j]->format;
        else if (g->colors11.count)
            attachment[j].format = g->colors11.formats[j];
        color[j] = (VkAttachmentReference){j, attachment[j].initialLayout};
    }
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
                                .colorAttachmentCount = count,
                                .pColorAttachments = count ? color : NULL,
                                .pDepthStencilAttachment = depth ? &dsv : NULL};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
                                   .attachmentCount = count + depth,
                                   .pAttachments = attachment,
                                   .subpassCount = 1,
                                   .pSubpasses = &sub};
    if (!d->pass[i])
        CHECK(vkCreateRenderPass(g->device, &pass, NULL, &d->pass[i]));
    if (i >= MRT11)
        return VK_SUCCESS;
    // Load operations do not affect render pass compatibility.
    attachment[0].loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    return vkCreateRenderPass(g->device, &pass, NULL, &d->clear[i]);
}

static int framebuffer(Gpu *g, VkImageView view, VkRenderPass pass, VkExtent3D size,
                       VkFramebuffer *out) {
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = pass,
                                  .attachmentCount = 1,
                                  .pAttachments = &view,
                                  .width = size.width,
                                  .height = size.height,
                                  .layers = 1};
    return vkCreateFramebuffer(g->device, &fb, NULL, out);
}

static int pipeline_layout(Gpu *g, DescriptorLayout *set, VkPipelineLayout *out) {
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    if (set) {
        layout.setLayoutCount = 1;
        layout.pSetLayouts = &set->layout;
    }
    return vkCreatePipelineLayout(g->device, &layout, NULL, out);
}

static VkBlendFactor blend_factor11(uint32_t value) {
    static const VkBlendFactor factors[] = {
        [1] = VK_BLEND_FACTOR_ZERO, [2] = VK_BLEND_FACTOR_ONE,
        [3] = VK_BLEND_FACTOR_SRC_COLOR, [4] = VK_BLEND_FACTOR_ONE_MINUS_SRC_COLOR,
        [5] = VK_BLEND_FACTOR_SRC_ALPHA, [6] = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        [7] = VK_BLEND_FACTOR_DST_ALPHA, [8] = VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA,
        [9] = VK_BLEND_FACTOR_DST_COLOR, [10] = VK_BLEND_FACTOR_ONE_MINUS_DST_COLOR,
        [11] = VK_BLEND_FACTOR_SRC_ALPHA_SATURATE,
        [14] = VK_BLEND_FACTOR_CONSTANT_COLOR, [15] = VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR};
    return value < 16 ? factors[value] : VK_BLEND_FACTOR_ZERO;
}

static void blend_attachment(VkPipelineColorBlendAttachmentState *write, const uint32_t *target) {
    write->blendEnable = VK_TRUE;
    write->srcColorBlendFactor = blend_factor11(target[1]);
    write->dstColorBlendFactor = blend_factor11(target[2]);
    write->colorBlendOp = (VkBlendOp)(target[3] - 1);
    write->srcAlphaBlendFactor = blend_factor11(target[4]);
    write->dstAlphaBlendFactor = blend_factor11(target[5]);
    write->alphaBlendOp = (VkBlendOp)(target[6] - 1);
}

static void unpack_blend12(uint32_t color, uint32_t target[8]) {
    target[0] = color > 15;
    for (unsigned i = 1; i <= 6; ++i)
        target[i] = (color >> (4 * i)) & 15;
    target[7] = color & 15;
}

static VkStencilOpState stencil_face(uint32_t ops) {
    return (VkStencilOpState){.failOp = (VkStencilOp)(ops & 7),
                              .depthFailOp = (VkStencilOp)((ops >> 3) & 7),
                              .passOp = (VkStencilOp)((ops >> 6) & 7),
                              .compareOp = (VkCompareOp)((ops >> 9) & 7)};
}

static VkFormat vertex_format(uint32_t dxgi) {
    switch (dxgi) {
    case 6:
        return VK_FORMAT_R32G32B32_SFLOAT;
    case 17:
        return VK_FORMAT_R32G32_UINT;
    case 42:
        return VK_FORMAT_R32_UINT;
    case 2: case 10: case 13: case 16: case 24: case 28: case 34: case 35: case 41:
    case 49: case 51: case 54: case 56: case 58: case 61:
        return sample_formats[dxgi].vk;
    default:
        return VK_FORMAT_UNDEFINED;
    }
}

uint32_t black_gpu_vertex_supported11(Gpu *g, uint32_t dxgi) {
    if (!g || dxgi >= 64)
        return 0;
    uint64_t bit = UINT64_C(1) << dxgi;
    if (!(g->vertex_checked & bit)) {
        VkFormat format = vertex_format(dxgi);
        if (format != VK_FORMAT_UNDEFINED) {
            VkFormatProperties props;
            vkGetPhysicalDeviceFormatProperties(g->physical, format, &props);
            if (props.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT)
                g->vertex_supported |= bit;
        }
        g->vertex_checked |= bit;
    }
    return (g->vertex_supported & bit) != 0;
}

static int pipeline_select(Gpu *g, const uint32_t *vs, size_t vs_size, const uint32_t *ps,
                           size_t ps_size, const Attribute *attrs, uint32_t count,
                           const Stream streams[STREAMS], const Binding *bindings,
                           uint32_t binding_count, Raster raster, LayoutKind kind,
                           const uint32_t *target, uint32_t stencil, const Patch12 *patch) {
    uint32_t points = patch ? patch->points : 0;
    VkFormat output = draw_format(g);
    unsigned pass = pass_index(g, output);
    if (pass >= DEPTH_ONLY11 && pass < DEPTH_ONLY12) {
        if (kind != DRAW11 || !raster.depth || !depth_resource11(g, g->depth_id11))
            return VK_ERROR_INITIALIZATION_FAILED;
        target = NULL;
    } else if (pass == DEPTH_ONLY12) {
        if (kind != DRAW12 || !g->draw_depth12 || g->draw_surface != g->draw_depth12 || !raster.depth_only)
            return VK_ERROR_INITIALIZATION_FAILED;
    } else if (!g->draw_surface && g->target_id11 == UINT32_MAX && !g->current->image) {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    if ((count && (!attrs || !g->geometry)) || count > 16 || !streams)
        return VK_ERROR_INITIALIZATION_FAILED;
    // SV_VertexID can be the only input, before any vertex buffer has been created.
    if (!count)
        CHECK(ensure_geometry(g));
    if (!g->draw)
        g->draw = calloc(1, sizeof(struct Draw));
    struct Draw *d = g->draw;
    if (!d)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    Variant **bucket = &d->variants[raster.program % VARIANT_BUCKETS];
    for (Variant *item = *bucket; item; item = item->next) {
        if (item->program != raster.program || item->pass != pass || item->depth != raster.depth ||
            item->stencil != stencil || item->cull != raster.cull || item->ccw != raster.ccw ||
            item->depth_clamp != raster.depth_clamp || item->lines != raster.lines ||
            item->points != points ||
            (target && memcmp(item->blend, target, sizeof(item->blend))))
            continue;
        uint32_t mask = item->slots;
        while (mask) {
            unsigned i = __builtin_ctz(mask);
            if (item->strides[i] != streams[i].stride)
                break;
            mask &= mask - 1;
        }
        if (!mask) {
            d->active = item;
            return VK_SUCCESS;
        }
    }
    VkVertexInputBindingDescription bindings_in[STREAMS];
    VkVertexInputBindingDivisorDescriptionEXT divisors[STREAMS];
    uint32_t rates[STREAMS] = {0}, ndivisors = 0;
    uint32_t nstreams = 0, slots = 0, instance_slots = 0, strides[STREAMS] = {0}, widths[STREAMS] = {0};
    VkVertexInputAttributeDescription inputs[16];
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t dxgi = attrs[i].format;
        if (!black_gpu_vertex_supported11(g, dxgi))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        VkFormat format = vertex_format(dxgi);
        uint32_t size = dxgi == 6 ? 12 : dxgi == 17 ? 8 : dxgi == 42 ? 4 :
                        sample_formats[dxgi].block.bytes;
        uint32_t slot = attrs[i].slot;
        if (slot >= STREAMS || attrs[i].location >= 16 || attrs[i].offset % (size < 4 ? size : 4) ||
            !black_gpu_input_rate(g, attrs[i].rate))
            return VK_ERROR_INITIALIZATION_FAILED;
        uint32_t stride = streams[slot].stride;
        if (stride > 2048 || stride % 4 || attrs[i].offset > 2048 - size ||
            (stride && attrs[i].offset + size > stride))
            return VK_ERROR_INITIALIZATION_FAILED;
        if (!(slots & (1u << slot))) {
            slots |= 1u << slot;
            strides[slot] = stride;
            rates[slot] = attrs[i].rate;
            if (rates[slot])
                instance_slots |= 1u << slot;
            if (rates[slot] > 1)
                divisors[ndivisors++] = (VkVertexInputBindingDivisorDescriptionEXT){
                    slot, rates[slot] == UINT32_MAX ? 0 : rates[slot]};
            bindings_in[nstreams++] =
                (VkVertexInputBindingDescription){slot, stride, attrs[i].rate
                    ? VK_VERTEX_INPUT_RATE_INSTANCE : VK_VERTEX_INPUT_RATE_VERTEX};
        } else if (rates[slot] != attrs[i].rate)
            return VK_ERROR_INITIALIZATION_FAILED;
        uint32_t end = attrs[i].offset + size;
        if (end > widths[slot])
            widths[slot] = end;
        inputs[i] =
            (VkVertexInputAttributeDescription){attrs[i].location, slot, format, attrs[i].offset};
    }
    if (!d->cache) {
        VkPipelineCacheCreateInfo cache = {.sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
        CHECK(vkCreatePipelineCache(g->device, &cache, NULL, &d->cache));
    }
    CHECK(render_pass(g, d, output));
    if (d->count == MAX_VARIANTS)
        return VK_ERROR_TOO_MANY_OBJECTS;
    DescriptorLayout *set;
    CHECK(material_layout(g, bindings, binding_count, kind, &set));
    VkPipelineLayout *layout = set ? &set->pipeline : &d->layout;
    if (!*layout)
        CHECK(pipeline_layout(g, set, layout));
    if (!d->vs || (ps_size && !d->ps) || d->modules != raster.program) {
        d->modules = 0;
        vkDestroyShaderModule(g->device, d->vs, NULL);
        vkDestroyShaderModule(g->device, d->ps, NULL);
        vkDestroyShaderModule(g->device, d->hull, NULL);
        vkDestroyShaderModule(g->device, d->domain, NULL);
        d->vs = d->ps = d->hull = d->domain = VK_NULL_HANDLE;
        VkShaderModuleCreateInfo module = {
            .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = vs_size, .pCode = vs};
        CHECK(vkCreateShaderModule(g->device, &module, NULL, &d->vs));
        if (patch) {
            module.codeSize = patch->hull_size;
            module.pCode = patch->hull;
            CHECK(vkCreateShaderModule(g->device, &module, NULL, &d->hull));
            module.codeSize = patch->domain_size;
            module.pCode = patch->domain;
            CHECK(vkCreateShaderModule(g->device, &module, NULL, &d->domain));
        }
        if (ps_size) {
            module.codeSize = ps_size;
            module.pCode = ps;
            CHECK(vkCreateShaderModule(g->device, &module, NULL, &d->ps));
        }
        d->modules = raster.program;
    }
    VkPipelineVertexInputDivisorStateCreateInfoEXT steps = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_DIVISOR_STATE_CREATE_INFO_EXT,
        .vertexBindingDivisorCount = ndivisors, .pVertexBindingDivisors = divisors};
    VkPipelineVertexInputStateCreateInfo vi = {
        .pNext = ndivisors ? &steps : NULL,
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
        .vertexBindingDescriptionCount = nstreams,
        .pVertexBindingDescriptions = nstreams ? bindings_in : NULL,
        .vertexAttributeDescriptionCount = count,
        .pVertexAttributeDescriptions = count ? inputs : NULL};
    VkPipelineTessellationStateCreateInfo tess = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_TESSELLATION_STATE_CREATE_INFO,
        .patchControlPoints = points};
    VkPipelineInputAssemblyStateCreateInfo ia = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
        .topology = patch ? VK_PRIMITIVE_TOPOLOGY_PATCH_LIST
                    : raster.lines ? VK_PRIMITIVE_TOPOLOGY_LINE_LIST
                                 : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    VkPipelineViewportStateCreateInfo vp = {.sType =
                                                VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
                                            .viewportCount = 1,
                                            .scissorCount = 1};
    VkPipelineRasterizationStateCreateInfo rs = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
        .depthClampEnable = raster.depth_clamp,
        .polygonMode = VK_POLYGON_MODE_FILL,
        .cullMode = raster.cull,
        .frontFace = raster.ccw ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE,
        .depthBiasEnable = raster.bias != 0 || raster.slope != 0,
        .depthBiasConstantFactor = (float)raster.bias,
        .depthBiasSlopeFactor = raster.slope,
        .lineWidth = 1};
    VkPipelineMultisampleStateCreateInfo ms = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
        .rasterizationSamples = draw_samples(g)};
    // Raster reserves 0 for no DSV and 1 for a disabled test. Bit 4 enables writes.
    VkPipelineDepthStencilStateCreateInfo ds = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,
        .depthTestEnable = raster.depth > 1,
        .depthWriteEnable = (raster.depth & 16) != 0,
        .depthCompareOp = raster.depth > 1 ? (VkCompareOp)((raster.depth & 15) - 2)
                                          : VK_COMPARE_OP_ALWAYS,
        .stencilTestEnable = stencil != 0,
        .front = stencil_face(stencil),
        .back = stencil_face(stencil >> 12)};
    VkPipelineColorBlendAttachmentState write = {.colorWriteMask = raster.write_mask};
    uint32_t dynamic_blend = 0;
    if (target && target[0]) {
        blend_attachment(&write, target);
        dynamic_blend = target[1] >= 14 || target[2] >= 14 || target[4] >= 14 || target[5] >= 14;
    }
    VkPipelineColorBlendAttachmentState writes[MAX_COLORS12];
    unsigned outputs = g->colors12.count ? g->colors12.count :
                       g->colors11.count ? g->colors11.count : pass < DEPTH_ONLY11;
    if (set && ((set->pixel_store && set->pixel_store < outputs) ||
                outputs + set->fragment_resources > g->adapter->limits.maxFragmentCombinedOutputResources))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (unsigned j = 0; j < outputs; ++j) {
        if (!g->colors12.count || j == 0) {
            writes[j] = write;
        } else {
            uint32_t packed[8];
            unpack_blend12(raster.mrt.writes[j], packed);
            writes[j] = (VkPipelineColorBlendAttachmentState){.colorWriteMask = packed[7]};
            if (packed[0])
                blend_attachment(&writes[j], packed);
        }
    }
    VkPipelineColorBlendStateCreateInfo blend = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        .attachmentCount = outputs,
        .pAttachments = outputs ? writes : NULL};
    VkDynamicState states[6] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR,
                                VK_DYNAMIC_STATE_BLEND_CONSTANTS};
    uint32_t dynamic_count = 2 + dynamic_blend;
    if (stencil) {
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_COMPARE_MASK;
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_WRITE_MASK;
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_REFERENCE;
    }
    VkPipelineDynamicStateCreateInfo dynamic = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
        .dynamicStateCount = dynamic_count,
        .pDynamicStates = states};
    VkPipelineShaderStageCreateInfo shaders[4] = {
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_VERTEX_BIT,
         .module = d->vs,
         .pName = "main"},
        {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
         .stage = VK_SHADER_STAGE_FRAGMENT_BIT,
         .module = d->ps,
         .pName = "main"}};
    uint32_t stages = ps_size ? 2 : 1;
    if (patch) {
        shaders[stages++] = (VkPipelineShaderStageCreateInfo) {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            .stage = VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT, .module = d->hull, .pName = "main"};
        shaders[stages++] = (VkPipelineShaderStageCreateInfo) {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            .stage = VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT, .module = d->domain, .pName = "main"};
    }
    VkGraphicsPipelineCreateInfo pipeline = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
                                             .stageCount = stages,
                                             .pTessellationState = patch ? &tess : NULL,
                                             .pStages = shaders,
                                             .pVertexInputState = &vi,
                                             .pInputAssemblyState = &ia,
                                             .pViewportState = &vp,
                                             .pRasterizationState = &rs,
                                             .pMultisampleState = &ms,
                                             .pDepthStencilState = raster.depth ? &ds : NULL,
                                             .pColorBlendState = &blend,
                                             .pDynamicState = &dynamic,
                                             .layout = *layout,
                                             .renderPass = d->pass[pass]};
    Variant *next = malloc(sizeof(*next));
    if (!next)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkResult rc = vkCreateGraphicsPipelines(g->device, d->cache, 1, &pipeline, NULL, &next->pipeline);
    if (rc != VK_SUCCESS) {
        free(next);
        return rc;
    }
    next->next = *bucket;
    *bucket = next;
    next->descriptors = set;
    next->pass = pass;
    next->depth = raster.depth;
    next->stencil = stencil;
    next->cull = raster.cull;
    next->ccw = raster.ccw;
    next->lines = raster.lines;
    next->points = points;
    next->depth_clamp = raster.depth_clamp;
    next->dynamic_blend = dynamic_blend;
    if (target)
        memcpy(next->blend, target, sizeof(next->blend));
    next->program = raster.program;
    next->slots = slots;
    next->instance_slots = instance_slots;
    memcpy(next->rates, rates, sizeof(rates));
    memcpy(next->widths, widths, sizeof(widths));
    memcpy(next->strides, strides, sizeof(strides));
    ++d->count;
    d->active = next;
    return VK_SUCCESS;
}

static void activate_layout(Gpu *g) {
    struct Material *m = g->material;
    if (m && m->active != g->draw->active->descriptors) {
        m->active = g->draw->active->descriptors;
        m->bound = NULL;
        m->dirty = 1;
    }
}

int black_gpu_pipeline(Gpu *g, const uint32_t *vs, size_t vs_size, const uint32_t *ps, size_t ps_size,
                       const Attribute *attrs, uint32_t count, const Stream streams[STREAMS],
                       const Binding *bindings, uint32_t binding_count, uint32_t program,
                       const uint32_t target[8], const uint32_t state[3], uint32_t stencil) {
    if (g->draw_depth12)
        select_surface(g, NULL, NULL);
    if (g->depth_id11 != UINT32_MAX && g->material->objects[g->depth_id11].key.samples != draw_samples(g))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t depth = g->depth_id11 == UINT32_MAX ? 0 : state[2];
    Raster raster = {program, state[0], state[1], target[7], depth, 0, 0, 0, 0, 0, {0}};
    CHECK(pipeline_select(g, vs, vs_size, ps, ps_size, attrs, count, streams, bindings, binding_count,
                          raster, DRAW11, target, depth ? stencil : 0, NULL));
    activate_layout(g);
    return VK_SUCCESS;
}

static int color_supported12(const Gpu *g, VkFormat format, int blend) {
    if (format == VK_FORMAT_R8G8B8A8_UNORM || format == VK_FORMAT_B8G8R8A8_UNORM)
        return 1;
    if (format == VK_FORMAT_R16G16B16A16_SFLOAT)
        return !blend || (g->adapter->d3d12 & RGBA16_BLEND12);
    unsigned i = extra_color12(format);
    return i != EXTRA_COLORS12 && (!blend || (color_features12(g->adapter, i) & extra_colors12[i].blend));
}

int black_gpu_pipeline12(Gpu *g, const uint32_t *vs, size_t vs_size, const uint32_t *ps, size_t ps_size,
                         const Attribute *attrs, uint32_t count, const Stream streams[STREAMS],
                         Raster raster, Surface12 *surface, const Binding *bindings,
                         uint32_t binding_count, Surface12 *depth, uint32_t stencil,
                         Surface12 *const *extra, const Patch12 *patch) {
    if (patch && (!g->adapter->tessellation || !patch->points || raster.lines ||
                  patch->points > g->adapter->limits.maxTessellationPatchSize ||
                  !patch->hull || !patch->domain || !patch->hull_size || !patch->domain_size))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (raster.depth_clamp && !(g->adapter->d3d12 & DEPTH_CLAMP12))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (raster.depth_only) {
        if (!surface || surface != depth || depth->format != VK_FORMAT_D32_SFLOAT ||
            depth->samples != VK_SAMPLE_COUNT_1_BIT || !(raster.depth & 16) || stencil || raster.lines ||
            raster.write_mask || !isfinite(raster.slope))
            return VK_ERROR_INITIALIZATION_FAILED;
    } else if (!ps_size || raster.bias || raster.slope != 0) {
        return VK_ERROR_INITIALIZATION_FAILED;
    } else if (surface) {
        if (!surface->target.view || !(surface->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!color_supported12(g, surface->format, raster.write_mask > 15))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (!raster.program || raster.cull > 2 || (raster.depth != 0) != (depth != NULL) ||
        raster.lines > 1 || (raster.lines && surface && surface->samples != VK_SAMPLE_COUNT_1_BIT) ||
        (stencil && (stencil >> 24) != 1))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (stencil && (!depth || depth->format != VK_FORMAT_D32_SFLOAT_S8_UINT))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (depth) {
        VkExtent3D size = surface ? surface->extent : g->extent;
        if (!(depth->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) || !depth->target.view ||
            depth->samples != (surface ? surface->samples : VK_SAMPLE_COUNT_1_BIT) ||
            depth->extent.width != size.width || depth->extent.height != size.height ||
            (raster.depth > 9 && (raster.depth < 18 || raster.depth > 25)))
            return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (g->depth_id11 != UINT32_MAX)
        CHECK(black_gpu_set_depth11(g, UINT32_MAX, 0));
    if (raster.mrt.count) {
        uint32_t n = raster.mrt.count;
        if (n < 2 || n > MAX_COLORS12 || n > g->adapter->limits.maxColorAttachments ||
            n > g->adapter->limits.maxFragmentOutputAttachments || !extra || !surface ||
            raster.program > MAX_VARIANTS || raster.depth_only || raster.write_mask != raster.mrt.writes[0])
            return VK_ERROR_INITIALIZATION_FAILED;
        Colors12 next = {.count = n, .program = raster.program};
        for (unsigned i = 0; i < n; ++i) {
            Surface12 *s = i ? extra[i-1] : surface;
            if (!s || !s->target.view || !(s->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) ||
                s->samples != VK_SAMPLE_COUNT_1_BIT || s->type != VK_IMAGE_TYPE_2D || s->layers != 1 ||
                s->extent.width != surface->extent.width || s->extent.height != surface->extent.height)
                return VK_ERROR_INITIALIZATION_FAILED;
            if (!color_supported12(g, s->format, raster.mrt.writes[i] > 15))
                return VK_ERROR_FORMAT_NOT_SUPPORTED;
            if (raster.mrt.writes[i] != raster.write_mask && !(g->adapter->d3d12 & INDEPENDENT_BLEND12))
                return VK_ERROR_FEATURE_NOT_PRESENT;
            for (unsigned j = 0; j < i; ++j)
                if (s == next.targets[j])
                    return VK_ERROR_INITIALIZATION_FAILED;
            next.targets[i] = s;
        }
        if (g->draw_depth12 != depth || g->colors12.program != next.program || g->colors12.count != n ||
            memcmp(g->colors12.targets, next.targets, n * sizeof(Surface12 *))) {
            end_draw(g);
            select_surface(g, surface, depth);
            g->colors12 = next;
        }
    } else {
        select_surface(g, surface, depth);
    }
    // The write mask is dynamic. Only KEEP for all three operations on both faces guarantees no writes.
    int read_only = depth && !(raster.depth & 16) && !(stencil & 0x1ff1ffu);
    if (g->depth_read12 != read_only) {
        end_draw(g);
        g->depth_read12 = read_only;
    }
    // One nibble per D3D12 factor or operation above the color write mask.
    uint32_t color = raster.write_mask;
    uint32_t target[8];
    if (color > 15) {
        unpack_blend12(color, target);
        raster.write_mask = target[7];
    }
    CHECK(pipeline_select(g, vs, vs_size, ps, ps_size, attrs, count, streams, bindings, binding_count,
                          raster, DRAW12, color > 15 ? target : NULL, stencil, patch));
    activate_layout(g);
    return VK_SUCCESS;
}

static int attach_depth11(Gpu *g, Resource *depth, VkImageView color, VkExtent3D size,
                          VkRenderPass pass, VkFramebuffer *out) {
    if (depth->key.samples != draw_samples(g))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageView view;
    CHECK(depth_view11(g, depth, &view));
    CHECK(depth_framebuffer(g, color, view, size, pass, out));
    if (depth->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED)
        CHECK(black_gpu_clear_depth11(g, g->depth_id11, 3, 1.0f, 0, g->depth_face11));
    transition_depth11(g, depth, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    return VK_SUCCESS;
}

static int start_draw(Gpu *g, VkRenderPass pass, VkFramebuffer fb, VkExtent3D size,
                      const VkClearValue *color) {
    g->draw->area = (VkRect2D){.extent = {size.width, size.height}};
    VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
                                  .renderPass = pass,
                                  .framebuffer = fb,
                                  .renderArea = g->draw->area,
                                  .clearValueCount = color != NULL,
                                  .pClearValues = color};
    vkCmdBeginRenderPass(g->cmd, &info, VK_SUBPASS_CONTENTS_INLINE);
    g->rendering = 1;
    return VK_SUCCESS;
}

static int begin_colors11(Gpu *g, VkRenderPass pass) {
    const Colors11 *colors = &g->colors11;
    Resource *objects = g->material->objects;
    Resource *first = &objects[colors->ids[0]];
    VkExtent3D size = {first->width, first->height, 1};
    Resource *depth = g->depth_id11 == UINT32_MAX ? NULL : &objects[g->depth_id11];
    if (depth && (depth->width != size.width || depth->height != size.height))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageView views[MAX_COLORS11];
    for (unsigned j = 0; j < colors->count; ++j) {
        Resource *r = &objects[colors->ids[j]];
        VkFormat format = colors->formats[j];
        VkImageView *v = format == r->format ? &r->attachment->view : &r->attachment->srgb_view;
        CHECK(color_view(g, r->image, format, v));
        views[j] = *v;
    }
    CHECK(begin(g));
    VkFramebuffer fb;
    VkImageView dsv = VK_NULL_HANDLE;
    if (depth)
        CHECK(depth_view11(g, depth, &dsv));
    CHECK(shared_framebuffer(g, views, colors->count, dsv,
                             size, pass, &fb));
    if (depth) {
        if (depth->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(black_gpu_clear_depth11(g, g->depth_id11, 3, 1.0f, 0, g->depth_face11));
        transition_depth11(g, depth, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    }
    VkClearAttachment clear[MAX_COLORS11];
    unsigned fresh = 0;
    for (unsigned j = 0; j < colors->count; ++j) {
        Resource *r = &objects[colors->ids[j]];
        Target *target = r->attachment;
        target->layout = r->initialized ? VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL
                                        : VK_IMAGE_LAYOUT_UNDEFINED;
        if (!r->initialized)
            clear[fresh++] = (VkClearAttachment){.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT,
                                                 .colorAttachment = j};
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
        g->rendering11[j] = target;
        r->referenced = g->batch;
        mark_uploaded(r, 0, 1, 1);
    }
    CHECK(start_draw(g, pass, fb, size, NULL));
    if (fresh) {
        VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
        vkCmdClearAttachments(g->cmd, fresh, clear, 1, &rect);
    }
    return VK_SUCCESS;
}

static int prepare_depth12(Gpu *g, Surface12 *depth) {
    if (depth->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
        CHECK(black_surface_clear_depth12(g, depth, 1.0f));
    transition_depth(g, depth->target.image, &depth->target.layout, dsv_range12(depth),
                     g->depth_read12 ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL
                                     : VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    depth->batch = g->batch;
    return VK_SUCCESS;
}

static int begin_colors12(Gpu *g, VkRenderPass pass) {
    const Colors12 *colors = &g->colors12;
    VkExtent3D size = g->draw_surface->extent;
    Surface12 *depth = g->draw_depth12;
    VkImageView views[MAX_COLORS12];
    for (unsigned i = 0; i < colors->count; ++i)
        views[i] = colors->targets[i]->target.view;
    CHECK(begin(g));
    VkFramebuffer fb;
    CHECK(shared_framebuffer(g, views, colors->count, depth ? depth->target.view : VK_NULL_HANDLE,
                             size, pass, &fb));
    if (depth)
        CHECK(prepare_depth12(g, depth));
    VkClearAttachment clear[MAX_COLORS12];
    unsigned fresh = 0;
    for (unsigned i = 0; i < colors->count; ++i) {
        Surface12 *s = colors->targets[i];
        if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
            clear[fresh++] = (VkClearAttachment){.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT,
                                                 .colorAttachment = i};
        CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
        s->batch = g->batch;
    }
    CHECK(start_draw(g, pass, fb, size, NULL));
    if (fresh) {
        VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
        vkCmdClearAttachments(g->cmd, fresh, clear, 1, &rect);
    }
    return VK_SUCCESS;
}

static int begin_draw(Gpu *g, const VkClearValue *color) {
    struct Draw *d = g->draw;
    VkFormat format = draw_format(g);
    unsigned i = pass_index(g, format);
    if (i >= d->pass_count)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->colors12.count)
        return color ? VK_ERROR_INITIALIZATION_FAILED : begin_colors12(g, d->pass[i]);
    if (g->colors11.count)
        return color ? VK_ERROR_INITIALIZATION_FAILED : begin_colors11(g, d->pass[i]);
    VkFramebuffer pair;
    if (i >= DEPTH_ONLY11 && i < DEPTH_ONLY12) {
        Resource *depth = depth_resource11(g, g->depth_id11);
        if (!depth || color)
            return VK_ERROR_INITIALIZATION_FAILED;
        VkExtent3D size = {depth->width, depth->height, 1};
        CHECK(begin(g));
        CHECK(attach_depth11(g, depth, VK_NULL_HANDLE, size, d->pass[i], &pair));
        return start_draw(g, d->pass[i], pair, size, NULL);
    }
    Surface12 *surface = g->draw_surface;
    Resource *r = g->target_id11 == UINT32_MAX ? NULL : &g->material->objects[g->target_id11];
    Target *target = surface ? &surface->target : g->current;
    VkExtent3D size = surface ? surface->extent : g->extent;
    VkClearValue zero = {0};
    if (!color && surface && surface->samples == VK_SAMPLE_COUNT_4_BIT &&
        target->layout == VK_IMAGE_LAYOUT_UNDEFINED)
        color = &zero;
    if (r) {
        target = r->attachment;
        size = (VkExtent3D){r->width, r->height, 1};
        target->layout = r->initialized ? VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL
                                        : VK_IMAGE_LAYOUT_UNDEFINED;
        if (!r->initialized && !color)
            color = &zero;
    }
    int alternate = format == VK_FORMAT_R8G8B8A8_SRGB && (!r || r->format != format);
    VkFramebuffer *fb = alternate ? &target->srgb_fb : &target->fb;
    VkImageView *view = alternate ? &target->srgb_view : &target->view;
    if (g->draw_depth12) {
        Surface12 *depth = g->draw_depth12;
        CHECK(begin(g));
        if (i != DEPTH_ONLY12)
            CHECK(color_view(g, target->image, format, view));
        CHECK(depth_framebuffer(g, i == DEPTH_ONLY12 ? VK_NULL_HANDLE : *view,
                                depth->target.view, size, d->pass[i], &pair));
        fb = &pair;
        CHECK(prepare_depth12(g, depth));
        if (i == DEPTH_ONLY12)
            return start_draw(g, d->pass[i], pair, size, NULL);
    } else if (g->depth_id11 != UINT32_MAX) {
        Resource *depth = &g->material->objects[g->depth_id11];
        if (depth->width != size.width || depth->height != size.height)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(begin(g));
        CHECK(color_view(g, target->image, format, view));
        CHECK(attach_depth11(g, depth, *view, size, d->pass[i], &pair));
        fb = &pair;
    } else if (!*fb) {
        CHECK(color_view(g, target->image, format, view));
        CHECK(framebuffer(g, *view, d->pass[i], size, fb));
    }
    CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    if (r) {
        g->rendering11[0] = target;
        r->referenced = g->batch;
        mark_uploaded(r, 0, 1, 1);
    }
    if (surface)
        surface->batch = g->batch;
    return start_draw(g, color ? d->clear[i] : d->pass[i], *fb, size, color);
}

static int draw_instanced(Gpu *g, const float *viewport, const Stream streams[STREAMS],
                             uint32_t first, uint32_t count, const Index *index, const uint32_t *limits,
                             const VkRect2D *scissor, uint32_t instances, uint32_t instance_start,
                             const uint32_t *factors, const uint32_t *rect11, uint32_t stencil_masks_ref) {
    struct Draw *d = g->draw;
    if (!d || !d->active || d->active->pass != pass_index(g, draw_format(g)) ||
        !viewport || !instances || instances - 1 > UINT32_MAX - instance_start)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t instance_slots = d->active->instance_slots;
    CHECK(geometry_bounds(g, streams, d->active->strides, d->active->widths, d->active->slots, first,
                          count, index, limits, d->active->rates, instance_start, instances));
    struct Material *m = g->material;
    if (m && m->bound && m->bound->sampled_depth11)
        CHECK(prepare_depth_reads11(g, m->bound));
    if (!g->rendering)
        CHECK(begin_draw(g, NULL));
    VkRect2D clipped;
    if (rect11) {
        uint32_t right = rect11[2] < d->area.extent.width ? rect11[2] : d->area.extent.width;
        uint32_t bottom = rect11[3] < d->area.extent.height ? rect11[3] : d->area.extent.height;
        if (rect11[0] >= right || rect11[1] >= bottom)
            return VK_SUCCESS;
        clipped = (VkRect2D){{(int32_t)rect11[0], (int32_t)rect11[1]},
                             {right - rect11[0], bottom - rect11[1]}};
        scissor = &clipped;
    }
    // Dynamic state and bindings survive render pass changes within a command buffer.
    if (d->batch != g->batch) {
        d->batch = g->batch;
        d->bound = VK_NULL_HANDLE;
        d->scissor = (VkRect2D){0};
        if (g->material)
            g->material->dirty = 1;
        memset(&g->geometry->current, 0, sizeof(g->geometry->current));
    }
    int changed = d->bound != d->active->pipeline;
    if (changed) {
        d->bound = d->active->pipeline;
        vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, d->bound);
    }
    if (d->active->dynamic_blend && factors &&
        (changed || memcmp(d->factors, factors, sizeof(d->factors)))) {
        memcpy(d->factors, factors, sizeof(d->factors));
        vkCmdSetBlendConstants(g->cmd, d->factors);
    }
    if (d->active->stencil) {
        uint32_t diff = changed ? UINT32_MAX : d->stencil_masks_ref ^ stencil_masks_ref;
        if (diff & 0xff)
            vkCmdSetStencilCompareMask(g->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, stencil_masks_ref & 255);
        if (diff & 0xff00)
            vkCmdSetStencilWriteMask(g->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, (stencil_masks_ref >> 8) & 255);
        if (diff & 0xff0000)
            vkCmdSetStencilReference(g->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, stencil_masks_ref >> 16);
        d->stencil_masks_ref = stencil_masks_ref;
    }
    if (!scissor)
        scissor = &d->area;
    if (memcmp(scissor, &d->scissor, sizeof(*scissor))) {
        d->scissor = *scissor;
        vkCmdSetScissor(g->cmd, 0, 1, scissor);
    }
    if (m && m->active && m->dirty) {
        if (!m->bound)
            return VK_ERROR_INITIALIZATION_FAILED;
        vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, m->active->pipeline, 0, 1,
                                &m->bound->set, m->active->dynamic_count, m->offsets12);
        m->bound->batch = g->batch;
        for (uint32_t i = 0; i < m->active->slots; ++i) {
            Resource *r = &m->objects[m->bound->ids[i]];
            r->referenced = g->batch;
            if (r->key.kind == MIP_ALIAS)
                m->objects[r->source].referenced = g->batch;
        }
        m->dirty = 0;
    }
    // D3D starts SV_InstanceID at zero. Only the input fetch uses StartInstanceLocation.
    bind_geometry(g, viewport, streams, d->active->slots, index, instance_slots, instance_start);
    if (index)
        vkCmdDrawIndexed(g->cmd, count, instances, first, index->base, 0);
    else
        vkCmdDraw(g->cmd, count, instances, first, 0);
    return VK_SUCCESS;
}

int black_gpu_draw_instanced(Gpu *g, const float *viewport, const Stream streams[STREAMS],
                             uint32_t first, uint32_t count, const Index *index, const uint32_t *limits,
                             const VkRect2D *scissor, uint32_t instances, uint32_t instance_start,
                             uint32_t stencil_masks_ref) {
    if (stencil_masks_ref >> 24)
        return VK_ERROR_INITIALIZATION_FAILED;
    return draw_instanced(g, viewport, streams, first, count, index, limits, scissor, instances,
                          instance_start, NULL, NULL, stencil_masks_ref);
}

int black_gpu_draw(Gpu *g, const float *viewport, const Stream streams[STREAMS], uint32_t first,
                   uint32_t count, const Index *index, uint32_t instances, uint32_t instance_start,
                   const uint32_t factors[4], const uint32_t *rect, uint32_t stencil_masks_ref) {
    struct Material *m = g->material;
    if (m && m->active && m->active->pixel_store) {
        if (!m->bound)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(begin(g));
        end_draw(g);
        VkImageMemoryBarrier write[8];
        VkPipelineStageFlags stage = VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT;
        uint32_t writes = 0;
        int buffers = m->active->pixel_buffers;
        VkPipelineStageFlags stages = g->adapter->shader_stages | VK_PIPELINE_STAGE_TRANSFER_BIT;
        VkAccessFlags shader = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
        VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                                   .srcAccessMask = shader | VK_ACCESS_TRANSFER_WRITE_BIT,
                                   .dstAccessMask = shader};
        if (buffers)
            vkCmdPipelineBarrier(g->cmd, stages, stage, 0, 1, &barrier, 0, NULL, 0, NULL);
        else
            writes = prepare_storage11(g, m->active, m->bound->ids, stage, write);
        int rc = draw_instanced(g, viewport, streams, first, count, index, NULL, NULL, instances,
                                instance_start, factors, rect, stencil_masks_ref);
        end_draw(g);
        if (buffers) {
            barrier.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
            barrier.dstAccessMask = shader | VK_ACCESS_TRANSFER_WRITE_BIT;
            vkCmdPipelineBarrier(g->cmd, stage, stages, 0, 1, &barrier, 0, NULL, 0, NULL);
        } else {
            finish_storage11(g, stage, write, writes);
        }
        return rc;
    }
    return draw_instanced(g, viewport, streams, first, count, index, NULL, NULL, instances,
                          instance_start, factors, rect, stencil_masks_ref);
}
