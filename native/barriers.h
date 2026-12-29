#pragma once
// D3D12 programs announce one transition per resource, and each Vulkan barrier
// makes a tile GPU stop and write its caches back. Barriers with no work
// between them become one that waits for the union of their scopes.
enum { MERGED_IMAGES = 48 };

typedef struct {
    VkCommandBuffer cmd;
    VkPipelineStageFlags src, dst;
    VkAccessFlags from, to;
    uint32_t count, images;
    VkImageMemoryBarrier list[MERGED_IMAGES];
    // The command buffer whose work is known, what it recorded since a barrier
    // that waits for everything, and whether one between dispatches stood in
    // for such a barrier, which any other command still needs.
    VkCommandBuffer seen;
    uint32_t work, owed;
    // For tests: takes the stages of each barrier in place of Vulkan.
    VkPipelineStageFlags *log;
} PendingBarrier;

// Every command between barriers is one of these.
enum { WORK_COMPUTE = 1, WORK_OTHER = 2 };

static PendingBarrier pending_barrier;
// Devices record on their own threads, so only a lone one may keep a barrier.
static uint32_t barrier_devices;

static inline void barrier_device(int step) {
    __atomic_fetch_add(&barrier_devices, (uint32_t)step, __ATOMIC_RELAXED);
}

static int merges_barriers(void) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *flag = getenv("BLACK_MERGE_BARRIERS");
        enabled = !flag || strcmp(flag, "0");
    }
    return enabled && __atomic_load_n(&barrier_devices, __ATOMIC_RELAXED) == 1;
}

static inline int spans_meet(uint32_t a, uint32_t an, uint32_t b, uint32_t bn) {
    return (bn == VK_REMAINING_MIP_LEVELS || a < b + bn) && (an == VK_REMAINING_MIP_LEVELS || b < a + an);
}

static int same_texels(const VkImageMemoryBarrier *a, const VkImageMemoryBarrier *b) {
    const VkImageSubresourceRange *x = &a->subresourceRange, *y = &b->subresourceRange;
    return a->image == b->image && x->aspectMask & y->aspectMask &&
           spans_meet(x->baseMipLevel, x->levelCount, y->baseMipLevel, y->levelCount) &&
           spans_meet(x->baseArrayLayer, x->layerCount, y->baseArrayLayer, y->layerCount);
}

static void emit_barrier(VkCommandBuffer c, VkPipelineStageFlags src, VkPipelineStageFlags dst,
                         VkDependencyFlags flags, uint32_t nm, const VkMemoryBarrier *m,
                         uint32_t nb, const VkBufferMemoryBarrier *b, uint32_t ni,
                         const VkImageMemoryBarrier *im);

// D3D12 lets a shader write anything through its heap, so a barrier between two
// dispatches waits for every stage and cleans every cache. A tiler then stops
// for attachments that nobody drew. BLACK_NARROW_BARRIERS12=1 joins only
// compute to compute where nothing else ran since the last whole barrier.
static int narrows_barriers(void) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *flag = getenv("BLACK_NARROW_BARRIERS12");
        enabled = flag && !strcmp(flag, "1");
    }
    return enabled && merges_barriers();
}

static int whole_barrier(const PendingBarrier *p) {
    const VkAccessFlags all = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
    return p->src & p->dst & VK_PIPELINE_STAGE_ALL_COMMANDS_BIT && p->from & VK_ACCESS_MEMORY_WRITE_BIT &&
           (p->to & all) == all;
}

static int shader_layout(VkImageLayout layout) {
    return layout == VK_IMAGE_LAYOUT_GENERAL || layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
}

static int skips_waits12(void); // See skip12.h.

// Leaves nothing to wait for, only the images that have no contents yet or that
// the screen shows.
static void drop_waits(PendingBarrier *p) {
    uint32_t n = 0;
    for (uint32_t i = 0; i < p->images; ++i) {
        const VkImageLayout from = p->list[i].oldLayout;
        if (from == VK_IMAGE_LAYOUT_UNDEFINED || from == VK_IMAGE_LAYOUT_PRESENT_SRC_KHR ||
            p->list[i].newLayout == VK_IMAGE_LAYOUT_PRESENT_SRC_KHR) {
            p->list[n] = p->list[i];
            p->list[n++].srcAccessMask = 0;
        }
    }
    p->images = n;
    p->src = VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT;
    p->from = p->to = 0;
}

