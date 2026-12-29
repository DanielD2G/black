#pragma once

// The scratch buffer is reused in queue order. A single descriptor covers
// both the count and packed records, including on devices without draw count.
typedef struct Indirect12 {
    VkDescriptorSetLayout set_layout;
    VkPipelineLayout layout;
    VkPipeline pipeline;
    VkDescriptorPool pool;
    VkDescriptorSet set;
    Heap12 *scratch;
} Indirect12;

static void free_indirect12(Gpu *g) {
    Indirect12 *p = g->indirect12;
    if (p) {
        vkDestroyPipeline(g->device, p->pipeline, NULL);
        vkDestroyDescriptorPool(g->device, p->pool, NULL);
        vkDestroyPipelineLayout(g->device, p->layout, NULL);
        vkDestroyDescriptorSetLayout(g->device, p->set_layout, NULL);
        free(p);
        g->indirect12 = NULL;
    }
}

typedef struct {
    uint32_t rows, words, bound, first, stride_words;
} IndirectLimits12;

static int init_indirect12(Gpu *g, Indirect12 *p) {
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1,
                                             VK_SHADER_STAGE_COMPUTE_BIT, NULL};
    VkDescriptorSetLayoutCreateInfo set = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = 1, .pBindings = &binding};
    CHECK(vkCreateDescriptorSetLayout(g->device, &set, NULL, &p->set_layout));
    VkPushConstantRange range = {VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof(IndirectLimits12)};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = 1, .pSetLayouts = &p->set_layout,
        .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
    CHECK(vkCreatePipelineLayout(g->device, &layout, NULL, &p->layout));
    static const uint32_t words[] =
#include "indirect12_spv.h"
    ;
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
        .codeSize = sizeof(words), .pCode = words};
    VkShaderModule shader;
    CHECK(vkCreateShaderModule(g->device, &module, NULL, &shader));
    VkComputePipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                  .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = shader, .pName = "main"},
        .layout = p->layout};
    int rc = vkCreateComputePipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, &p->pipeline);
    vkDestroyShaderModule(g->device, shader, NULL);
    if (rc)
        return rc;
    VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
    VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
        .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size};
    CHECK(vkCreateDescriptorPool(g->device, &pool, NULL, &p->pool));
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = p->pool, .descriptorSetCount = 1, .pSetLayouts = &p->set_layout};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, &p->set));
    CHECK(black_heap_create12(g, DEFAULT12, 21 * 65536, 0, &p->scratch));
    VkDescriptorBufferInfo buffer = {p->scratch->storage.buffer, 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
        .dstSet = p->set, .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
        .pBufferInfo = &buffer};
    vkUpdateDescriptorSets(g->device, 1, &write, 0, NULL);
    return VK_SUCCESS;
}

// Whether every draw with these instance rates is a single Vulkan draw, whose
// base instance is the start instance of the guest.
int black_gpu_instance_base12(const Gpu *g, const Attribute *attributes, uint32_t count) {
    if (!g || !g->draw_parameters12 || !g->first_instance12)
        return 0;
    for (uint32_t i = 0; i < count; ++i)
        if (!native_rate(g, attributes[i].rate) || (attributes[i].rate > 1 && !g->divisor_start12))
            return 0;
    return 1;
}

// D3D per-instance streams with emulated divisors need per-row re-binding.
// With no instance streams we can zero firstInstance to preserve SV_InstanceID.
int black_indirect_layout12(Gpu *g, const Attribute *attributes, uint32_t count, int instance_id) {
    if (!g || !g->device || !(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT))
        return 0;
    int instanced = 0;
    for (uint32_t i = 0; i < count; ++i) {
        if (!native_rate(g, attributes[i].rate) || (attributes[i].rate > 1 && !g->divisor_start12))
            return 0;
        instanced |= attributes[i].rate != 0;
    }
    if (!g->first_instance12 || instance_id)
        return instanced ? 0 : 1;
    return 2;
}

typedef struct {
    Heap12 *heap;
    uint64_t offset;
    const void *upload;
} IndirectView12;

