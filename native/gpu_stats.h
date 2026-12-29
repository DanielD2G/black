// Count commands when recorded, not when a D3D entry point or a cached pipeline is looked up.
typedef struct {
    uint32_t loads, clears, dont_care, stores, resolves;
    uint32_t depth; // One more than the load operation of the depth, or 0 without one.
} AttachmentOps;

typedef struct PassStats {
    struct PassStats *next;
    VkRenderPass pass;
    AttachmentOps ops;
} PassStats;

typedef struct {
    uint64_t upload_bytes;
    AttachmentOps ops;
    uint32_t passes, full_copies, submits, pipelines, buffer_copies, sets, set_hits, set_repeats;
} FrameStats;

typedef struct {
    FrameStats frame;
    PassStats *passes;
    uint64_t count;
    int enabled;
    struct GpuTime *time;
    // A frame may span several deferred batches, each with its own query pools.
    uint64_t profile_draws, profile_dispatches, profile_api;
} GpuStats;

static inline void report_gpu(GpuStats *stats);
#define BLACK_GPU_PASS_TIMING 1
#include "gpu_time.h"
#include "barriers.h"

static inline void count_attachment(AttachmentOps *ops, VkAttachmentLoadOp load, VkAttachmentStoreOp store) {
    ops->loads += load == VK_ATTACHMENT_LOAD_OP_LOAD;
    ops->clears += load == VK_ATTACHMENT_LOAD_OP_CLEAR;
    ops->dont_care += load == VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    ops->stores += store == VK_ATTACHMENT_STORE_OP_STORE;
}