static void send_barrier(PendingBarrier *p, VkCommandBuffer c) {
    if (!p->log && skips_waits12() && !((p->src | p->dst) & VK_PIPELINE_STAGE_HOST_BIT)) {
        drop_waits(p);
        if (!p->images) {
            p->count = 0;
            return;
        }
    }
    VkMemoryBarrier all = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = p->from,
                           .dstAccessMask = p->to};
    p->count = 0;
    if (p->log) {
        *p->log++ = p->src;
        *p->log++ = p->dst;
        return;
    }
    emit_barrier(c, p->src, p->dst, 0, p->from || p->to, &all, 0, NULL, p->images, p->list);
}

static void flush_pending(PendingBarrier *p, VkCommandBuffer c) {
    if (p->cmd != c || !p->count)
        return;
    const int owed = p->seen == c && p->owed;
    if (owed) {
        // This stage mask does not include the host.
        p->src |= VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        p->dst |= VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        p->from |= VK_ACCESS_MEMORY_WRITE_BIT;
        p->to |= VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
    }
    if (whole_barrier(p))
        p->work = p->owed = 0;
    // A layout change orders only its own accesses, so it takes the others too.
    for (uint32_t i = 0; (owed || p->count > 1) && i < p->images; ++i) {
        p->list[i].srcAccessMask |= p->from;
        p->list[i].dstAccessMask |= p->to;
    }
    send_barrier(p, c);
}

static void start_pending(PendingBarrier *p, VkCommandBuffer c) {
    if (p->cmd == c && p->count)
        return;
    p->cmd = c;
    p->src = p->dst = 0;
    p->from = p->to = 0;
    p->images = 0;
    p->count = 0;
}

// What a narrow barrier left out, for a command that is not a dispatch.
static void settle_pending(PendingBarrier *p, VkCommandBuffer c) {
    if (p->seen == c && p->owed) {
        start_pending(p, c);
        p->count += !p->count;
    }
    flush_pending(p, c);
}

// Whoever records next in this command buffer starts knowing nothing.
static void forget_pending(PendingBarrier *p, VkCommandBuffer c) {
    settle_pending(p, c);
    if (p->seen == c)
        p->seen = VK_NULL_HANDLE;
}

// A command buffer that starts over, or whose device goes away, never got the
// end that settles it. Vulkan may give its address to the next one, where the
// barrier would name images that are gone.
static void drop_pending(PendingBarrier *p, VkCommandBuffer c) {
    if (p->cmd == c)
        p->count = p->images = 0;
    if (p->seen == c) {
        p->seen = VK_NULL_HANDLE;
        p->owed = 0;
    }
}

static int narrow_pending(const PendingBarrier *p) {
    int narrow = p->work == WORK_COMPUTE && whole_barrier(p) &&
                 !((p->src | p->dst) & VK_PIPELINE_STAGE_HOST_BIT);
    for (uint32_t i = 0; narrow && i < p->images; ++i)
        narrow = shader_layout(p->list[i].oldLayout) && shader_layout(p->list[i].newLayout);
    return narrow;
}

// Called before each command with the kind of work that it is. Only a plain
// dispatch reads nothing outside the compute stage.
static void track_pending(PendingBarrier *p, VkCommandBuffer c, uint32_t work, int plain) {
    if (p->seen != c) {
        // Earlier submissions may hold anything, up to the first whole barrier.
        if (p->seen)
            settle_pending(p, p->seen);
        p->seen = c;
        p->work = WORK_COMPUTE | WORK_OTHER;
        p->owed = 0;
    }
    if (!plain) {
        settle_pending(p, c);
    } else if (p->cmd == c && p->count && narrow_pending(p)) {
        p->src = p->dst = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
        p->from = VK_ACCESS_SHADER_WRITE_BIT;
        p->to = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_UNIFORM_READ_BIT;
        for (uint32_t i = 0; i < p->images; ++i) {
            p->list[i].srcAccessMask = p->from;
            p->list[i].dstAccessMask = p->to;
        }
        send_barrier(p, c);
        p->owed = 1;
    } else {
        flush_pending(p, c);
    }
    p->work |= work;
}