static int indirect_view12(IndirectView12 view, uint64_t bytes) {
    Heap12 *h = view.heap;
    if (!h || h->retired || h->kind == READBACK12 || view.offset % 4 ||
        view.offset > h->storage.size || bytes > h->storage.size - view.offset ||
        (h->kind == UPLOAD12) != !!view.upload)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (view.upload && view.upload != (uint8_t *)h->storage.mapped + view.offset)
        memcpy((uint8_t *)h->storage.mapped + view.offset, view.upload, bytes);
    return VK_SUCCESS;
}

static int ensure_indirect12(Gpu *g) {
    if (!g->indirect12) {
        g->indirect12 = calloc(1, sizeof(Indirect12));
        if (!g->indirect12)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        int rc = init_indirect12(g, g->indirect12);
        if (rc) {
            free_indirect12(g);
            return rc;
        }
    }
    return VK_SUCCESS;
}

static void dispatch_scratch12(Gpu *g, IndirectLimits12 params) {
    Indirect12 *p = g->indirect12;
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, p->pipeline);
    forget_sets12(g);
    vkCmdBindDescriptorSets(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, p->layout, 0, 1, &p->set, 0, NULL);
    vkCmdPushConstants(g->cmd, p->layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof(params), &params);
    vkCmdDispatch(g->cmd, (params.rows + 63) / 64, 1, 1);
    if (g->compute11)
        g->compute11->bound = VK_NULL_HANDLE;
}

static int mask_indirect12(Gpu *g, IndirectView12 args, IndirectView12 count,
                           uint32_t rows, uint32_t stride, uint32_t bytes, uint32_t bound, uint32_t first) {
    CHECK(ensure_indirect12(g));
    Indirect12 *p = g->indirect12;
    VkBuffer dst = p->scratch->storage.buffer;
    access12(g, p->scratch, VK_ACCESS_TRANSFER_WRITE_BIT);
    access12(g, args.heap, VK_ACCESS_TRANSFER_READ_BIT);
    if (count.heap) {
        access12(g, count.heap, VK_ACCESS_TRANSFER_READ_BIT);
        VkBufferCopy copy = {count.offset, 0, 4};
        vkCmdCopyBuffer(g->cmd, count.heap->storage.buffer, dst, 1, &copy);
    } else {
        vkCmdFillBuffer(g->cmd, dst, 0, 4, rows);
    }
    // Preserve modest padding so the driver sees one transfer. The final
    // command ends at its last field, even when the source ends there too.
    uint64_t span = (uint64_t)(rows - 1) * stride + bytes;
    uint32_t step = bytes;
    if (span <= p->scratch->storage.size - 4 && span <= 4ull * rows * bytes) {
        if (rows > 1)
            step = stride;
        VkBufferCopy copy = {args.offset, 4, span};
        vkCmdCopyBuffer(g->cmd, args.heap->storage.buffer, dst, 1, &copy);
    } else {
        VkBufferCopy copies[128];
        for (uint32_t i = 0; i < rows; ) {
            uint32_t n = rows - i < 128 ? rows - i : 128;
            for (uint32_t j = 0; j < n; ++j, ++i)
                copies[j] = (VkBufferCopy){args.offset + (uint64_t)i * stride, 4 + i * bytes, bytes};
            vkCmdCopyBuffer(g->cmd, args.heap->storage.buffer, dst, n, copies);
        }
    }
    // Retained fields can pass through untouched by the shader. Make their
    // transfer writes visible to indirect reads as well as to the mask pass.
    access12(g, p->scratch, UAV_ACCESS12 | VK_ACCESS_INDIRECT_COMMAND_READ_BIT);
    dispatch_scratch12(g, (IndirectLimits12){rows, bytes / 4, bound, first, step / 4});
    access12(g, p->scratch, VK_ACCESS_INDIRECT_COMMAND_READ_BIT);
    g->indirect = (IndirectCommands12){.args = dst, .offset = 4, .rows = rows, .stride = step};
    return VK_SUCCESS;
}

