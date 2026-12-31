#pragma once
#include <math.h>

// MAX_PROGRAMS12 matches MAX_PROGRAMS in src/win/d3d12/pipeline.rs. Games create
// every pipeline they ship with ahead of time, so neither bound is a budget.
enum { VARIANT_BUCKETS = 256, MAX_VARIANTS = 16384, MAX_PROGRAMS12 = 1 << 17, MAX_PIPELINES12 = 1 << 20 };
enum { DEPTH_CLASSES12 = 4, DEPTHS12 = 2 * COLOR_FORMATS, MSAA_PASSES = DEPTHS12 + 2 * DEPTH_CLASSES12 * COLOR_FORMATS,
       MORE_DEPTHS11 = MSAA_PASSES + (1 + 2 * DEPTH_CLASSES12) * COLOR_FORMATS, MRT11 = MORE_DEPTHS11 + (DEPTH_FORMATS11 - 1) * COLOR_FORMATS,
       DEPTH_ONLY11 = MRT11 + (1 + DEPTH_FORMATS11) * MRT_SETS11,
       DEPTH_ONLY12 = DEPTH_ONLY11 + 4 * DEPTH_FORMATS11, MRT12, PASS_COUNT = MRT12 + MAX_PROGRAMS12 };
// Raster.lines selects a line list with one, a triangle strip with two and a line strip with three.
enum { TRIANGLE_STRIP12 = 2, LINE_STRIP11 = 3 };
typedef struct {
    uint32_t program, cull, ccw, write_mask, depth, lines;
    int32_t bias;
    float slope;
    uint32_t depth_clamp, depth_only;
    struct {
        uint32_t count, formats[MAX_COLORS12], writes[MAX_COLORS12], depth;
    } mrt;
    float bias_clamp;
} Raster;

typedef struct {
    const uint32_t *hull, *domain;
    size_t hull_size, domain_size;
    uint32_t points;
} Patch12;

static VkResult create_shader_module(const Gpu *g, const VkShaderModuleCreateInfo *info, VkShaderModule *out) {
    if (!black_profile_shader(&g->adapter->limits, info, g->preserve32))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    return vkCreateShaderModule(g->device, info, NULL, out);
}

// dxil-spirv emits DemoteToHelperInvocation for discard. With no extension,
// use a function ending in OpKill. A call preserves structured control flow
// even if the discard is in the middle of a block that feeds an OpPhi.
static int pixel_module(Gpu *g, const VkShaderModuleCreateInfo *info, VkShaderModule *out) {
    enum { Extension = 10, Capability = 17, TypeVoid = 19, TypeFunction = 33,
           Function = 54, FunctionEnd = 56, FunctionCall = 57, Label = 248, Kill = 252,
           DemoteCapability = 5379, Demote = 5380, IsHelper = 5381 };
    const uint32_t *p = info->pCode;
    size_t count = info->codeSize / 4, discards = 0;
    uint32_t type = 0, signature = 0;
    if (g->demote || count < 5)
        return create_shader_module(g, info, out);
    for (size_t i = 5, n; i < count; i += n) {
        n = p[i] >> 16;
        if (!n || n > count - i)
            return VK_ERROR_INITIALIZATION_FAILED;
        unsigned op = p[i] & 65535;
        if (op == Capability && n == 2 && p[i + 1] != DemoteCapability)
            continue;
        if (op == Capability)
            break;
        return create_shader_module(g, info, out);
    }
    for (size_t i = 5, n; i < count; i += n) {
        n = p[i] >> 16;
        if (!n || n > count - i)
            return VK_ERROR_INITIALIZATION_FAILED;
        unsigned op = p[i] & 65535;
        if (op == IsHelper)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (op == TypeVoid && n == 2)
            type = p[i + 1];
        if (op == TypeFunction && n == 3 && p[i + 2] == type)
            signature = p[i + 1];
        discards += op == Demote;
    }
    if (!signature || !type || !discards || count > UINT32_MAX / 4)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    uint32_t *words = malloc((count + 3 * discards + 9) * sizeof(*words));
    if (!words)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    memcpy(words, p, 5 * sizeof(*p));
    uint32_t next = p[3], helper = next++, label = next++;
    size_t pos = 5;
    for (size_t i = 5, n; i < count; i += n) {
        n = p[i] >> 16;
        unsigned op = p[i] & 65535;
        static const char ext[] = "SPV_EXT_demote_to_helper_invocation";
        if ((op == Capability && n == 2 && p[i + 1] == DemoteCapability) ||
            (op == Extension && (n - 1) * 4 >= sizeof(ext) && !memcmp(p + i + 1, ext, sizeof(ext))))
            continue;
        if (op == Demote) {
            words[pos++] = (4u << 16) | FunctionCall;
            words[pos++] = type;
            words[pos++] = next++;
            words[pos++] = helper;
        } else {
            memcpy(words + pos, p + i, n * sizeof(*p));
            pos += n;
        }
    }
    uint32_t kill[] = {(5u << 16) | Function, type, helper, 0, signature,
                       (2u << 16) | Label, label, (1u << 16) | Kill, (1u << 16) | FunctionEnd};
    memcpy(words + pos, kill, sizeof(kill));
    words[3] = next;
    VkShaderModuleCreateInfo module = *info;
    module.pCode = words;
    module.codeSize = pos * sizeof(*words) + sizeof(kill);
    VkResult rc = create_shader_module(g, &module, out);
    free(words);
    return rc;
}

typedef struct Variant {
    struct Variant *next;
    struct Link12 *link;
    VkPipeline pipeline;
    VkPipeline first11; // Lays down the depth of a primed draw, if another one is to do it.
    DescriptorLayout *descriptors;
    unsigned pass;
    uint32_t blend[8], more_blends11[MAX_COLORS11 - 1][8], dynamic_blend, depth, stencil, cull, ccw, lines;
    uint32_t depth_clamp, points;
    int32_t bias;
    float slope, bias_clamp;
    uint32_t strides[STREAMS], widths[STREAMS], rates[STREAMS], slots, instance_slots, manual_slots, program;
    int loose; // Takes any strides that hold its elements, from the draw.
    uint32_t prime11; // Why its depth cannot go first. Set only when something asks.
    enum { ROLE_ALONE, ROLE_OVERLAY, ROLE_WRITER, ROLE_PRIMED } role11;
    uint32_t outputs11, masks11, cost11, bare11;
    int sticky11; // Its depth state is always dynamic.
    struct Place11 *place11; // Where its recipe finds what it needs, see seed11.h.
    struct Faded11 *faded11; // When it draws nothing, see faded11.h.
    VkPipeline hole11;       // Its triangles and nothing else, once seed11.h asked for them.
    VkPipeline fetch11;      // Texture2D.Load guarded by robustImageAccess2.
    uint64_t fetch_slots11;
    enum { HOLE_NONE11, HOLE_WANTED11, HOLE_READY11, HOLE_FAILED11 } hole;
} Variant;

typedef struct {
    struct RunOp11 *op; // Until it is sent.
    uint64_t at;        // Its place in the ring.
    int lengthy;         // It could be recorded before its end.
    int streamed, first; // Being recorded already, and whether its depth goes first.
    unsigned count, primed;
    uint32_t masks, stencil; // The channels and the stencil bits that it writes.
    int greater, unsettled; // Whether the stencil has to wait for the second pass.
    uint64_t vertices, cost;
} Run11;

// Attachment identity is independent of shaders, descriptor sets and raster state.
typedef struct {
    uint32_t count;
    VkSampleCountFlagBits samples;
    VkFormat formats[MAX_COLORS12], depth;
    VkImageLayout depth_layout;
} TileLayout;

typedef struct {
    TileLayout layout;
    VkImageView colors[MAX_COLORS12], depth;
} TileTargets;

typedef struct ClearPass {
    struct ClearPass *next;
    TileLayout layout;
    uint32_t mask;
    VkRenderPass pass;
} ClearPass;

enum { SECONDARY_LIMIT = 64 };
typedef struct {
    VkCommandBuffer primary, buffers[SECONDARY_LIMIT];
    VkCommandPool pool; // Its own, if a thread of its own makes the calls for the others.
    uint64_t batch, first; // the draw that opened the pass
    unsigned used, mask;
    VkRenderPass pass;
    VkFramebuffer fb;
    VkRenderingAttachmentInfoKHR color, depth, stencil;
} Multisample;

static VkPipelineRenderingCreateInfoKHR tile_pipeline(const TileLayout *layout) {
    VkFormat depth = layout->depth;
    return (VkPipelineRenderingCreateInfoKHR){
        .sType = VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO_KHR,
        .colorAttachmentCount = layout->count, .pColorAttachmentFormats = layout->formats,
        .depthAttachmentFormat = depth, .stencilAttachmentFormat = stencil_format(depth) ? depth : VK_FORMAT_UNDEFINED};
}

typedef struct {
    VkImage image;
    VkDeviceMemory memory;
    VkImageView view;
    VkExtent3D extent;
    VkFormat format;
    VkSampleCountFlagBits samples;
    uint64_t batch;
} Transient;

static void free_transient(Gpu *g, Transient *a) {
    vkDestroyImageView(g->device, a->view, NULL);
    vkDestroyImage(g->device, a->image, NULL);
    free_device_memory(g, a->memory);
    *a = (Transient){0};
}

// A D3D11 pass waits for its first draw. Clears that arrive before it become
// load operations, whatever the order of the color and the depth ones.
typedef struct {
    int waiting;
    TileLayout layout;
    unsigned mask, colors, attachments;
    VkRenderPass pass;
    VkFramebuffer fb;
    VkImageView views[MAX_COLORS11], depth;
    uint32_t ids[MAX_COLORS11], depth_id, face;
    VkClearValue values[MAX_COLORS11 + 1];
} Opening11;

struct Draw {
    Opening11 opening;
    Transient transient[2];
    TileTargets targets;
    Multisample msaa;
    ClearPass *clear_passes;
    struct UntiledHint12 *untiled12;
    struct Tuner12 *tuner12;
    VkPipelineLayout untiled_layout12;
    int fixed12, spirv12, restart12;
    uint32_t cull, ccw, topology12;
    VkShaderModule vs, ps, hull, domain;
    Variant *variants[VARIANT_BUCKETS], *active, *retired;
    uint32_t count, modules;
    Recorder recorder;
    VkRect2D area;
    VkRenderPass *pass, clear[MRT12];
    unsigned pass_count;
    VkPipelineLayout layout;
    struct Program11 *programs11[VARIANT_BUCKETS];
    Run11 run;
    int pass_open11; // Its operations are in the ring of record11.h.
};

typedef struct {
    uint32_t location, offset, format, slot, rate;
} Attribute;

static void free_variant_pipeline12(Gpu *g, Variant *v);
static void promote_variant12(Variant *v);
static int fast_link12(const Variant *v, VkPipeline bound);
static VkResult fixed_graphics12(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info,
                                 const uint32_t *words, size_t bytes);

static VkSampleCountFlagBits draw_samples(const Gpu *g);
#include "prime11.h"
#include "fetch11.h"
static struct Place11 *place_recipe11(Gpu *g, const Variant *v, const Attribute *attrs, uint32_t count);
static void free_places11(struct Place11 *all);
static struct Faded11 *place_faded11(Gpu *g, const Variant *v);
static VkResult hole_pipeline11(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info);

static void discard_variants(Gpu *g, Variant **list) {
    while (*list) {
        Variant *item = *list;
        *list = item->next;
        ++g->draw_epoch;
        vkDestroyPipeline(g->device, item->first11, NULL);
        vkDestroyPipeline(g->device, item->hole11, NULL);
        if (item->fetch11)
            vkDestroyPipeline(g->device, item->fetch11, NULL);
        free_variant_pipeline12(g, item);
        free_places11(item->place11);
        free(item->faded11);
        free(item);
        --g->draw->count;
    }
}

