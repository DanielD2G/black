#pragma once

// A list writer can record the next use of a stable set of bindings before
// the queue sees the list. Never retain pointers into a guest address space.
// Retirement and descriptor rewrites invalidate the snapshot. At execution,
// check the actual buffers and offsets after volatile uploads are resolved.
typedef struct {
    VkPipeline pipeline;
    VkPipelineLayout layout;
    VkDescriptorSet set;
    VkRenderPass pass;
    VkFormat format;
    VkViewport viewport;
    VkRect2D scissor;
    uint32_t offsets[8], dynamic, cull, ccw;
    uint32_t slots, first, count, instances, index_type;
    int32_t base;
    Bound vertices[STREAMS], index;
} DrawState12;

typedef struct {
    uintptr_t owner;
    VkCommandPool pool;
    VkCommandBuffer cmd;
} Writer12;

struct Direct12 {
    DrawState12 last;
    uint64_t epoch, recorded, submitted;
    Writer12 writers[16];
    VkCommandBuffer ready;
};

static void free_direct12(Gpu *g) {
    if (!g->direct)
        return;
    if (getenv("BLACK_PROFILE"))
        fprintf(stderr, "D3D12 secondary recorded=%llu submitted=%llu\n",
                (unsigned long long)g->direct->recorded, (unsigned long long)g->direct->submitted);
    for (unsigned i = 0; i < 16; ++i)
        vkDestroyCommandPool(g->device, g->direct->writers[i].pool, NULL);
    free(g->direct);
    g->direct = NULL;
}

static int writer12(Gpu *g, Writer12 *w) {
    if (!w->pool) {
        VkCommandPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
            .queueFamilyIndex = g->adapter->family, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
        CHECK(vkCreateCommandPool(g->device, &info, NULL, &w->pool));
    }
    if (!w->cmd) {
        VkCommandBufferAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
            .commandPool = w->pool, .level = VK_COMMAND_BUFFER_LEVEL_SECONDARY, .commandBufferCount = 1};
        CHECK(vkAllocateCommandBuffers(g->device, &alloc, &w->cmd));
    }
    return vkResetCommandPool(g->device, w->pool, 0);
}

// Called once at Close, only for the thread that owns a local device flight.
// Command pools stay on the device until idle teardown. The allocator cannot
// reset an in-flight secondary, including one in an unsubmitted primary.
void black_record_draw12(Gpu *g, uintptr_t owner, uint32_t instances) {
    if (!g || !g->direct || g->recording || g->pending)
        return;
    struct Direct12 *r = g->direct;
    r->ready = VK_NULL_HANDLE;
    DrawState12 *s = &r->last;
    if (r->epoch != g->draw_epoch || !s->pipeline || instances != s->instances)
        return;
    Writer12 *w = NULL;
    for (unsigned i = 0; i < 16; ++i)
        if (!r->writers[i].owner || r->writers[i].owner == owner) {
            w = &r->writers[i];
            break;
        }
    if (!w || writer12(g, w))
        return;
    w->owner = owner;
    VkCommandBufferInheritanceRenderingInfoKHR rendering = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_RENDERING_INFO_KHR,
        .colorAttachmentCount = 1, .pColorAttachmentFormats = &s->format,
        .rasterizationSamples = VK_SAMPLE_COUNT_1_BIT};
    VkCommandBufferInheritanceInfo inherit = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_INHERITANCE_INFO,
        .pNext = g->tiles.begin ? &rendering : NULL, .renderPass = s->pass};
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT | VK_COMMAND_BUFFER_USAGE_RENDER_PASS_CONTINUE_BIT,
        .pInheritanceInfo = &inherit};
    VkCommandBuffer cmd = w->cmd;
    if (vkBeginCommandBuffer(cmd, &begin))
        return;
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, s->pipeline);
    if (g->tiles.cull) {
        set_cull12(g->tiles.cull, cmd, s->cull);
        set_front12(g->tiles.front, cmd, s->ccw ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE);
    }
    vkCmdSetScissor(cmd, 0, 1, &s->scissor);
    vkCmdSetViewport(cmd, 0, 1, &s->viewport);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, s->layout, 0, 1,
                            &s->set, s->dynamic, s->offsets);
    for (uint32_t mask = s->slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        VkDeviceSize offset = s->vertices[i].offset;
        vkCmdBindVertexBuffers(cmd, i, 1, &s->vertices[i].buffer, &offset);
    }
    if (s->index.buffer) {
        vkCmdBindIndexBuffer(cmd, s->index.buffer, s->index.offset,
                             s->index_type == 57 ? VK_INDEX_TYPE_UINT16 : VK_INDEX_TYPE_UINT32);
        vkCmdDrawIndexed(cmd, s->count, s->instances, s->first, s->base, 0);
    } else {
        vkCmdDraw(cmd, s->count, s->instances, s->first, 0);
    }
    if (vkEndCommandBuffer(cmd) == VK_SUCCESS) {
        r->ready = cmd;
        r->recorded++;
    }
}

static VkCommandBuffer recorded_draw12(Gpu *g, const float *viewport, const Stream *streams,
                                       const Index *index, const VkRect2D *scissor,
                                       uint32_t first, uint32_t count, uint32_t instances) {
    struct Draw *d = g->draw;
    struct Material *m = g->material;
    Variant *v = d->active;
    if (g->rendering || !d->fixed12 || d->spirv12 || g->draw_surface || g->draw_depth12 ||
        g->colors12.count || g->indirect.args || g->tiles.discard || !scissor ||
        v->instance_slots || v->dynamic_blend || v->stencil || !(v->program & (1u << 31)) ||
        !m || !m->active || !m->bound || m->active->dynamic_count > 8)
        return VK_NULL_HANDLE;
    if (!g->direct && !(g->direct = calloc(1, sizeof(*g->direct))))
        return VK_NULL_HANDLE;
    struct Direct12 *r = g->direct;
    DrawState12 s;
    memset(&s, 0, sizeof(s));
    s.pipeline = v->pipeline;
    s.layout = m->active->pipeline;
    s.set = m->bound->set;
    s.dynamic = m->active->dynamic_count;
    memcpy(s.offsets, m->offsets12, s.dynamic * sizeof(uint32_t));
    s.pass = g->tiles.begin ? VK_NULL_HANDLE : d->pass[v->pass];
    s.format = draw_format(g);
    s.cull = d->cull;
    s.ccw = d->ccw;
    s.scissor = *scissor;
    memcpy(&s.viewport, viewport, sizeof(s.viewport));
    s.slots = v->slots;
    s.first = first;
    s.count = count;
    s.instances = instances;
    for (uint32_t mask = s.slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        Page *page = input_buffer(g, streams[i].id, i, streams[i].offset)->page;
        s.vertices[i].buffer = page->storage.buffer;
        s.vertices[i].offset = page->offset + streams[i].offset;
        page->used = g->batch;
    }
    if (index) {
        Page *page = input_buffer(g, index->id, STREAMS, index->offset)->page;
        s.index.buffer = page->storage.buffer;
        s.index.offset = page->offset + index->offset;
        s.index_type = index->format;
        s.base = index->base;
        page->used = g->batch;
    }
    VkCommandBuffer cmd = r->ready;
    r->ready = VK_NULL_HANDLE;
    if (!cmd || r->epoch != g->draw_epoch || memcmp(&s, &r->last, sizeof(s))) {
        r->last = s;
        r->epoch = g->draw_epoch;
        return VK_NULL_HANDLE;
    }
    r->submitted++;
    return cmd;
}