static void before_work(VkCommandBuffer c, uint32_t work, int plain) {
    if (narrows_barriers())
        track_pending(&pending_barrier, c, work, plain);
    else
        forget_pending(&pending_barrier, c);
}

static void merge_pending(PendingBarrier *p, VkCommandBuffer c, VkPipelineStageFlags src,
                          VkPipelineStageFlags dst, uint32_t nm, const VkMemoryBarrier *m, uint32_t nb,
                          const VkBufferMemoryBarrier *b, uint32_t ni, const VkImageMemoryBarrier *im) {
    if (p->cmd == c && p->count) {
        int full = p->images + ni > MERGED_IMAGES;
        for (uint32_t i = 0; !full && i < ni; ++i)
            for (uint32_t j = 0; !full && j < p->images; ++j)
                full = same_texels(&im[i], &p->list[j]);
        if (full)
            flush_pending(p, c);
    }
    start_pending(p, c);
    ++p->count;
    p->src |= src;
    p->dst |= dst;
    for (uint32_t i = 0; i < nm; ++i) {
        p->from |= m[i].srcAccessMask;
        p->to |= m[i].dstAccessMask;
    }
    for (uint32_t i = 0; i < nb; ++i) {
        p->from |= b[i].srcAccessMask;
        p->to |= b[i].dstAccessMask;
    }
    for (uint32_t i = 0; i < ni; ++i)
        p->list[p->images++] = im[i];
}

static void merge_barrier(VkCommandBuffer c, VkPipelineStageFlags src, VkPipelineStageFlags dst,
                          VkDependencyFlags flags, uint32_t nm, const VkMemoryBarrier *m,
                          uint32_t nb, const VkBufferMemoryBarrier *b, uint32_t ni,
                          const VkImageMemoryBarrier *im) {
    int direct = flags || ni > MERGED_IMAGES || !merges_barriers();
    for (uint32_t i = 0; i < nb; ++i)
        direct |= b[i].srcQueueFamilyIndex != b[i].dstQueueFamilyIndex;
    for (uint32_t i = 0; i < ni; ++i)
        direct |= im[i].srcQueueFamilyIndex != im[i].dstQueueFamilyIndex || im[i].pNext;
    if (direct) {
        settle_pending(&pending_barrier, c);
        emit_barrier(c, src, dst, flags, nm, m, nb, b, ni, im);
        return;
    }
    merge_pending(&pending_barrier, c, src, dst, nm, m, nb, b, ni, im);
}

// For tests: the stages of the barriers that a list of commands gets. `d` is a
// dispatch, `n` an indirect one, `x` other work and `e` the end. `w` waits for
// everything, `i` and `a` also move an image between shaders or to a pass, `t`
// only moves one after a copy, and `h` lets the host read. `r` begins the command
// buffer again without an end.
uint32_t black_test_barriers12(const char *list, uint32_t *stages) {
    const VkAccessFlags all = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
    const VkCommandBuffer c = (VkCommandBuffer)(uintptr_t)8;
    PendingBarrier p = {.log = stages};
    uintptr_t image = 0;
    for (; *list; ++list) {
        VkMemoryBarrier m = {.srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = all};
        VkImageMemoryBarrier im = {
            .oldLayout = *list == 't' ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_GENERAL,
            .newLayout = *list == 'a' ? VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
            .image = (VkImage)(16 * ++image)};
        const VkPipelineStageFlags any = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        if (*list == 'd' || *list == 'n')
            track_pending(&p, c, WORK_COMPUTE, *list == 'd');
        else if (*list == 'x')
            track_pending(&p, c, WORK_OTHER, 0);
        else if (*list == 'e')
            forget_pending(&p, c);
        else if (*list == 'r')
            drop_pending(&p, c);
        else if (*list == 't')
            merge_pending(&p, c, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, NULL,
                          0, NULL, 1, &im);
        else
            merge_pending(&p, c, any, *list == 'h' ? VK_PIPELINE_STAGE_HOST_BIT : any, *list != 'h', &m, 0, NULL,
                          *list != 'w' && *list != 'h', &im);
    }
    return (uint32_t)(p.log - stages) / 2;
}