void black_gpu_retire11(Gpu *g, uint32_t program) {
    struct Draw *d = g->draw;
    if (!d)
        return;
    forget_program11(g, d, program);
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
    if (idle(g))
        discard_variants(g, &d->retired);
}

static void free_untiled12(Gpu *g);
#include "tuner12.h"

static void free_draw(Gpu *g) {
    struct Draw *d = g->draw;
    if (!d)
        return;
    for (uint32_t i = 0; i < VARIANT_BUCKETS; ++i)
        discard_variants(g, &d->variants[i]);
    discard_variants(g, &d->retired);
    free_programs11(g, d);
    vkDestroyShaderModule(g->device, d->vs, NULL);
    vkDestroyShaderModule(g->device, d->ps, NULL);
    vkDestroyShaderModule(g->device, d->hull, NULL);
    vkDestroyShaderModule(g->device, d->domain, NULL);
    vkDestroyPipelineLayout(g->device, d->layout, NULL);
    discard_depth_pairs(g, VK_NULL_HANDLE, VK_NULL_HANDLE);
    for (uint32_t i = 0; i < g->target_count; ++i) {
        vkDestroyFramebuffer(g->device, g->targets[i].fb, NULL);
        vkDestroyFramebuffer(g->device, g->targets[i].alternate_fb, NULL);
        vkDestroyImageView(g->device, g->targets[i].view, NULL);
        vkDestroyImageView(g->device, g->targets[i].alternate_view, NULL);
    }
    for (unsigned i = 0; i < d->pass_count; ++i)
        vkDestroyRenderPass(g->device, d->pass[i], NULL);
    for (unsigned i = 0; i < MRT12; ++i)
        vkDestroyRenderPass(g->device, d->clear[i], NULL);
    free_untiled12(g);
    free_tuner12(g);
    while (d->clear_passes) {
        ClearPass *p = d->clear_passes;
        d->clear_passes = p->next;
        vkDestroyRenderPass(g->device, p->pass, NULL);
        free(p);
    }
    free_transient(g, &d->transient[0]);
    free_transient(g, &d->transient[1]);
    vkDestroyCommandPool(g->device, d->msaa.pool, NULL);
    free(d->pass);
    free(d);
}

static VkSampleCountFlagBits draw_samples(const Gpu *g) {
    if (g->format11 == VK_FORMAT_D32_SFLOAT_S8_UINT && g->depth_id11 != UINT32_MAX)
        return (VkSampleCountFlagBits)g->material->objects[g->depth_id11].key.samples;
    return g->draw_surface ? g->draw_surface->samples : VK_SAMPLE_COUNT_1_BIT;
}

// The passes of two depth formats are not compatible.
static unsigned depth_class12(VkFormat format) {
    return format == VK_FORMAT_D32_SFLOAT ? 0 : format == VK_FORMAT_D32_SFLOAT_S8_UINT ? 1 :
           format == VK_FORMAT_D24_UNORM_S8_UINT ? 2 : 3;
}

static unsigned pass_index(const Gpu *g, VkFormat format) {
    // A D3D12 program fixes every RTV and DSV format, mask and depth write mode.
    if (g->colors12.count)
        return MRT12 + g->colors12.program - 1;
    int depth11 = g->depth_id11 != UINT32_MAX;
    unsigned depth = depth11 ? depth_class11(g->material->objects[g->depth_id11].key.format) : 0;
    if (g->colors11.count)
        return MRT11 + (1 + DEPTH_FORMATS11) * g->colors11.set + (depth11 ? 1 + depth : 0);
    if (format == VK_FORMAT_D32_SFLOAT_S8_UINT)
        return DEPTH_ONLY11 + 4 * depth + __builtin_ctz(draw_samples(g));
    if (format == VK_FORMAT_D32_SFLOAT)
        return DEPTH_ONLY12;
    unsigned i = color_index(format);
    if (i == COLOR_FORMATS)
        return PASS_COUNT;
    // Two for each depth format of Direct3D 12: one writes it and the other only reads it.
    unsigned depth12 = g->draw_depth12 ? 2 * depth_class12(g->draw_depth12->format) + !!g->depth_read12 : 0;
    if (draw_samples(g) == VK_SAMPLE_COUNT_4_BIT)
        return MSAA_PASSES + i + (g->draw_depth12 ? 1 + depth12 : 0) * COLOR_FORMATS;
    if (g->draw_depth12)
        return DEPTHS12 + i + depth12 * COLOR_FORMATS;
    if (!depth11)
        return i;
    return i + (depth ? MORE_DEPTHS11 + (depth - 1) * COLOR_FORMATS : COLOR_FORMATS);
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
    const Resource *depth11 = depth_resource11(g, g->depth_id11);
    VkFormat depth_format = g->draw_depth12 ? g->draw_depth12->format :
                            depth11 ? depth11->format : VK_FORMAT_D32_SFLOAT_S8_UINT;
    int stencil = stencil_format(depth_format);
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
    const VkAttachmentDescription first = attachment[0], last = attachment[1];
    uint32_t used = 0;
    for (unsigned j = 0; j < count; ++j) {
        VkFormat view = g->colors12.count ? g->colors12.targets[j]->format :
                        g->colors11.count ? g->colors11.formats[j] : format;
        color[j] = (VkAttachmentReference){VK_ATTACHMENT_UNUSED, first.initialLayout};
        if (g->colors11.count && !view)
            continue;
        color[j].attachment = used;
        attachment[used] = first;
        attachment[used++].format = view;
    }
    VkAttachmentReference dsv = {used, last.initialLayout};
    attachment[used] = last;
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
                                .colorAttachmentCount = count,
                                .pColorAttachments = count ? color : NULL,
                                .pDepthStencilAttachment = depth ? &dsv : NULL};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
                                   .attachmentCount = used + depth,
                                   .pAttachments = attachment,
                                   .subpassCount = 1,
                                   .pSubpasses = &sub};
    if (!d->pass[i])
        CHECK(create_draw_pass(g->device, &g->stats, &pass, &d->pass[i]));
    if (i >= MRT11)
        return VK_SUCCESS;
    // Load operations do not affect render pass compatibility.
    attachment[0].loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    return create_draw_pass(g->device, &g->stats, &pass, &d->clear[i]);
}

static int framebuffer(Gpu *g, VkImageView view, VkRenderPass pass, VkExtent3D size,
                       VkFramebuffer *out) {
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = pass,
                                  .attachmentCount = 1,
                                  .pAttachments = &view,
                                  .width = size.width,
                                  .height = size.height,
                                  .layers = g->draw_surface ? g->draw_surface->layers : 1};
    return vkCreateFramebuffer(g->device, &fb, NULL, out);
}

static int pipeline_layout(Gpu *g, DescriptorLayout *set, VkPipelineLayout *out) {
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    if (set) {
        layout.setLayoutCount = 1;
        layout.pSetLayouts = &set->layout;
    }
    // Every D3D11 layout has it, so that sets stay bound from one to another.
    VkPushConstantRange first = {.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT, .size = 4};
    if (priming11(g)) {
        layout.pushConstantRangeCount = 1;
        layout.pPushConstantRanges = &first;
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
        [14] = VK_BLEND_FACTOR_CONSTANT_COLOR, [15] = VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR,
        [16] = VK_BLEND_FACTOR_SRC1_COLOR, [17] = VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR,
        [18] = VK_BLEND_FACTOR_SRC1_ALPHA, [19] = VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA};
    return value < 20 ? factors[value] : VK_BLEND_FACTOR_ZERO;
}