int black_indirect_prepare12(Gpu *g, IndirectView12 args, IndirectView12 count,
                             uint32_t rows, uint32_t stride, uint32_t bytes, uint32_t bound, uint32_t layout) {
    if (!g || !rows || rows > 65536 || stride % 4 || stride < bytes ||
        (bytes != 12 && bytes != 16 && bytes != 20) || !layout || g->indirect.args)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(indirect_view12(args, (uint64_t)(rows - 1) * stride + bytes));
    if (count.heap)
        CHECK(indirect_view12(count, 4));
    CHECK(begin(g));
    // Vulkan has no dispatch-count command. The compute pass also handles
    // count on single-draw devices, and rebases unused instance offsets.
    if ((bytes == 12 && (count.heap || !free_order12())) || (bytes != 12 && layout == 1) ||
        (count.heap && (!g->draw_count12 || rows > g->adapter->limits.maxDrawIndirectCount))) {
        end_draw(g);
        return mask_indirect12(g, args, count, rows, stride, bytes, bound, layout == 2);
    }
    // The render pass goes on unless the arguments still need a barrier.
    shader_access12(g, args.heap, VK_ACCESS_INDIRECT_COMMAND_READ_BIT);
    if (count.heap)
        shader_access12(g, count.heap, VK_ACCESS_INDIRECT_COMMAND_READ_BIT);
    g->indirect = (IndirectCommands12){args.heap->storage.buffer,
        count.heap ? count.heap->storage.buffer : VK_NULL_HANDLE, args.offset, count.offset, rows, stride};
    return VK_SUCCESS;
}

void black_indirect_finish12(Gpu *g) {
    g->indirect = (IndirectCommands12){0};
}

static int indirect_geometry12(Gpu *g, const Variant *v, const Stream *streams, const Index *index,
                               const uint32_t *limits) {
    if (!g->geometry || !streams || !limits || v->manual_slots)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->geometry->short12 = 0;
    for (uint32_t mask = v->slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        const Stream *s = &streams[i];
        if (!s->id) {
            CHECK(empty_stream(g));
            continue;
        }
        GeometryBuffer *b = input_buffer(g, s->id, i, s->offset);
        const uint32_t stride = v->loose ? s->stride : v->strides[i];
        if (!b || !b->initialized || !(b->bind & 1) || s->stride != stride ||
            limits[i] > held_bytes(b) || s->offset >= limits[i])
            return refused_view12(g, b, i, s, stride, v->widths[i], 0, limits[i]);
        // Only the GPU knows which elements it reads. This view has none.
        if (v->widths[i] > limits[i] - s->offset && exact_views12(g)) {
            short_view12(g, s, i, v->widths[i], limits[i], held_bytes(b));
            g->geometry->short12 |= 1u << i;
        } else if (v->widths[i] > limits[i] - s->offset && !g->robust_access) {
            return refused_view12(g, b, i, s, stride, v->widths[i], 0, limits[i]);
        }
        if (s->id != UINT32_MAX && b->page->read_end < limits[i])
            b->page->read_end = limits[i];
    }
    if (index) {
        GeometryBuffer *b = input_buffer(g, index->id, STREAMS, index->offset);
        uint32_t width = index->format == 57 ? 2 : index->format == 42 ? 4 : 0;
        if (!b || !b->initialized || !(b->bind & 2) || !width || index->offset % width ||
            index->offset >= held_bytes(b))
            return INDEX_RANGE_ERROR;
        if (index->id != UINT32_MAX)
            b->page->read_end = b->size;
    }
    return VK_SUCCESS;
}

static void issue_indirect12(Gpu *g, int indexed) {
    const IndirectCommands12 *a = &g->indirect;
    if (a->counter) {
        draw_counted12(indexed ? g->indexed_count12 : g->draw_count12, g->cmd, a->args, a->offset, a->counter,
                       a->count_offset, a->rows, a->stride);
        return;
    }
    uint32_t limit = g->multi_draw12 ? g->adapter->limits.maxDrawIndirectCount : 1;
    for (uint32_t i = 0; i < a->rows; ) {
        uint32_t n = a->rows - i < limit ? a->rows - i : limit;
        VkDeviceSize offset = a->offset + (uint64_t)i * a->stride;
        if (indexed)
            vkCmdDrawIndexedIndirect(g->cmd, a->args, offset, n, a->stride);
        else
            vkCmdDrawIndirect(g->cmd, a->args, offset, n, a->stride);
        i += n;
    }
}