static inline VkResult create_draw_pass(VkDevice device, GpuStats *stats,
                                       const VkRenderPassCreateInfo *info, VkRenderPass *out) {
    VkResult result = vkCreateRenderPass(device, info, NULL, out);
    if (result != VK_SUCCESS || (!stats->enabled && !stats->time))
        return result;
    PassStats *p = calloc(1, sizeof(*p));
    if (!p) {
        vkDestroyRenderPass(device, *out, NULL);
        *out = VK_NULL_HANDLE;
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    p->pass = *out;
    p->next = stats->passes;
    stats->passes = p;
    for (unsigned i = 0; i < info->attachmentCount; ++i) {
        const VkAttachmentDescription *a = &info->pAttachments[i];
        count_attachment(&p->ops, a->loadOp, a->storeOp);
        if (a->finalLayout != VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL)
            p->ops.depth = a->loadOp + 1;
    }
    for (unsigned i = 0; i < info->subpassCount; ++i) {
        const VkSubpassDescription *sub = &info->pSubpasses[i];
        if (sub->pResolveAttachments)
            for (unsigned j = 0; j < sub->colorAttachmentCount; ++j)
                p->ops.resolves += sub->pResolveAttachments[j].attachment != VK_ATTACHMENT_UNUSED;
    }
    return result;
}

static inline GpuMark open_draw_pass(GpuStats *stats, VkExtent2D area, const VkImageView *colors,
                                     unsigned n, VkImageView depth, VkRenderPass pass) {
    if (!stats->enabled && !stats->time)
        return (GpuMark){0};
    const PassStats *p = stats->passes;
    while (p && p->pass != pass)
        p = p->next;
    return gpu_pass_open(stats, area, colors, n, depth, p ? p->ops : (AttachmentOps){0});
}

// The pass that was opened last turned out to need other operations.
static inline void amend_draw_pass(GpuStats *stats, VkRenderPass from, VkRenderPass to) {
    const PassStats *a = NULL, *b = NULL;
    for (const PassStats *p = stats->passes; p; p = p->next) {
        a = p->pass == from ? p : a;
        b = p->pass == to ? p : b;
    }
    if (!a || !b)
        return;
    AttachmentOps *f = &stats->frame.ops;
    f->loads += b->ops.loads - a->ops.loads;
    f->clears += b->ops.clears - a->ops.clears;
    f->stores += b->ops.stores - a->ops.stores;
    if (stats->time && stats->time->count && stats->frame.passes <= GPU_PASSES)
        stats->time->passes[stats->time->count - 1].ops = b->ops;
}

static inline void count_draw_pass(GpuStats *stats, VkCommandBuffer cmd, VkExtent2D area,
                                   const VkImageView *colors, unsigned n, VkImageView depth, VkRenderPass pass) {
    before_work(cmd, WORK_OTHER, 0);
    gpu_mark_begin(cmd, open_draw_pass(stats, area, colors, n, depth, pass));
}

static inline void count_rendering(GpuStats *stats, VkCommandBuffer cmd, const VkRenderingInfo *info) {
    before_work(cmd, WORK_OTHER, 0);
    if (!stats->enabled && !stats->time)
        return;
    AttachmentOps ops = {0};
    VkImageView views[8], depth = VK_NULL_HANDLE;
    for (unsigned i = 0; i <= info->colorAttachmentCount; ++i) {
        const VkRenderingAttachmentInfo *a = i < info->colorAttachmentCount ? &info->pColorAttachments[i]
            : info->pDepthAttachment ? info->pDepthAttachment : info->pStencilAttachment;
        if (i < info->colorAttachmentCount)
            views[i] = a->imageView;
        else if (a)
            depth = a->imageView;
        if (!a || !a->imageView)
            continue;
        count_attachment(&ops, a->loadOp, a->storeOp);
        if (i == info->colorAttachmentCount)
            ops.depth = a->loadOp + 1;
        if (a->resolveMode && a->resolveImageView) {
            ++ops.resolves;
            ++ops.stores;
        }
    }
    gpu_pass_begin(stats, cmd, info->renderArea.extent, views, info->colorAttachmentCount, depth, ops);
}

#define black_stats_render(g, info) count_rendering(&(g)->stats, (g)->cmd, info)

static inline void report_gpu(GpuStats *stats) {
    if (!stats->enabled)
        return;
    const FrameStats *f = &stats->frame;
    fprintf(stderr, "compat gpu frame=%llu passes=%u loads=%u stores=%u resolves=%u full_copies=%u "
                    "submits=%u pipelines=%u upload_bytes=%llu buffer_copies=%u "
                    "sets=%u set_hits=%u set_repeats=%u\n",
            (unsigned long long)++stats->count, f->passes, f->ops.loads, f->ops.stores, f->ops.resolves,
            f->full_copies, f->submits, f->pipelines, (unsigned long long)f->upload_bytes, f->buffer_copies,
            f->sets, f->set_hits, f->set_repeats);
    stats->frame = (FrameStats){0};
}

static inline void free_gpu_stats(GpuStats *stats) {
    while (stats->passes) {
        PassStats *p = stats->passes;
        stats->passes = p->next;
        free(p);
    }
}

// BLACK_GPU_STATS only: count work recorded between render passes. The
// wrappers are defined before the macros, so they call those of driver12.h.
static inline void gpu_gap_add(uint32_t *field, uint32_t n) {
    __atomic_fetch_add(field, n, __ATOMIC_RELAXED);
}

static void emit_barrier(VkCommandBuffer c, VkPipelineStageFlags src, VkPipelineStageFlags dst,
                         VkDependencyFlags flags, uint32_t nm, const VkMemoryBarrier *m,
                         uint32_t nb, const VkBufferMemoryBarrier *b, uint32_t ni,
                         const VkImageMemoryBarrier *im) {
    if (gpu_gap_enabled) {
        GpuGap *g = &gpu_gap_open;
        gpu_gap_add(&g->barriers, 1);
        gpu_gap_add(&g->all, !!((src | dst) & VK_PIPELINE_STAGE_ALL_COMMANDS_BIT));
        __atomic_fetch_or(&g->src, src, __ATOMIC_RELAXED);
        __atomic_fetch_or(&g->dst, dst, __ATOMIC_RELAXED);
        for (uint32_t i = 0; i < ni; ++i)
            if (im[i].oldLayout != im[i].newLayout) {
                gpu_gap_add(&g->images, 1);
                unsigned l = (unsigned)im[i].newLayout;
                __atomic_fetch_or(&g->layouts, l < 31 ? 1u << l : 1u << 31, __ATOMIC_RELAXED);
            }
    }
    vkCmdPipelineBarrier(c, src, dst, flags, nm, m, nb, b, ni, im);
}

// Separates the barriers before a chosen operation from the operation.
static void gpu_op_start(VkCommandBuffer c, const char *kind, uint32_t work, int plain) {
    if (!gpu_gap_enabled || gpu_op_chosen(kind) != GPU_OPS_LIST)
        return;
    gpu_op_mark(c, NULL, 0, 0, 0);
    if (pending_barrier.cmd == c && pending_barrier.count) {
        before_work(c, work, plain);
        gpu_op_mark(c, "barrier", 0, 0, 0);
    }
}

#define BLACK_GAP_COUNT(field) \
    if (gpu_gap_enabled)       \
        gpu_gap_add(&gpu_gap_open.field, 1)

static inline void black_cmd_copy_buffer(VkCommandBuffer c, VkBuffer a, VkBuffer b, uint32_t n,
                                         const VkBufferCopy *r) {
    gpu_op_start(c, "copy_buffer", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdCopyBuffer(c, a, b, n, r);
    if (gpu_gap_enabled)
        gpu_op(c, "copy_buffer", (uint32_t)r->size, n, 0);
}
static inline void black_cmd_copy_buffer_image(VkCommandBuffer c, VkBuffer a, VkImage b, VkImageLayout l,
                                               uint32_t n, const VkBufferImageCopy *r) {
    gpu_op_start(c, "buffer_image", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdCopyBufferToImage(c, a, b, l, n, r);
    if (gpu_gap_enabled)
        gpu_op(c, "buffer_image", r->imageExtent.width, r->imageExtent.height, r->imageExtent.depth);
}
static inline void black_cmd_copy_image(VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b,
                                        VkImageLayout lb, uint32_t n, const VkImageCopy *r) {
    gpu_op_start(c, "copy_image", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdCopyImage(c, a, la, b, lb, n, r);
    if (gpu_gap_enabled)
        gpu_op(c, "copy_image", r->extent.width, r->extent.height, r->extent.depth);
}
static inline void black_cmd_copy_image_buffer(VkCommandBuffer c, VkImage a, VkImageLayout l, VkBuffer b,
                                               uint32_t n, const VkBufferImageCopy *r) {
    gpu_op_start(c, "image_buffer", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdCopyImageToBuffer(c, a, l, b, n, r);
    if (gpu_gap_enabled)
        gpu_op(c, "image_buffer", r->imageExtent.width, r->imageExtent.height, r->imageExtent.depth);
}
static inline void black_cmd_blit(VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b, VkImageLayout lb,
                                  uint32_t n, const VkImageBlit *r, VkFilter f) {
    gpu_op_start(c, "blit", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdBlitImage(c, a, la, b, lb, n, r, f);
    if (gpu_gap_enabled)
        gpu_op(c, "blit", 0, 0, 0);
}
static inline void black_cmd_resolve(VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b,
                                     VkImageLayout lb, uint32_t n, const VkImageResolve *r) {
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdResolveImage(c, a, la, b, lb, n, r);
}
static inline void black_cmd_fill(VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkDeviceSize s, uint32_t d) {
    gpu_op_start(c, "fill", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    // Adreno (8034a034) skips short fills at nonzero 64 KiB boundaries,
    // where D3D12 places buffers. Move the fill past its first word.
    const VkDeviceSize bytes = s;
    if (o && o % 65536 == 0 && s >= 4 && s < 65536) {
        vkCmdUpdateBuffer(c, b, o, 4, &d);
        o += 4;
        s -= 4;
    }
    if (s)
        vkCmdFillBuffer(c, b, o, s, d);
    if (gpu_gap_enabled)
        gpu_op(c, "fill", (uint32_t)bytes, 0, 0);
}
static inline void black_cmd_update(VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkDeviceSize s,
                                    const void *d) {
    gpu_op_start(c, "update", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(copies);
    vkCmdUpdateBuffer(c, b, o, s, d);
    if (gpu_gap_enabled)
        gpu_op(c, "update", (uint32_t)s, 0, 0);
}
static inline void black_cmd_dispatch(VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z) {
    gpu_op_start(c, "dispatch", WORK_COMPUTE, 1);
    before_work(c, WORK_COMPUTE, 1);
    BLACK_GAP_COUNT(dispatches);
    if (gpu_ops_time && gpu_ops_time->owner)
        ++gpu_ops_time->owner->profile_dispatches;
    vkCmdDispatch(c, x, y, z);
    if (gpu_gap_enabled)
        gpu_op(c, "dispatch", x, y, z);
}
static inline void black_cmd_dispatch_indirect(VkCommandBuffer c, VkBuffer b, VkDeviceSize o) {
    gpu_op_start(c, "indirect", WORK_COMPUTE, 0);
    before_work(c, WORK_COMPUTE, 0);
    BLACK_GAP_COUNT(dispatches);
    if (gpu_ops_time && gpu_ops_time->owner)
        ++gpu_ops_time->owner->profile_dispatches;
    vkCmdDispatchIndirect(c, b, o);
    if (gpu_gap_enabled)
        gpu_op(c, "indirect", 0, 0, 0);
}
static inline void black_cmd_clear_color(VkCommandBuffer c, VkImage i, VkImageLayout l,
                                         const VkClearColorValue *v, uint32_t n,
                                         const VkImageSubresourceRange *r) {
    gpu_op_start(c, "clear", WORK_OTHER, 0);
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(clears);
    vkCmdClearColorImage(c, i, l, v, n, r);
    if (gpu_gap_enabled)
        gpu_op(c, "clear", 0, 0, 0);
}
static inline void black_cmd_clear_depth(VkCommandBuffer c, VkImage i, VkImageLayout l,
                                         const VkClearDepthStencilValue *v, uint32_t n,
                                         const VkImageSubresourceRange *r) {
    before_work(c, WORK_OTHER, 0);
    BLACK_GAP_COUNT(clears);
    vkCmdClearDepthStencilImage(c, i, l, v, n, r);
}
static inline void black_cmd_begin_pass(VkCommandBuffer c, const VkRenderPassBeginInfo *info,
                                        VkSubpassContents contents) {
    before_work(c, WORK_OTHER, 0);
    vkCmdBeginRenderPass(c, info, contents);
}
static inline void black_cmd_reset_queries(VkCommandBuffer c, VkQueryPool p, uint32_t first, uint32_t n) {
    before_work(c, WORK_OTHER, 0);
    vkCmdResetQueryPool(c, p, first, n);
}
static inline void black_cmd_copy_queries(VkCommandBuffer c, VkQueryPool p, uint32_t first, uint32_t n,
                                          VkBuffer b, VkDeviceSize o, VkDeviceSize stride,
                                          VkQueryResultFlags f) {
    before_work(c, WORK_OTHER, 0);
    vkCmdCopyQueryPoolResults(c, p, first, n, b, o, stride, f);
}
static inline VkResult black_begin_commands(VkCommandBuffer c, const VkCommandBufferBeginInfo *info) {
    drop_pending(&pending_barrier, c);
    return vkBeginCommandBuffer(c, info);
}
static inline VkResult black_end_commands(VkCommandBuffer c) {
    forget_pending(&pending_barrier, c);
    return vkEndCommandBuffer(c);
}
#undef BLACK_GAP_COUNT

#undef vkCmdPipelineBarrier
#undef vkCmdBeginRenderPass
#undef vkCmdResetQueryPool
#undef vkCmdCopyQueryPoolResults
#undef vkBeginCommandBuffer
#undef vkEndCommandBuffer
#undef vkCmdCopyBuffer
#undef vkCmdCopyBufferToImage
#undef vkCmdCopyImage
#undef vkCmdCopyImageToBuffer
#undef vkCmdBlitImage
#undef vkCmdResolveImage
#undef vkCmdFillBuffer
#undef vkCmdUpdateBuffer
#undef vkCmdDispatch
#undef vkCmdDispatchIndirect
#undef vkCmdClearColorImage
#undef vkCmdClearDepthStencilImage
#define vkCmdPipelineBarrier merge_barrier
#define vkCmdBeginRenderPass black_cmd_begin_pass
#define vkCmdResetQueryPool black_cmd_reset_queries
#define vkCmdCopyQueryPoolResults black_cmd_copy_queries
#define vkBeginCommandBuffer black_begin_commands
#define vkEndCommandBuffer black_end_commands
#define vkCmdCopyBuffer black_cmd_copy_buffer
#define vkCmdCopyBufferToImage black_cmd_copy_buffer_image
#define vkCmdCopyImage black_cmd_copy_image
#define vkCmdCopyImageToBuffer black_cmd_copy_image_buffer
#define vkCmdBlitImage black_cmd_blit
#define vkCmdResolveImage black_cmd_resolve
#define vkCmdFillBuffer black_cmd_fill
#define vkCmdUpdateBuffer black_cmd_update
#define vkCmdDispatch black_cmd_dispatch
#define vkCmdDispatchIndirect black_cmd_dispatch_indirect
#define vkCmdClearColorImage black_cmd_clear_color
#define vkCmdClearDepthStencilImage black_cmd_clear_depth