static int constant_blend(const uint32_t *target) {
    return target[1] >> 1 == 7 || target[2] >> 1 == 7 || target[4] >> 1 == 7 || target[5] >> 1 == 7;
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

// A8 uses the red channel of R8. CONSTANT_ALPHA keeps the other targets'
// blend constants intact, even with independent blending.
static VkBlendFactor red_factor12(VkBlendFactor factor) {
    switch (factor) {
    case VK_BLEND_FACTOR_DST_ALPHA: return VK_BLEND_FACTOR_DST_COLOR;
    case VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA: return VK_BLEND_FACTOR_ONE_MINUS_DST_COLOR;
    case VK_BLEND_FACTOR_CONSTANT_COLOR: return VK_BLEND_FACTOR_CONSTANT_ALPHA;
    case VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR: return VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_ALPHA;
    case VK_BLEND_FACTOR_SRC_ALPHA_SATURATE: return VK_BLEND_FACTOR_ONE;
    default: return factor;
    }
}

static VkBlendFactor opaque_factor12(VkBlendFactor factor) {
    switch (factor) {
    case VK_BLEND_FACTOR_DST_ALPHA: return VK_BLEND_FACTOR_ONE;
    case VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA:
    case VK_BLEND_FACTOR_SRC_ALPHA_SATURATE: return VK_BLEND_FACTOR_ZERO;
    default: return factor;
    }
}

static void color_channels12(VkPipelineColorBlendAttachmentState *write, uint32_t format) {
    if (format == 65) {
        write->colorWriteMask = (write->colorWriteMask & VK_COLOR_COMPONENT_A_BIT) ? VK_COLOR_COMPONENT_R_BIT : 0;
        write->srcColorBlendFactor = red_factor12(write->srcAlphaBlendFactor);
        write->dstColorBlendFactor = red_factor12(write->dstAlphaBlendFactor);
        write->colorBlendOp = write->alphaBlendOp;
    } else if (format == 88 || format == 93) {
        write->colorWriteMask &= ~VK_COLOR_COMPONENT_A_BIT;
        write->srcColorBlendFactor = opaque_factor12(write->srcColorBlendFactor);
        write->dstColorBlendFactor = opaque_factor12(write->dstColorBlendFactor);
    }
}

static void unpack_blend12(uint32_t color, uint32_t target[8]) {
    target[0] = color > 15;
    for (unsigned i = 1; i <= 6; ++i)
        target[i] = (color >> (4 * i)) & 15;
    // The fifth bit of each factor.
    target[1] |= (color >> 24) & 16;
    target[2] |= (color >> 25) & 16;
    target[4] |= (color >> 26) & 16;
    target[5] |= (color >> 27) & 16;
    target[7] = color & 15;
}

static VkStencilOpState stencil_face(uint32_t ops) {
    return (VkStencilOpState){.failOp = (VkStencilOp)(ops & 7),
                              .depthFailOp = (VkStencilOp)((ops >> 3) & 7),
                              .passOp = (VkStencilOp)((ops >> 6) & 7),
                              .compareOp = (VkCompareOp)((ops >> 9) & 7)};
}

typedef struct {
    VkFormat vk;
    uint32_t bytes;
} VertexFormat;

static VertexFormat vertex_format(uint32_t dxgi) {
    switch (dxgi) {
#define VERTEX(id, name, size) case id: return (VertexFormat){VK_FORMAT_##name, size}
    VERTEX(2, R32G32B32A32_SFLOAT, 16);
    VERTEX(3, R32G32B32A32_UINT, 16);
    VERTEX(4, R32G32B32A32_SINT, 16);
    VERTEX(6, R32G32B32_SFLOAT, 12);
    VERTEX(7, R32G32B32_UINT, 12);
    VERTEX(8, R32G32B32_SINT, 12);
    VERTEX(10, R16G16B16A16_SFLOAT, 8);
    VERTEX(11, R16G16B16A16_UNORM, 8);
    VERTEX(12, R16G16B16A16_UINT, 8);
    VERTEX(13, R16G16B16A16_SNORM, 8);
    VERTEX(14, R16G16B16A16_SINT, 8);
    VERTEX(16, R32G32_SFLOAT, 8);
    VERTEX(17, R32G32_UINT, 8);
    VERTEX(18, R32G32_SINT, 8);
    VERTEX(24, A2B10G10R10_UNORM_PACK32, 4);
    VERTEX(25, A2B10G10R10_UINT_PACK32, 4);
    VERTEX(26, B10G11R11_UFLOAT_PACK32, 4);
    VERTEX(28, R8G8B8A8_UNORM, 4);
    VERTEX(30, R8G8B8A8_UINT, 4);
    VERTEX(31, R8G8B8A8_SNORM, 4);
    VERTEX(32, R8G8B8A8_SINT, 4);
    VERTEX(34, R16G16_SFLOAT, 4);
    VERTEX(35, R16G16_UNORM, 4);
    VERTEX(36, R16G16_UINT, 4);
    VERTEX(37, R16G16_SNORM, 4);
    VERTEX(38, R16G16_SINT, 4);
    VERTEX(41, R32_SFLOAT, 4);
    VERTEX(42, R32_UINT, 4);
    VERTEX(43, R32_SINT, 4);
    VERTEX(49, R8G8_UNORM, 2);
    VERTEX(50, R8G8_UINT, 2);
    VERTEX(51, R8G8_SNORM, 2);
    VERTEX(52, R8G8_SINT, 2);
    VERTEX(54, R16_SFLOAT, 2);
    VERTEX(56, R16_UNORM, 2);
    VERTEX(57, R16_UINT, 2);
    VERTEX(58, R16_SNORM, 2);
    VERTEX(59, R16_SINT, 2);
    VERTEX(61, R8_UNORM, 1);
    VERTEX(62, R8_UINT, 1);
    VERTEX(63, R8_SNORM, 1);
    VERTEX(64, R8_SINT, 1);
#undef VERTEX
    default:
        return (VertexFormat){VK_FORMAT_UNDEFINED, 0};
    }
}

uint32_t black_gpu_vertex_supported11(Gpu *g, uint32_t dxgi) {
    if (!g || !dxgi || dxgi > 64)
        return 0;
    uint64_t bit = UINT64_C(1) << (dxgi - 1);
    if (!(g->vertex_checked & bit)) {
        VkFormat format = vertex_format(dxgi).vk;
        if (format != VK_FORMAT_UNDEFINED) {
            VkFormatProperties props;
            black_format_properties(g->physical, format, &props);
            if (props.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT)
                g->vertex_supported |= bit;
        }
        g->vertex_checked |= bit;
    }
    return (g->vertex_supported & bit) != 0;
}

static TileLayout fixed_layout12(Gpu *g);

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
    if ((count && (!attrs || !g->geometry)) || count > 32 || !streams)
        return VK_ERROR_INITIALIZATION_FAILED;
    // SV_VertexID can be the only input, before any vertex buffer has been created.
    if (!count)
        CHECK(ensure_geometry(g));
    if (!g->draw)
        g->draw = calloc(1, sizeof(struct Draw));
    struct Draw *d = g->draw;
    if (!d)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    d->fixed12 = kind == DRAW12;
    if (g->rendering && (d->spirv12 || (d->targets.layout.samples != 0) != d->fixed12))
        end_draw(g);
    d->spirv12 = 0;
    // Each D3D11 color slot has its own blend words after the first eight.
    const uint32_t *more = target && kind == DRAW11 && g->colors11.count ? target + 8 : NULL;
    size_t more_size = more ? (g->colors11.count - 1) * sizeof(((Variant *)0)->blend) : 0;
    d->cull = raster.cull;
    d->ccw = raster.ccw;
    Variant **bucket = &d->variants[raster.program % VARIANT_BUCKETS], *known = NULL;
    for (Variant *item = *bucket; item; item = item->next) {
        if (item->program != raster.program || item->pass != pass || item->depth != raster.depth ||
            item->stencil != stencil || (!g->tiles.cull && (item->cull != raster.cull || item->ccw != raster.ccw)) ||
            item->depth_clamp != raster.depth_clamp || item->lines != raster.lines ||
            item->bias != raster.bias || item->slope != raster.slope || item->bias_clamp != raster.bias_clamp ||
            item->points != points ||
            (target && memcmp(item->blend, target, sizeof(item->blend))) ||
            (more && memcmp(item->more_blends11, more, more_size)))
            continue;
        uint32_t mask = item->slots;
        while (mask) {
            unsigned i = __builtin_ctz(mask);
            if (item->strides[i] != streams[i].stride)
                break;
            mask &= mask - 1;
        }
        if (!mask) {
            promote_variant12(item);
            d->active = item;
            if (item->hole != HOLE_WANTED11)
                return VK_SUCCESS;
            known = item;
            break;
        }
    }
    VkVertexInputBindingDescription bindings_in[STREAMS];
    VkVertexInputBindingDivisorDescriptionEXT divisors[STREAMS];
    uint32_t rates[STREAMS] = {0}, ndivisors = 0;
    uint32_t nstreams = 0, slots = 0, instance_slots = 0, manual_slots = 0, strides[STREAMS] = {0}, widths[STREAMS] = {0};
    VkVertexInputAttributeDescription inputs[32];
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t dxgi = attrs[i].format;
        if (!black_gpu_vertex_supported11(g, dxgi))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        VkFormat format = vertex_format(dxgi).vk;
        uint32_t size = vertex_format(dxgi).bytes;
        uint32_t slot = attrs[i].slot;
        const VkPhysicalDeviceLimits *l = &g->adapter->limits;
        if (slot >= l->maxVertexInputBindings || attrs[i].location >= l->maxVertexInputAttributes ||
            attrs[i].offset > l->maxVertexInputAttributeOffset ||
            slot >= STREAMS || attrs[i].location >= 32 || attrs[i].offset % (size < 4 ? size : 4) ||
            !black_gpu_input_rate(g, attrs[i].rate))
            return VK_ERROR_INITIALIZATION_FAILED;
        uint32_t stride = streams[slot].stride;
        if (stride > l->maxVertexInputBindingStride || stride > 2048 || attrs[i].offset > 2048 - size ||
            (stride && attrs[i].offset + size > stride))
            return VK_ERROR_INITIALIZATION_FAILED;
        if (!(slots & (1u << slot))) {
            slots |= 1u << slot;
            strides[slot] = stride;
            rates[slot] = attrs[i].rate;
            if (rates[slot])
                instance_slots |= 1u << slot;
            if (!native_rate(g, rates[slot])) {
                manual_slots |= 1u << slot;
                stride = 0;
            } else if (rates[slot] > 1)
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
    int dynamic_pass = d->fixed12 && g->tiles.begin;
    if (!dynamic_pass)
        CHECK(render_pass(g, d, output));
    if (d->count == MAX_VARIANTS && !known)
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
        CHECK(create_shader_module(g, &module, &d->vs));
        if (patch) {
            module.codeSize = patch->hull_size;
            module.pCode = patch->hull;
            CHECK(create_shader_module(g, &module, &d->hull));
            module.codeSize = patch->domain_size;
            module.pCode = patch->domain;
            CHECK(create_shader_module(g, &module, &d->domain));
        }
        if (ps_size) {
            module.codeSize = ps_size;
            module.pCode = ps;
            CHECK(pixel_module(g, &module, &d->ps));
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
                    : raster.lines == TRIANGLE_STRIP12 ? VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP
                    : raster.lines == LINE_STRIP11 ? VK_PRIMITIVE_TOPOLOGY_LINE_STRIP
                    : raster.lines ? VK_PRIMITIVE_TOPOLOGY_LINE_LIST
                                 : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,
        // The highest index always cuts a strip in D3D11. A D3D12 pipeline asks for it.
        .primitiveRestartEnable = kind == DRAW11 && raster.lines >= TRIANGLE_STRIP12};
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
        .depthBiasClamp = raster.bias_clamp,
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
        dynamic_blend = constant_blend(target);
    }
    VkPipelineColorBlendAttachmentState writes[MAX_COLORS12];
    unsigned outputs = g->colors12.count ? g->colors12.count :
                       g->colors11.count ? g->colors11.count : pass < DEPTH_ONLY11;
    if (set && ((set->pixel_store && set->pixel_store < outputs) ||
                outputs + set->fragment_resources > g->adapter->limits.maxFragmentCombinedOutputResources))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (unsigned j = 0; j < outputs; ++j) {
        if (j == 0) {
            writes[j] = write;
        } else {
            uint32_t packed[8];
            if (more)
                memcpy(packed, more + 8 * (j - 1), sizeof(packed));
            else
                unpack_blend12(raster.mrt.writes[j], packed);
            writes[j] = (VkPipelineColorBlendAttachmentState){.colorWriteMask = packed[7]};
            if (packed[0]) {
                blend_attachment(&writes[j], packed);
                dynamic_blend |= constant_blend(packed);
            }
        }
        if (kind == DRAW12)
            color_channels12(&writes[j], raster.mrt.formats[j]);
    }
    if (more && !(g->adapter->d3d12 & INDEPENDENT_BLEND12))
        for (unsigned j = 1; j < outputs; ++j)
            if (memcmp(&writes[j], &writes[0], sizeof(writes[j])))
                return VK_ERROR_FEATURE_NOT_PRESENT;
    VkPipelineColorBlendStateCreateInfo blend = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        .attachmentCount = outputs,
        .pAttachments = outputs ? writes : NULL};
    VkDynamicState states[16] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR,
                                VK_DYNAMIC_STATE_BLEND_CONSTANTS};
    uint32_t dynamic_count = 2 + dynamic_blend;
    if (stencil) {
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_COMPARE_MASK;
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_WRITE_MASK;
        states[dynamic_count++] = VK_DYNAMIC_STATE_STENCIL_REFERENCE;
    }
    if (g->tiles.cull) {
        states[dynamic_count++] = VK_DYNAMIC_STATE_CULL_MODE_EXT;
        states[dynamic_count++] = VK_DYNAMIC_STATE_FRONT_FACE_EXT;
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
    TileLayout layout12;
    VkPipelineRenderingCreateInfoKHR rendering;
    if (dynamic_pass) {
        layout12 = fixed_layout12(g);
        rendering = tile_pipeline(&layout12);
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
                                             .pNext = dynamic_pass ? &rendering : NULL,
                                             .renderPass = dynamic_pass ? VK_NULL_HANDLE : d->pass[pass]};
    if (known)
        return hole_pipeline11(g, known, &pipeline);
    Variant *next = malloc(sizeof(*next));
    if (!next)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    next->descriptors = set;
    next->pass = pass;
    next->depth = raster.depth;
    next->stencil = stencil;
    next->cull = raster.cull;
    next->ccw = raster.ccw;
    next->lines = raster.lines;
    next->points = points;
    next->depth_clamp = raster.depth_clamp;
    next->bias = raster.bias;
    next->slope = raster.slope;
    next->bias_clamp = raster.bias_clamp;
    next->dynamic_blend = dynamic_blend;
    if (target)
        memcpy(next->blend, target, sizeof(next->blend));
    memset(next->more_blends11, 0, sizeof(next->more_blends11));
    if (more)
        memcpy(next->more_blends11, more, more_size);
    next->program = raster.program;
    next->slots = slots;
    next->instance_slots = instance_slots;
    next->manual_slots = manual_slots;
    memcpy(next->rates, rates, sizeof(rates));
    memcpy(next->widths, widths, sizeof(widths));
    memcpy(next->strides, strides, sizeof(strides));
    next->prime11 = next->masks11 = next->bare11 = 0;
    next->first11 = VK_NULL_HANDLE;
    next->place11 = NULL;
    next->faded11 = NULL;
    next->hole11 = VK_NULL_HANDLE;
    next->fetch11 = VK_NULL_HANDLE;
    next->fetch_slots11 = 0;
    next->hole = HOLE_NONE11;
    next->role11 = ROLE_ALONE;
    next->outputs11 = outputs;
    next->sticky11 = (kind == DRAW11 && g->prime11.active && g->prime11.sticky && next->depth) ||
                     (g->prime11.sticky_stencil && stencil);
    if (kind == DRAW11 && !patch) {
        VkShaderModule split = classify11(g, next);
        if (split)
            shaders[1].module = split;
    }
    dynamic.dynamicStateCount += prime_states11(g, next, states + dynamic_count);
    VkResult rc = fixed_graphics12(g, next, &pipeline, vs, vs_size);
    if (rc == VK_SUCCESS && kind == DRAW11 && !patch && g->image_access2 && next->role11 != ROLE_PRIMED) {
        rc = fetch_pipeline11(g, next, &pipeline, ps, ps_size);
        if (rc != VK_SUCCESS)
            free_variant_pipeline12(g, next);
    }
    if (rc == VK_SUCCESS && next->role11 == ROLE_PRIMED && prime_apart11()) {
        rc = first_pipeline11(g, next, &pipeline);
        if (rc != VK_SUCCESS)
            free_variant_pipeline12(g, next);
    }
    if (rc != VK_SUCCESS) {
        free(next);
        return rc;
    }
    if (kind == DRAW11) {
        next->place11 = place_recipe11(g, next, attrs, count);
        next->faded11 = place_faded11(g, next);
    }
    next->next = *bucket;
    *bucket = next;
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

static void dump_words11(uint32_t program, const char *kind, const void *words, size_t bytes);

static void dump_program11(uint32_t program, const uint32_t *vs, size_t vs_size, const uint32_t *ps, size_t ps_size,
                           const Attribute *attrs, uint32_t count) {
    static uint8_t known[1 << 13];
    if (program >= sizeof(known) * 8 || known[program / 8] & 1 << program % 8)
        return;
    known[program / 8] |= 1 << program % 8;
    dump_words11(program, "vs.spv", vs, vs_size);
    dump_words11(program, "ps.spv", ps, ps_size);
    dump_words11(program, "attrs", attrs, count * sizeof(*attrs));
}

int black_gpu_pipeline(Gpu *g, const uint32_t *vs, size_t vs_size, const uint32_t *ps, size_t ps_size,
                       const Attribute *attrs, uint32_t count, const Stream streams[STREAMS],
                       const Binding *bindings, uint32_t binding_count, uint32_t program,
                       const uint32_t target[8 * MAX_COLORS11], const uint32_t state[8], uint32_t stencil,
                       const Patch12 *patch) {
    if (patch && (!g->adapter->tessellation || !patch->points || state[7] ||
                  patch->points > g->adapter->limits.maxTessellationPatchSize ||
                  !patch->hull || !patch->domain || !patch->hull_size || !patch->domain_size))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (g->draw_depth12)
        select_surface(g, NULL, NULL);
    if (g->depth_id11 != UINT32_MAX && g->material->objects[g->depth_id11].key.samples != draw_samples(g))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t depth = g->depth_id11 == UINT32_MAX ? 0 : state[2];
    Raster raster = {.program = program, .cull = state[0], .ccw = state[1], .write_mask = target[7],
                     .depth = depth, .depth_clamp = state[6], .lines = state[7]};
    if (depth) {
        // Bias and its slope and clamp change nothing without a depth buffer.
        memcpy(&raster.bias, &state[3], sizeof(raster.bias));
        memcpy(&raster.slope, &state[4], sizeof(raster.slope));
        if ((raster.bias || raster.slope != 0) && g->bias_clamp11)
            memcpy(&raster.bias_clamp, &state[5], sizeof(raster.bias_clamp));
    }
    if (raster.lines > LINE_STRIP11)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (raster.depth_clamp && !(g->adapter->d3d12 & DEPTH_CLAMP12))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    CHECK(pipeline_select(g, vs, vs_size, ps, ps_size, attrs, count, streams, bindings, binding_count,
                          raster, DRAW11, target, depth ? stencil : 0, patch));
    g->geometry->strips = raster.lines >= TRIANGLE_STRIP12;
    dump_program11(program, vs, vs_size, ps, ps_size, attrs, count);
    activate_layout(g);
    return VK_SUCCESS;
}

static int color_supported12(const Gpu *g, VkFormat format, int blend) {
    if (format == VK_FORMAT_R8G8B8A8_UNORM || format == VK_FORMAT_B8G8R8A8_UNORM ||
        format == VK_FORMAT_B8G8R8A8_SRGB)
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
        raster.lines > TRIANGLE_STRIP12 || (raster.lines == 1 && surface && surface->samples != VK_SAMPLE_COUNT_1_BIT) ||
        (stencil && (stencil >> 24) != 1))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (stencil && (!depth || !stencil_format(depth->format)))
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
        CHECK(black_gpu_set_depth11(g, UINT32_MAX, 0, 0));
    ++g->draw12;
    if (raster.mrt.count) {
        uint32_t n = raster.mrt.count;
        if (n < 2 || n > MAX_COLORS12 || n > g->adapter->limits.maxColorAttachments ||
            n > g->adapter->limits.maxFragmentOutputAttachments || !extra || !surface ||
            raster.program > MAX_PROGRAMS12 || raster.depth_only || raster.write_mask != raster.mrt.writes[0])
            return VK_ERROR_INITIALIZATION_FAILED;
        Colors12 next = {.count = n, .program = raster.program};
        for (unsigned i = 0; i < n; ++i) {
            Surface12 *s = i ? extra[i-1] : surface;
            if (!s || !s->target.view || !(s->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) ||
                s->samples != VK_SAMPLE_COUNT_1_BIT || s->type != VK_IMAGE_TYPE_2D || s->layers != surface->layers ||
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
        if (g->draw_depth12 != depth || g->colors12.count != n ||
            memcmp(g->colors12.targets, next.targets, n * sizeof(Surface12 *))) {
            end_draw(g);
            select_surface(g, surface, depth);
        }
        g->colors12 = next;
    } else {
        select_surface(g, surface, depth);
    }
    // The write mask is dynamic. Only KEEP for all three operations on both faces guarantees no writes.
    int read_only = depth && binding_count && readable12(depth) &&
                    !(raster.depth & 16) && !(stencil & 0x1ff1ffu);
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

static VkImageLayout depth_use11(const Gpu *g) {
    return g->depth_read11 ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL
                           : VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
}

static int prepare_depth11(Gpu *g, Resource *depth) {
    if (depth->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED && !late_depth11(g, depth, g->depth_face11))
        CHECK(black_gpu_clear_depth11(g, g->depth_id11, 3, 1.0f, 0, g->depth_face11));
    // A pass cannot clear what it only reads.
    flush_faces11(g, depth, g->depth_read11 ? UINT32_MAX : g->depth_face11);
    transition_depth11(g, depth, depth_use11(g));
    return VK_SUCCESS;
}

static int attach_depth11(Gpu *g, Resource *depth, VkImageView color, VkExtent3D size,
                          VkRenderPass pass, VkFramebuffer *out, VkImageView *view) {
    if (depth->key.samples != draw_samples(g))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(depth_view11(g, depth, view));
    CHECK(depth_framebuffer(g, color, *view, size, pass, out));
    return prepare_depth11(g, depth);
}

enum { DEPTH_CLEAR = 1 << MAX_COLORS12, STENCIL_CLEAR = DEPTH_CLEAR << 1,
       DROP_COLOR_IN = 1 << 10, DROP_COLOR_OUT = 1 << 11,
       DROP_DEPTH_IN = 1 << 12, DROP_DEPTH_OUT = 1 << 13, TILE_RESOLVE = 1 << 14,
       // Memory holds the depth before and after: neither loads nor stores it, or only loads it.
       IDLE_DEPTH11 = 1 << 15, KEPT_DEPTH11 = 1 << 16 };
static int legacy_clear_pass(Gpu *g, const TileLayout *layout, unsigned mask, VkRenderPass *out);

static void finish_buffers11(Gpu *g);

// `colors` has the clear of each slot in `fresh`.
static int start_draw11(Gpu *g, VkRenderPass pass, VkFramebuffer fb, VkExtent3D size,
                        const VkClearValue *colors, unsigned fresh,
                        const VkImageView *views, unsigned n, VkImageView dsv) {
    finish_buffers11(g);
    VkClearValue values[MAX_COLORS11 + 1] = {0};
    unsigned used = !g->colors11.count;
    // Clear values follow the attachments, which skip empty slots.
    for (unsigned i = 0; i < g->colors11.count; ++i) {
        if (fresh & 1u << i)
            values[used] = colors[i];
        used += g->colors11.formats[i] != VK_FORMAT_UNDEFINED;
    }
    if (fresh && !g->colors11.count)
        values[0] = colors[0];
    Resource *depth = depth_resource11(g, g->depth_id11);
    ClearDepth11 *clear_depth = depth ? late_depth11(g, depth, g->depth_face11) : NULL;
    if (depth && !g->depth_read11)
        touch11(depth);
    TileLayout layout = {.count = g->colors11.count ? g->colors11.count :
                                 g->format11 != VK_FORMAT_D32_SFLOAT_S8_UINT,
                         .samples = draw_samples(g),
                         .depth = depth ? depth->format : VK_FORMAT_UNDEFINED,
                         .depth_layout = depth_use11(g)};
    for (unsigned i = 0; i < layout.count; ++i)
        layout.formats[i] = g->colors11.count ? g->colors11.formats[i] : draw_format(g);
    if (!layout.count)
        used = 0;
    if (clear_depth) {
        if (clear_depth->aspects & VK_IMAGE_ASPECT_DEPTH_BIT)
            fresh |= DEPTH_CLEAR;
        if (clear_depth->aspects & VK_IMAGE_ASPECT_STENCIL_BIT)
            fresh |= STENCIL_CLEAR;
        values[used].depthStencil = clear_depth->value;
        clear_depth->serial = 0;
    }
    g->draw->spirv12 = 0;
    g->draw->targets.layout.samples = 0;
    g->draw->area = (VkRect2D){.extent = {size.width, size.height}};
    Opening11 *o = &g->draw->opening;
    *o = (Opening11){.waiting = 1, .layout = layout, .mask = fresh, .colors = n,
                     .attachments = used + !!depth, .pass = pass, .fb = fb, .depth = dsv,
                     .depth_id = g->depth_id11, .face = g->depth_face11};
    for (unsigned i = 0; i < n; ++i) {
        o->views[i] = views[i];
        o->ids[i] = g->colors11.count ? g->colors11.ids[i] : g->target_id11;
    }
    memcpy(o->values, values, sizeof(values));
    g->rendering = 1;
    return VK_SUCCESS;
}

static int pass_idle11(const Gpu *g);
static int pass_fresh11(const Gpu *g);
static void break_seed11(Gpu *g);

// Whole-attachment clears only: the pass covers the area of its attachments.
static int join_color11(Gpu *g, unsigned slot, VkClearValue value) {
    Opening11 *o = g->draw ? &g->draw->opening : NULL;
    if (!o || !o->waiting)
        return 0;
    unsigned at = 0;
    for (unsigned i = 0; i < slot; ++i)
        at += o->layout.formats[i] != VK_FORMAT_UNDEFINED;
    o->values[at] = value;
    o->mask |= 1u << slot;
    return 1;
}

// The draws of an open pass may not have used the depth yet, or not at all.
static int join_depth11(Gpu *g, uint32_t id, VkImageAspectFlags aspects, VkClearDepthStencilValue value) {
    Opening11 *o = g->draw ? &g->draw->opening : NULL;
    if (o && !o->waiting && pass_idle11(g)) {
        add_depth11(g, id, g->depth_face11, aspects, value);
        return 1;
    }
    if (!o || (!o->waiting && !pass_fresh11(g)))
        return 0;
    // The seed was chosen for the clear that this one replaces.
    if (!o->waiting)
        break_seed11(g);
    VkClearDepthStencilValue *at = &o->values[o->attachments - 1].depthStencil;
    if (aspects & VK_IMAGE_ASPECT_DEPTH_BIT) {
        at->depth = value.depth;
        o->mask |= DEPTH_CLEAR;
    }
    if (aspects & VK_IMAGE_ASPECT_STENCIL_BIT) {
        at->stencil = value.stencil;
        o->mask |= STENCIL_CLEAR;
    }
    return 1;
}

static void queue_clear(Gpu *g, Target *target, VkImageAspectFlags aspects,
                        VkImageAspectFlags used, VkClearValue value);

#include "late11.h"

static int open_colors11(Gpu *g, VkRenderPass pass, const VkClearValue *color, unsigned slot) {
    const Colors11 *colors = &g->colors11;
    Resource *objects = g->material->objects;
    Resource *first = &objects[g->target_id11];
    VkExtent3D size = {mip_size(first->width, g->target_mip11), mip_size(first->height, g->target_mip11), 1};
    Resource *depth = g->depth_id11 == UINT32_MAX ? NULL : &objects[g->depth_id11];
    if (depth && (depth->width != size.width || depth->height != size.height))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageView views[MAX_COLORS11];
    for (unsigned j = 0; j < colors->count; ++j) {
        VkFormat format = colors->formats[j];
        views[j] = VK_NULL_HANDLE;
        if (!format)
            continue;
        Resource *r = &objects[colors->ids[j]];
        uint32_t mip = colors->mips[j];
        VkImageView *v = attachment_view11(r, mip, format);
        CHECK(level_view11(g, r->image, 0, mip, format, v));
        views[j] = *v;
    }
    CHECK(begin(g));
    VkFramebuffer fb;
    VkImageView dsv = VK_NULL_HANDLE;
    if (depth)
        CHECK(depth_view11(g, depth, &dsv));
    CHECK(shared_framebuffer(g, views, colors->count, dsv,
                             size, pass, &fb));
    if (depth)
        CHECK(prepare_depth11(g, depth));
    unsigned fresh = 0, used = 0;
    VkClearValue values[MAX_COLORS11] = {0};
    for (unsigned j = 0; j < colors->count; ++j) {
        if (!colors->formats[j])
            continue;
        Resource *r = &objects[colors->ids[j]];
        uint32_t mip = colors->mips[j], mask = 1u << mip;
        Target *target = &r->attachment[mip];
        if (!mip && take_color11(g, colors->ids[j], colors->formats[j], &values[j]))
            fresh |= 1u << j;
        target->layout = r->initialized & mask ? VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL
                                               : VK_IMAGE_LAYOUT_UNDEFINED;
        if (!(r->initialized & mask))
            fresh |= 1u << j;
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
        g->rendering11[used++] = target;
        r->referenced = g->batch;
        mark_uploaded(r, 0, 1, 1u << target->mip);
    }
    if (color) {
        values[slot] = *color;
        fresh |= 1u << slot;
    }
    return start_draw11(g, pass, fb, size, values, fresh, views, colors->count, dsv);
}

static int begin_colors11(Gpu *g, VkRenderPass pass, const VkClearValue *color, unsigned slot) {
    const int opening = g->opening11;
    g->opening11 = 1;
    int rc = open_colors11(g, pass, color, slot);
    g->opening11 = opening;
    return rc;
}

static inline int clear_mrt11(Gpu *g, uint32_t id, uint32_t format, uint32_t mip, const float *color) {
    VkFormat vk;
    CHECK(attachment_format11(g, id, format, &vk));
    const Colors11 *colors = &g->colors11;
    unsigned slot = 0;
    while (slot < colors->count && colors->ids[slot] != id)
        ++slot;
    if (slot == colors->count || colors->formats[slot] != vk || colors->mips[slot] != mip)
        return VK_NOT_READY;
    VkClearValue value;
    memcpy(value.color.float32, color, sizeof(value.color.float32));
    if (g->rendering && join_color11(g, slot, value))
        return VK_SUCCESS;
    if (g->rendering) {
        VkClearAttachment clear = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT,
                                   .colorAttachment = slot, .clearValue = value};
        VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
        clear_attachment(g, &clear, &rect);
        return VK_SUCCESS;
    }
    Resource *depth = depth_resource11(g, g->depth_id11);
    const Resource *r = &g->material->objects[id];
    if (depth && (mip_size(r->width, mip) != depth->width || mip_size(r->height, mip) != depth->height ||
                  depth->key.samples != 1))
        return VK_NOT_READY;
    if (!g->draw)
        g->draw = calloc(1, sizeof(*g->draw));
    if (!g->draw)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    CHECK(render_pass(g, g->draw, draw_format(g)));
    return begin_colors11(g, g->draw->pass[pass_index(g, draw_format(g))], &value, slot);
}

// A pending clear already owns the attachment layout. A draw consumes it as a
// loadOp. Any other access materializes it before the next layout transition.
static TileClear *pending_clear(Gpu *g, Target *target) {
    for (unsigned i = 0; i < g->tiles.pending; ++i)
        if (g->tiles.clears[i].target == target)
            return &g->tiles.clears[i];
    return NULL;
}

static int take_clear(Gpu *g, Target *target, VkClearValue *value) {
    TileClear *clear = pending_clear(g, target);
    if (!clear)
        return 0;
    *value = clear->value;
    int transitioned = !clear->delayed;
    *clear = g->tiles.clears[--g->tiles.pending];
    // A delayed clear still supplies loadOp=CLEAR and its value. The caller
    // must record the ordinary layout barrier before starting that pass.
    return transitioned;
}

static void flush_tile_target(Gpu *g, Target *target) {
    TileClear *clear = pending_clear(g, target);
    if (!clear)
        return;
    VkImageAspectFlags aspects = clear->aspects;
    VkImageAspectFlags layout_aspects = clear->layout_aspects;
    VkClearValue value = clear->value;
    Surface12 *color = clear->color, *depth = clear->depth;
    *clear = g->tiles.clears[--g->tiles.pending];
    VkResult rc = begin(g);
    if (rc) {
        g->tiles.error = rc;
        return;
    }
    if (depth)
        depth->batch = g->batch;
    if (color)
        color->batch = g->batch;
    end_draw(g);
    VkImageLayout dst = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    if (aspects == VK_IMAGE_ASPECT_COLOR_BIT) {
        VkImageMemoryBarrier barrier = image_transition(target, dst);
        VkPipelineStageFlags before = image_stage(g, target->layout);
#ifdef __APPLE__
        // Nothing ran since the last barrier of the image, and then MoltenVK
        // forgets what that one waited for.
        before = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
#endif
        vkCmdPipelineBarrier(g->cmd, before, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1, &barrier);
        target->layout = dst;
        move_image12(g, target->named);
        clear_color(g, target, color, &value.color);
    } else {
        // Packed depth and stencil share a layout even on a one-aspect clear.
        VkImageSubresourceRange range = {layout_aspects, 0, 1, target->slice, 1};
        transition_depth12(g, target, range, dst);
        range.aspectMask = aspects;
        vkCmdClearDepthStencilImage(g->cmd, target->image, dst, &value.depthStencil, 1, &range);
    }
}

// An Adreno rejects blocks of pixels by a small copy of the depth, and a clear that
// leaves the stencil alone resets it only at the start of the pass that draws. So
// a batch that ends between the two leaves a clear of the depth to the next batch.
// The ones of D3D11 can wait forever.
static void end_tiles12(Gpu *g) {
    if (!g->tiles.late_clears11)
        flush_depth11(g);
    for (unsigned i = g->tiles.pending; i--;) {
        const TileClear *clear = &g->tiles.clears[i];
        if (clear->depth)
            continue;
        // A color may also start the next batch as a loadOp. Keep only
        // private attachments whose layout already orders the previous use.
        // A transfer or shader read consumes the clear in prepare_image_range.
        const Surface12 *s = clear->color;
        if (s && !clear->delayed && !s->placed && !s->sparse && !s->swizzled &&
            s != g->exchange.surface && clear->target->layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL &&
            !trial_off12(TRIAL_LATE_COLORS12))
            continue;
        flush_tile_target(g, clear->target);
    }
}

static void flush_tiles(Gpu *g) {
    flush_depth11(g);
    while (g->tiles.pending)
        flush_tile_target(g, g->tiles.clears[g->tiles.pending - 1].target);
}

static void queue_clear(Gpu *g, Target *target, VkImageAspectFlags aspects,
                        VkImageAspectFlags layout_aspects, VkClearValue value) {
    if (g->tiles.pending == MAX_COLORS12 + 1)
        flush_tile_target(g, g->tiles.clears[0].target);
    g->tiles.clears[g->tiles.pending++] = (TileClear){.target = target, .value = value, .aspects = aspects, .layout_aspects = layout_aspects};
}

static int queue_color(Gpu *g, Surface12 *s, const float *color) {
    Target *target = s ? &s->target : g->current;
    VkClearValue value;
    memcpy(value.color.float32, color, sizeof(value.color.float32));
    TileClear *pending = pending_clear(g, target);
    if (pending) {
        pending->value = value;
        return VK_SUCCESS;
    }
    // No access to an unrelated attachment is required until it is
    // consumed. Reads, transfers and submission already flush queued clears.
    int delayed = g->tiles.scope && g->rendering && s && !selected_color12(g, s) &&
                  g->draw_depth12 != s && target->layout != VK_IMAGE_LAYOUT_UNDEFINED;
    if (!delayed) {
        // The clears of D3D11 textures can wait for longer: this is about another image.
        const int opening = g->opening11;
        g->opening11 = 1;
        int rc = prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
        g->opening11 = opening;
        CHECK(rc);
    }
    queue_clear(g, target, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_ASPECT_COLOR_BIT, value);
    g->tiles.clears[g->tiles.pending - 1].delayed = delayed;
    g->tiles.clears[g->tiles.pending - 1].color = s;
    return VK_SUCCESS;
}

static int legacy_clear_pass(Gpu *g, const TileLayout *layout, unsigned mask, VkRenderPass *out) {
    for (ClearPass *p = g->draw->clear_passes; p; p = p->next) {
        if (p->mask == mask && !memcmp(layout, &p->layout, sizeof(*layout))) {
            *out = p->pass;
            return VK_SUCCESS;
        }
    }
    VkAttachmentDescription attachments[MAX_COLORS12 + 1];
    VkAttachmentReference refs[MAX_COLORS12 + 1];
    uint32_t n = 0;
    for (uint32_t i = 0; i < layout->count + !!layout->depth; ++i) {
        int depth = i == layout->count;
        VkImageLayout use = depth ? layout->depth_layout : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        VkAttachmentLoadOp op = mask & (depth ? DEPTH_CLEAR : 1u << i)
            ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD;
        if (mask & (depth ? DROP_DEPTH_IN : DROP_COLOR_IN))
            op = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        const int idle = depth && mask & IDLE_DEPTH11, kept = idle || (depth && mask & KEPT_DEPTH11);
        refs[i] = (VkAttachmentReference){VK_ATTACHMENT_UNUSED, use};
        if (!depth && !layout->formats[i])
            continue;
        refs[i].attachment = n;
        attachments[n++] = (VkAttachmentDescription){
            .format = depth ? layout->depth : layout->formats[i], .samples = layout->samples,
            .loadOp = idle ? VK_ATTACHMENT_LOAD_OP_NONE_EXT : op,
            .storeOp = kept ? VK_ATTACHMENT_STORE_OP_NONE_KHR : mask & (depth ? DROP_DEPTH_OUT : DROP_COLOR_OUT)
                ? VK_ATTACHMENT_STORE_OP_DONT_CARE : VK_ATTACHMENT_STORE_OP_STORE,
            .stencilLoadOp = idle ? VK_ATTACHMENT_LOAD_OP_NONE_EXT :
                             depth && (mask & DROP_DEPTH_IN) ? VK_ATTACHMENT_LOAD_OP_DONT_CARE :
                             mask & STENCIL_CLEAR ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD,
            .stencilStoreOp = kept ? VK_ATTACHMENT_STORE_OP_NONE_KHR :
                              depth && (mask & DROP_DEPTH_OUT) ? VK_ATTACHMENT_STORE_OP_DONT_CARE :
                              VK_ATTACHMENT_STORE_OP_STORE,
            .initialLayout = use, .finalLayout = use};
    }
    VkAttachmentReference resolve = {n, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    if (mask & TILE_RESOLVE) {
        // One color only. Keep every non-resolve index compatible with the
        // render pass inherited by the secondary command buffer.
        attachments[n] = attachments[0];
        attachments[n].samples = VK_SAMPLE_COUNT_1_BIT;
        attachments[n].loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        attachments[n].storeOp = VK_ATTACHMENT_STORE_OP_STORE;
        ++n;
    }
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
        .pResolveAttachments = mask & TILE_RESOLVE ? &resolve : NULL,
        .colorAttachmentCount = layout->count, .pColorAttachments = refs,
        .pDepthStencilAttachment = layout->depth ? &refs[layout->count] : NULL};
    VkRenderPassCreateInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
        .attachmentCount = n, .pAttachments = attachments, .subpassCount = 1, .pSubpasses = &sub};
    ClearPass *p = malloc(sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkResult rc = create_draw_pass(g->device, &g->stats, &info, out);
    if (rc) {
        free(p);
        return rc;
    }
    *p = (ClearPass){g->draw->clear_passes, *layout, mask, *out};
    g->draw->clear_passes = p;
    return VK_SUCCESS;
}

static inline void pass_formats(const Gpu *g, const TileLayout *layout) {
    GpuTime *t = g->stats.time;
    if (!t || !t->count || g->stats.frame.passes > GPU_PASSES)
        return;
    GpuPass *p = &t->passes[t->count - 1];
    p->colors = layout->count;
    memcpy(p->formats, layout->formats, p->colors * sizeof(VkFormat));
    p->depth = layout->depth;
    p->depth_layout = layout->depth_layout;
}

static void begin_rendering(Gpu *g, const VkRenderingAttachmentInfoKHR *colors,
                            const VkRenderingAttachmentInfoKHR *depth,
                            const VkRenderingAttachmentInfoKHR *stencil, VkRenderingFlagsKHR flags) {
    const TileLayout *layout = &g->draw->targets.layout;
    VkRenderingInfoKHR info = {.sType = VK_STRUCTURE_TYPE_RENDERING_INFO_KHR,
        .flags = flags, .renderArea = g->draw->area,
        .layerCount = pass_layers(g),
        .colorAttachmentCount = layout->count, .pColorAttachments = colors,
        .pDepthAttachment = layout->depth ? depth : NULL,
        .pStencilAttachment = tile_pipeline(layout).stencilAttachmentFormat ? stencil : NULL};
    black_stats_render(g, &info);
    pass_formats(g, layout);
    ++g->pass_serial12;
    begin_rendering12(g->tiles.begin, g->cmd, &info);
}

static void forget_secondaries12(Gpu *g) {
    if (g->draw && !g->draw->msaa.pool)
        memset(g->draw->msaa.buffers, 0, sizeof(g->draw->msaa.buffers));
}

// The pool of the batch belongs to the driver's thread, if there is one, and this
// thread records these.
static VkResult secondary_buffer12(Gpu *g, Multisample *ms, VkCommandBuffer *out) {
    if (!g->driver12)
        return batch_buffer12(g, VK_COMMAND_BUFFER_LEVEL_SECONDARY, out);
    const VkCommandPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT, .queueFamilyIndex = g->adapter->family};
    if (!ms->pool)
        CHECK(vkCreateCommandPool(g->device, &info, NULL, &ms->pool));
    return pool_buffer12(g->device, ms->pool, VK_COMMAND_BUFFER_LEVEL_SECONDARY, out);
}

// ResolveSubresource arrives after Draw. A secondary lets the primary choose
// the resolve attachment when closing this sequence, without replaying draws.
static int record_msaa(Gpu *g, VkRenderingAttachmentInfoKHR color, VkRenderingAttachmentInfoKHR depth,
                       VkRenderPass pass, VkFramebuffer fb, unsigned mask) {
    struct Draw *d = g->draw;
    Multisample *ms = &d->msaa;
    if (ms->batch != g->batch) {
        if (ms->pool && ms->used && vkResetCommandPool(g->device, ms->pool, 0))
            return 0;
        ms->batch = g->batch;
        ms->used = 0;
    }
    // A secondary does not inherit the query that counts what the pass draws.
    if (ms->used == SECONDARY_LIMIT || g->counting12)
        return 0;
    VkCommandBuffer *cmd = &ms->buffers[ms->used];
    if (!*cmd && secondary_buffer12(g, ms, cmd))
        return 0;
    VkPipelineRenderingCreateInfoKHR formats = tile_pipeline(&d->targets.layout);
    VkCommandBufferInheritanceRenderingInfoKHR rendering = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_RENDERING_INFO_KHR,
        .colorAttachmentCount = 1, .pColorAttachmentFormats = formats.pColorAttachmentFormats,
        .depthAttachmentFormat = formats.depthAttachmentFormat,
        .stencilAttachmentFormat = formats.stencilAttachmentFormat,
        .rasterizationSamples = d->targets.layout.samples};
    VkCommandBufferInheritanceInfo inherit = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_INFO,
                                               .pNext = g->tiles.begin ? &rendering : NULL,
                                               .renderPass = g->tiles.begin ? VK_NULL_HANDLE : pass};
    VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT | VK_COMMAND_BUFFER_USAGE_RENDER_PASS_CONTINUE_BIT,
        .pInheritanceInfo = &inherit};
    if (vkBeginCommandBuffer(*cmd, &info))
        return 0;
    ++ms->used;
    ++g->pass_serial12;
    ms->first = g->draw12;
    ms->pass = pass;
    ms->fb = fb;
    ms->mask = mask;
    ms->primary = g->cmd;
    ms->color = color;
    ms->depth = ms->stencil = depth;
    g->cmd = *cmd;
    g->rendering = 3;
    return 1;
}

static void finish_msaa(Gpu *g) {
    Multisample *ms = &g->draw->msaa;
    VkCommandBuffer cmd = g->cmd;
    g->cmd = ms->primary;
    g->rendering = 0;
    // Executing the secondary invalidates the state of the primary.
    g->draw->recorder.cmd = VK_NULL_HANDLE;
    forget_sets12(g);
    VkResult rc = vkEndCommandBuffer(cmd);
    if (rc) {
        g->tiles.error = rc;
        return;
    }
    if (!g->tiles.begin) {
        const TileTargets *t = &g->draw->targets;
        if (ms->color.resolveImageView) {
            VkImageView views[3] = {t->colors[0], t->depth};
            unsigned n = 1 + !!t->depth;
            views[n++] = ms->color.resolveImageView;
            VkExtent2D extent = g->draw->area.extent;
            rc = legacy_clear_pass(g, &t->layout, ms->mask | TILE_RESOLVE, &ms->pass);
            if (!rc)
                rc = shared_framebuffer(g, views, n, VK_NULL_HANDLE,
                                        (VkExtent3D){extent.width, extent.height, 1}, ms->pass, &ms->fb);
            if (rc) {
                g->tiles.error = rc;
                return;
            }
        }
        VkClearValue values[2] = {ms->color.clearValue, ms->depth.clearValue};
        VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
            .renderPass = ms->pass, .framebuffer = ms->fb, .renderArea = g->draw->area,
            .clearValueCount = 1 + !!t->depth, .pClearValues = values};
        count_draw_pass(&g->stats, g->cmd, info.renderArea.extent, t->colors, 1, t->depth, ms->pass);
        pass_formats(g, &t->layout);
        ++g->pass_serial12;
        vkCmdBeginRenderPass(g->cmd, &info, VK_SUBPASS_CONTENTS_SECONDARY_COMMAND_BUFFERS);
        vkCmdExecuteCommands(g->cmd, 1, &cmd);
        vkCmdEndRenderPass(g->cmd);
        gpu_pass_end(&g->stats, g->cmd);
        return;
    }
    begin_rendering(g, &ms->color, &ms->depth, &ms->stencil,
                    VK_RENDERING_CONTENTS_SECONDARY_COMMAND_BUFFERS_BIT_KHR);
    vkCmdExecuteCommands(g->cmd, 1, &cmd);
    end_rendering12(g->tiles.end, g->cmd);
    gpu_pass_end(&g->stats, g->cmd);
}

static TileLayout fixed_layout12(Gpu *g) {
    Surface12 *depth = g->draw_depth12;
    TileLayout layout = {.count = g->colors12.count ? g->colors12.count :
                                 !(depth && depth == g->draw_surface),
                         .samples = draw_samples(g),
                         .depth = depth ? depth->format : VK_FORMAT_UNDEFINED,
                         .depth_layout = g->depth_read12 ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL
                                                         : VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL};
    for (uint32_t i = 0; i < layout.count; ++i)
        layout.formats[i] = i ? g->colors12.targets[i]->format : draw_format(g);
    return layout;
}

// One tile-local image per aspect. Replacing it is safe once no batch in
// flight uses it. Until then, a different shape uses the guest image.
static VkImageView transient_view(Gpu *g, Surface12 *s, VkFormat format, int depth) {
    if (!s || !g->tiles.lazy_types || s->layers != 1 || s->type != VK_IMAGE_TYPE_2D ||
        s->target.levels != 1 || s->format != format)
        return VK_NULL_HANDLE;
    Transient *a = &g->draw->transient[depth];
    if (a->view && (a->format != format || a->samples != s->samples ||
                    a->extent.width != s->extent.width || a->extent.height != s->extent.height)) {
        if (in_flight(g, a->batch))
            return VK_NULL_HANDLE;
        free_transient(g, a);
    }
    VkImageSubresourceRange range = depth ? depth_range12 : rgba;
    if (!a->view) {
        VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
            .imageType = VK_IMAGE_TYPE_2D, .format = format, .extent = s->extent,
            .mipLevels = 1, .arrayLayers = 1, .samples = s->samples,
            .tiling = VK_IMAGE_TILING_OPTIMAL, .usage = VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT |
                (depth ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)};
        VkImageFormatProperties limits;
        if (black_image_properties(g->physical, format, image.imageType,
                image.tiling, image.usage, 0, &limits) || !(limits.sampleCounts & s->samples) ||
            limits.maxExtent.width < image.extent.width || limits.maxExtent.height < image.extent.height ||
            black_create_image(g->physical, g->device, &image, &a->image))
            return VK_NULL_HANDLE;
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, a->image, &req);
        VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
            .image = a->image, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = format, .subresourceRange = range};
        if (!(req.memoryTypeBits & g->tiles.lazy_types) ||
            allocate(g, req, VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT, &a->memory) ||
            vkBindImageMemory(g->device, a->image, a->memory, 0) ||
            vkCreateImageView(g->device, &view, NULL, &a->view)) {
            free_transient(g, a);
            return VK_NULL_HANDLE;
        }
        a->format = format;
        a->extent = s->extent;
        a->samples = s->samples;
    }
    VkPipelineStageFlags stages = depth ? VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT |
        VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT : VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    VkImageMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED, .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .oldLayout = VK_IMAGE_LAYOUT_UNDEFINED,
        .newLayout = depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        .dstAccessMask = depth ? VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT : VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
        .image = a->image, .subresourceRange = range};
    vkCmdPipelineBarrier(g->cmd, stages, stages, 0, 0, NULL, 0, NULL, 1, &barrier);
    a->batch = g->batch;
    return a->view;
}

// Direct3D 12 selects a list or a strip per draw, within the pipeline's class.
int black_gpu_topology12(Gpu *g, uint32_t topology, uint32_t strip) {
    if (!g->draw || (strip && !g->tiles.topology))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    g->draw->topology12 = topology;
    return VK_SUCCESS;
}

void black_gpu_pass12(Gpu *g, uint32_t discard) {
    end_draw(g);
    g->tiles.discard = discard << 10;
}

// `depth` lets a draw without one open the pass that later draws need.
// When a pass only tests its depth, what memory holds is still right when it
// ends. Writing it back would copy the whole image for nothing.
// Nobody reads what `dead` holds until a clear, so a pass on it needs no store.
void black_gpu_pass_ahead12(Gpu *g, Surface12 *depth, uint32_t unwritten, Surface12 *dead) {
    g->tiles.dead = dead;
    g->tiles.ahead = g->tiles.join ? depth : NULL;
    g->tiles.unwritten = unwritten && g->tiles.keep_depth;
}

// Attachments of a pass that none of its draws touches. Games keep a whole
// G-buffer bound while they draw decals or lights on part of it, and a tiler
// would read the rest from memory and write it back unchanged.
void black_gpu_pass_colors12(Gpu *g, uint32_t touched) {
    g->tiles.touched = g->tiles.keep_colors ? touched : UINT32_MAX;
}

static int start_tiles12(Gpu *g, const TileTargets *targets, VkExtent3D size, VkRenderPass pass) {
    struct Draw *d = g->draw;
    const TileLayout *layout = &targets->layout;
    Surface12 *depth = g->draw_depth12;
    const VkClearColorValue *fresh = g->tiles.fresh;
    unsigned n = layout->count, mask = 0, bound = 0;
    int keep = g->tiles.depth_kept && depth && layout->samples == VK_SAMPLE_COUNT_1_BIT;
    uint32_t idle = layout->samples == VK_SAMPLE_COUNT_1_BIT && !g->tiles.discard ? g->tiles.idle : 0;
    g->tiles.depth_kept = g->tiles.dropped = 0;
    g->tiles.idle = 0;
    g->tiles.load = (PassLoad12){0};
    VkClearValue values[MAX_COLORS12 + 1] = {0};
    VkFramebuffer fb = VK_NULL_HANDLE;
    CHECK(begin(g));
    if (!g->tiles.begin)
        CHECK(shared_framebuffer(g, targets->colors, n, targets->depth, size, pass, &fb));
    for (unsigned i = 0; i < n; ++i) {
        if (!layout->formats[i])
            continue;
        bound |= 1u << i;
        Surface12 *s = i ? g->colors12.targets[i] : g->draw_surface;
        Target *t = s ? &s->target : g->current;
        int bare = 0; // Nothing has written this level. The layout speaks for all of them.
        if (s) {
            s->batch = g->batch;
            bare = define_level12(s);
        }
        if (t->whole)
            CHECK(open_window12(g, t));
        if (s && s->format != layout->formats[i] && !fresh)
            flush_tile_target(g, t);
        if (fresh || pending_clear(g, t) || (s && (bare || t->layout == VK_IMAGE_LAYOUT_UNDEFINED)))
            mask |= 1u << i;
    }
    if (depth) {
        depth->batch = g->batch;
        if (depth->target.whole)
            depth_window12(&depth->target);
        if (layout->depth_layout != VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL) {
            if (depth->target.layout == VK_IMAGE_LAYOUT_UNDEFINED && !pending_clear(g, &depth->target))
                CHECK(black_surface_clear_depth12(g, depth, 1.0f));
            flush_tile_target(g, &depth->target);
        } else if (depth->target.layout == VK_IMAGE_LAYOUT_UNDEFINED) {
            mask |= DEPTH_CLEAR | STENCIL_CLEAR;
            values[n].depthStencil.depth = g->tiles.clearing ? 0.0f : 1.0f;
        } else {
            TileClear *clear = pending_clear(g, &depth->target);
            if (clear && (clear->aspects & VK_IMAGE_ASPECT_DEPTH_BIT))
                mask |= DEPTH_CLEAR;
            if (clear && (clear->aspects & VK_IMAGE_ASPECT_STENCIL_BIT))
                mask |= STENCIL_CLEAR;
        }
    }
    // Packed depth/stencil can be discarded only as a whole resource.
    mask |= g->tiles.discard;
    if (layout->depth_layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL)
        mask &= ~(DROP_DEPTH_IN | DROP_DEPTH_OUT);
    if ((mask || (depth && layout->depth_layout != VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL)) &&
        !g->tiles.begin)
        CHECK(legacy_clear_pass(g, layout, mask, &pass));
    for (unsigned i = 0; i < n; ++i) {
        if (!layout->formats[i])
            continue;
        Surface12 *s = i ? g->colors12.targets[i] : g->draw_surface;
        Target *t = s ? &s->target : g->current;
        if (!take_clear(g, t, &values[i]))
            CHECK(prepare_image(g, t, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
        if (fresh)
            values[i].color = *fresh;
    }
    if (depth && !take_clear(g, &depth->target, &values[n]))
        transition_depth12(g, &depth->target, dsv_range12(depth), layout->depth_layout);
    d->area = (VkRect2D){.extent = {size.width, size.height}};
    d->targets = *targets;
    if (!g->tiles.begin) {
        if (n == 1 && bound && layout->samples == VK_SAMPLE_COUNT_4_BIT && !g->tiles.discard &&
            record_msaa(g, (VkRenderingAttachmentInfoKHR){.clearValue = values[0]},
                        (VkRenderingAttachmentInfoKHR){.clearValue = values[1]}, pass, fb, mask))
            return VK_SUCCESS;
        // Clear values follow the attachments, which skip the absent colors.
        VkClearValue packed[MAX_COLORS12 + 1];
        unsigned used = 0;
        for (unsigned i = 0; i < n + !!depth; ++i)
            if (i == n || layout->formats[i])
                packed[used++] = values[i];
        VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
            .renderPass = pass, .framebuffer = fb, .renderArea = d->area,
            .clearValueCount = mask ? used : 0, .pClearValues = packed};
        count_draw_pass(&g->stats, g->cmd, d->area.extent, targets->colors, n, targets->depth, pass);
        pass_formats(g, layout);
        ++g->pass_serial12;
        vkCmdBeginRenderPass(g->cmd, &info, g->secondary12
            ? VK_SUBPASS_CONTENTS_SECONDARY_COMMAND_BUFFERS : VK_SUBPASS_CONTENTS_INLINE);
        g->rendering = 1;
        return VK_SUCCESS;
    }
    VkRenderingAttachmentInfoKHR colors[MAX_COLORS12];
    for (unsigned i = 0; i < n; ++i)
        colors[i] = (VkRenderingAttachmentInfoKHR){
            .sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO_KHR,
            .imageView = targets->colors[i], .imageLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            .loadOp = mask & (1u << i) ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD,
            .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .clearValue = values[i]};
    VkRenderingAttachmentInfoKHR ds = {.sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO_KHR,
        .imageView = targets->depth, .imageLayout = layout->depth_layout,
        .loadOp = mask & DEPTH_CLEAR ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD,
        .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .clearValue = values[n]};
    if (g->tiles.discard) {
        if (n == 1 && (mask & DROP_COLOR_IN))
            colors[0].loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        if (n == 1 && (mask & DROP_COLOR_OUT)) {
            colors[0].storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
            if (colors[0].loadOp != VK_ATTACHMENT_LOAD_OP_LOAD) {
                VkImageView view = transient_view(g, g->draw_surface, layout->formats[0], 0);
                if (view)
                    colors[0].imageView = view;
            }
        }
        if (mask & DROP_DEPTH_IN)
            ds.loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        if (mask & DROP_DEPTH_OUT) {
            ds.storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
            if (ds.loadOp != VK_ATTACHMENT_LOAD_OP_LOAD && !tile_pipeline(layout).stencilAttachmentFormat) {
                VkImageView view = transient_view(g, depth, layout->depth, 1);
                if (view)
                    ds.imageView = view;
            }
        }
    }
    if (g->tiles.dead && g->tiles.dead == g->draw_surface && n == 1 && bound &&
        layout->samples == VK_SAMPLE_COUNT_1_BIT) {
        colors[0].storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
        if (colors[0].loadOp == VK_ATTACHMENT_LOAD_OP_LOAD)
            colors[0].loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        g->tiles.dropped = 1;
    }
    // A pending clear of either aspect reaches memory only through the store.
    if (keep && !(mask & (DEPTH_CLEAR | STENCIL_CLEAR | DROP_DEPTH_IN | DROP_DEPTH_OUT))) {
        ds.storeOp = VK_ATTACHMENT_STORE_OP_NONE_KHR;
        g->tiles.depth_kept = 1;
    }
    // A clear, or an image without contents yet, does need its store.
    idle &= ~mask & (bound | (depth && !(mask & (DEPTH_CLEAR | STENCIL_CLEAR)) ? DEPTH_TOUCHED12 : 0));
    if (g->tiles.dropped)
        idle &= ~1u;
    // They still load. An Adreno 840 (driver 0x8034a034) lost what memory held after a
    // pass of several draws with LOAD_OP_NONE as well, and loading them cost nothing in
    // that frame.
    if (idle)
        idle = promise_idle12(&g->tiles, targets->colors, n, targets->depth, idle);
    for (unsigned i = 0; i < n; ++i)
        if (idle & (1u << i))
            colors[i].storeOp = VK_ATTACHMENT_STORE_OP_NONE_KHR;
    if (idle & DEPTH_TOUCHED12) {
        ds.storeOp = VK_ATTACHMENT_STORE_OP_NONE_KHR;
        g->tiles.depth_kept = 1;
    }
    g->tiles.idle = idle;
    VkRenderingAttachmentInfoKHR stencil = ds;
    if (!(mask & DROP_DEPTH_IN))
        stencil.loadOp = mask & STENCIL_CLEAR ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD;
    if (!g->tiles.discard && n == 1 && bound && layout->samples == VK_SAMPLE_COUNT_4_BIT &&
        record_msaa(g, colors[0], ds, pass, fb, mask)) {
        d->msaa.stencil = stencil;
        return VK_SUCCESS;
    }
    open_tuner12(g, targets, mask, idle);
    begin_rendering(g, colors, &ds, &stencil,
                    g->secondary12 ? VK_RENDERING_CONTENTS_SECONDARY_COMMAND_BUFFERS_BIT_KHR : 0);
    g->rendering = 2;
    return VK_SUCCESS;
}

static int begin_fixed12(Gpu *g, unsigned index) {
    TileTargets targets = {.layout = fixed_layout12(g)};
    Surface12 *s = g->draw_surface;
    if (targets.layout.count && !s)
        CHECK(color_view(g, g->current->image, g->target_format, &g->current->view));
    for (unsigned i = 0; i < targets.layout.count; ++i)
        targets.colors[i] = i ? g->colors12.targets[i]->target.view :
                            s ? s->target.view : g->current->view;
    if (g->draw_depth12)
        targets.depth = g->draw_depth12->target.view;
    VkRenderPass pass = g->tiles.begin ? VK_NULL_HANDLE : g->draw->pass[index];
    return start_tiles12(g, &targets, s ? s->extent : g->extent, pass);
}

static int open_draw11(Gpu *g, const VkClearValue *color) {
    struct Draw *d = g->draw;
    VkFormat format = draw_format(g);
    unsigned i = pass_index(g, format);
    if (i >= d->pass_count || g->colors12.count)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->colors11.count)
        return color ? VK_ERROR_INITIALIZATION_FAILED : begin_colors11(g, d->pass[i], NULL, 0);
    VkFramebuffer pair;
    VkImageView dsv = VK_NULL_HANDLE;
    if (i >= DEPTH_ONLY11 && i < DEPTH_ONLY12) {
        Resource *depth = depth_resource11(g, g->depth_id11);
        if (!depth || color)
            return VK_ERROR_INITIALIZATION_FAILED;
        VkExtent3D size = {depth->width, depth->height, 1};
        CHECK(begin(g));
        CHECK(attach_depth11(g, depth, VK_NULL_HANDLE, size, d->pass[i], &pair, &dsv));
        return start_draw11(g, d->pass[i], pair, size, NULL, 0, NULL, 0, dsv);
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
        uint32_t mip = g->target_mip11, mask = 1u << mip;
        target = &r->attachment[mip];
        size = (VkExtent3D){mip_size(r->width, mip), mip_size(r->height, mip), 1};
        target->layout = r->initialized & mask ? VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL
                                               : VK_IMAGE_LAYOUT_UNDEFINED;
        if (!(r->initialized & mask) && !color)
            color = &zero;
    }
    int alternate = r ? format != r->format : !surface && format != g->target_format;
    VkFramebuffer *fb = alternate ? &target->alternate_fb : &target->fb;
    VkImageView *view = alternate ? &target->alternate_view : &target->view;
    if (r && alternate && format == VK_FORMAT_R8G8B8A8_SNORM) {
        view = &target->snorm_view11;
        fb = &target->snorm_fb11;
    }
    if (g->depth_id11 != UINT32_MAX) {
        Resource *depth = &g->material->objects[g->depth_id11];
        if (depth->width != size.width || depth->height != size.height)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(begin(g));
        CHECK(level_view11(g, target->image, target->slice, r ? target->mip : 0, format, view));
        CHECK(attach_depth11(g, depth, *view, size, d->pass[i], &pair, &dsv));
        fb = &pair;
    } else if (!*fb) {
        CHECK(level_view11(g, target->image, target->slice, r ? target->mip : 0, format, view));
        CHECK(framebuffer(g, *view, d->pass[i], size, fb));
    }
    if (g->draw_surface && target == &g->draw_surface->target)
        define_level12(g->draw_surface);
    VkClearValue queued;
    if (r && !target->mip && take_color11(g, g->target_id11, format, &queued) && !color)
        color = &queued;
    if ((!color || g->tiles.late_clears11) && target == g->current && format == g->target_format &&
        take_clear(g, target, &queued))
        color = color ? color : &queued;
    else
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    if (r) {
        g->rendering11[0] = target;
        r->referenced = g->batch;
        mark_uploaded(r, 0, 1, 1u << target->mip);
    }
    if (surface)
        surface->batch = g->batch;
    return start_draw11(g, color ? d->clear[i] : d->pass[i], *fb, size, color, color != NULL, view, 1, dsv);
}

static int begin_draw(Gpu *g, const VkClearValue *color) {
    if (g->draw->fixed12 && !color)
        return begin_fixed12(g, pass_index(g, draw_format(g)));
    const int opening = g->opening11;
    g->opening11 = 1;
    int rc = open_draw11(g, color);
    g->opening11 = opening;
    return rc;
}

#include "untiled12.h"
#include "record12.h"
#include "record11.h"
#include "seed11.h"
#include "faded11.h"
#include "dump11.h"
#include "hold11.h"

static int indirect_geometry12(Gpu *g, const Variant *v, const Stream *streams, const Index *index,
                               const uint32_t *limits);
static void issue_indirect12(Gpu *g, int indexed);

static VkRenderPass active_pass12(const struct Draw *d);

// A DXIL pipeline has opened its pass before the size of the reads is known.
// Copies by the GPU end that pass. Open it again: its command buffer keeps the
// descriptors. A secondary does not, and other passes discard when they end.
__attribute__((cold, noinline))
static int pad_draw12(Gpu *g, Stream *streams) {
    struct Draw *d = g->draw;
    const int open = d->spirv12 && g->rendering, kept = g->tiles.depth_kept;
    const TileTargets targets = d->targets;
    const VkExtent3D size = {d->area.extent.width, d->area.extent.height, 1};
    if (open && (g->rendering == 3 || g->tiles.discard) && local_views12(g, streams))
        return refused_copy12(g, streams, g->rendering == 3 ? "reads past the view with MSAA" :
                                                              "reads past the view in a pass that discards");
    CHECK(pad_views12(g, streams));
    if (!open || g->rendering)
        return VK_SUCCESS;
    g->tiles.depth_kept = kept;
    return start_tiles12(g, &targets, size, active_pass12(d));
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
    // Lists never restart. The pipeline that has it on is dynamic between both.
    if (g->geometry && (d->spirv12 || d->fixed12))
        g->geometry->strips = d->spirv12 && d->restart12 &&
                              (d->topology12 == VK_PRIMITIVE_TOPOLOGY_LINE_STRIP ||
                               d->topology12 == VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP ||
                               d->topology12 == VK_PRIMITIVE_TOPOLOGY_LINE_STRIP_WITH_ADJACENCY ||
                               d->topology12 == VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP_WITH_ADJACENCY);
    if (g->indirect.args)
        CHECK(indirect_geometry12(g, d->active, streams, index, limits));
    else
        CHECK(geometry_bounds(g, streams, d->active->loose ? NULL : d->active->strides, d->active->widths, d->active->slots, first,
                              count, index, limits, d->active->rates, instance_start, instances));
    const int past = g->geometry->short12 != 0;
    Stream padded[STREAMS];
    if (past && !exact_views12(g)) {
        memcpy(padded, streams, sizeof(padded));
        CHECK(pad_draw12(g, padded));
        streams = padded;
    }
    struct Material *m = g->material;
    if (m && m->bound && m->bound->sampled_depth11)
        CHECK(prepare_depth_reads11(g, m->bound));
    if (g->late_count11 && m && m->bound && late_read11(g, m->bound, m->active->slots)) {
        leave_draw11(g);
        flush_reads11(g, m->bound, m->active->slots);
    }
    if (g->rendering && d->pass_open11 && pass_idle11(g) && depth_uses11(d->active))
        break_idle11(g);
    if (!g->rendering && !instance_start && !rect11 && d->fixed12 && !past) {
        VkCommandBuffer recorded = recorded_draw12(g, viewport, streams, index, scissor,
                                                    first, count, instances);
        if (recorded) {
            g->secondary12 = 1;
            int rc = begin_draw(g, NULL);
            g->secondary12 = 0;
            if (rc)
                return rc;
            vkCmdExecuteCommands(g->cmd, 1, &recorded);
            ++g->stats.frame.pipelines;
            m->bound->batch = g->batch;
            for (uint32_t i = 0; i < m->active->slots; ++i)
                m->objects[m->bound->ids[i]].referenced = g->batch;
            end_draw(g);
            // ExecuteCommands invalidates the primary's graphics state.
            d->recorder.cmd = VK_NULL_HANDLE;
            forget_sets12(g);
            return VK_SUCCESS;
        }
    }
    if (!g->rendering)
        CHECK(begin_draw(g, NULL));
    CHECK(open_pass11(g));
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
    if (d->pass_open11)
        return draw11(g, viewport, streams, first, count, index, scissor, instances, instance_start,
                      factors, stencil_masks_ref);
    Recorder *r = batch_recorder(g);
    if (r->set) {
        r->set = VK_NULL_HANDLE;
        m->dirty = 1;
    }
    r->static_cull = d->spirv12;
    r->loose = d->active->loose;
    VkPipeline pipeline = draw_pipeline11(m, d->active);
    int changed = r->pipeline != pipeline;
    use_variant(g, r, d->active, pipeline, DRAW_WHOLE11, d->cull, d->ccw, factors, stencil_masks_ref);
    // Patch pipelines keep their only topology in the pipeline.
    if (g->tiles.topology && d->spirv12 && d->topology12 != VK_PRIMITIVE_TOPOLOGY_PATCH_LIST &&
        (changed || r->topology12 != d->topology12))
        set_topology12(g->tiles.topology, g->cmd, (VkPrimitiveTopology)(r->topology12 = d->topology12));
    const unsigned colors = g->colors12.count;
    const int skip = d->spirv12 ? skipped12(colors > 2 ? SKIP_COLORS12 :
                                            !colors && !g->draw_surface && g->draw_depth12 ? SKIP_DEPTH12 :
                                            SKIP_REST12) : 0;
    const VkRect2D one = {.extent = {1, 1}};
    use_scissor(r, skip ? &one : scissor ? scissor : &d->area);
    if (skip == SKIP_WORK12)
        return VK_SUCCESS;
    if (m && m->active && m->dirty) {
        CHECK(settle_material(g));
        forget_sets12(g);
        vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, m->active->pipeline, 0, 1,
                                &m->bound->set, m->active->dynamic_count, m->offsets12);
    }
    if (gpu_gap_enabled)
        count_draw(g, (uint64_t)count * instances, stencil_masks_ref);
    ++g->tiles.load.draws;
    g->tiles.load.indirect += g->indirect.args != VK_NULL_HANDLE;
    g->tiles.load.vertices += (uint64_t)count * instances;
    if (g->indirect.args) {
        bind_geometry(g, r, viewport, streams, d->active->slots, index, instance_slots, 0,
                      0, d->active->rates, 0, d->spirv12, 0, 0);
        issue_indirect12(g, index != NULL);
        return VK_SUCCESS;
    }
    for (uint32_t base = 0, run; base != instances; base += run) {
        run = same_inputs(d->active, base, instances);
        const uint32_t start = bind_geometry(g, r, viewport, streams, d->active->slots, index, instance_slots,
                                              instance_start, d->active->manual_slots, d->active->rates, base,
                                              d->spirv12, first, count);
        if (index)
            vkCmdDrawIndexed(g->cmd, count, run, start, index->base, base);
        else
            vkCmdDraw(g->cmd, count, run, first, base);
    }
    return VK_SUCCESS;
}

int black_gpu_draw_instanced(Gpu *g, const float *viewport, const Stream streams[STREAMS],
                             uint32_t first, uint32_t count, const Index *index, const uint32_t *limits,
                             const VkRect2D *scissor, uint32_t instances, uint32_t instance_start,
                             uint32_t stencil_masks_ref, const uint32_t *factors) {
    if (stencil_masks_ref >> 24)
        return VK_ERROR_INITIALIZATION_FAILED;
    return draw_instanced(g, viewport, streams, first, count, index, limits, scissor, instances,
                          instance_start, factors, NULL, stencil_masks_ref);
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
        if (buffers) {
            forget_sources11(g);
            vkCmdPipelineBarrier(g->cmd, stages, stage, 0, 1, &barrier, 0, NULL, 0, NULL);
        } else {
            writes = prepare_storage11(g, m->active, m->bound->ids, stage, write);
        }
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
    if (faded11(g) && settled11(g)) {
        ++gpu_draws_open.faded;
        return VK_SUCCESS;
    }
    return draw_instanced(g, viewport, streams, first, count, index, NULL, NULL, instances,
                          instance_start, factors, rect, stencil_masks_ref);
}
