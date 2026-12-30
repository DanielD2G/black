// A heap update keeps the same descriptor sequence across runs and holes.
#define vkUpdateDescriptorSets capture_writes
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static Gpu gpu;
static Resident12 heap;
static Element12 storage[600], uniforms[600];
static unsigned which, at, writes;

void capture_writes(VkDevice device, uint32_t count, const VkWriteDescriptorSet *list,
                    uint32_t copies, const VkCopyDescriptorSet *copy) {
    (void)device;
    assert(!copies && !copy);
    writes += count;
    for (uint32_t i = 0; i < count; ++i) {
        const VkWriteDescriptorSet *w = &list[i];
        assert(w->dstSet == heap.sets[which] && w->descriptorCount);
        for (uint32_t j = 0; j < w->descriptorCount; ++j) {
            const Element12 *e;
            uint32_t item;
            do {
                assert(at < heap.queue[which].count);
                item = heap.queue[which].list[at++];
                e = &heap.classes[item >> 24].items[item & 0xffffff];
            } while (!gpu.null12 && !e->buffer.buffer);
            assert(w->dstBinding == item >> 24);
            assert(w->descriptorType == resident_classes12[w->dstBinding].type);
            assert(w->dstArrayElement + j == (item & 0xffffff));
            assert(!memcmp(&w->pBufferInfo[j], &e->buffer, sizeof(e->buffer)));
        }
    }
}

int main(void) {
    heap.copies = 2;
    heap.classes[BUFFER_CLASS12].items = storage;
    heap.classes[6].items = uniforms;
    for (unsigned i = 1; i < 600; ++i) {
        unsigned kind = i < 300 || i % 3 ? BUFFER_CLASS12 : 6;
        Element12 *e = &heap.classes[kind].items[i];
        e->buffer = (VkDescriptorBufferInfo){(VkBuffer)(uintptr_t)(i == 17 ? 0 : kind), i * 256, 16};
        CHECK(queue_resident12(&heap, kind, i));
    }
    for (which = 0; which < heap.copies; ++which) {
        heap.sets[which] = (VkDescriptorSet)(uintptr_t)(which + 1);
        gpu.null12 = which;
        at = writes = 0;
        flush_resident12(&gpu, &heap, which);
        assert(at == 599 && writes < 300 && !heap.queue[which].count);
        for (unsigned i = 1; i < 600; ++i)
            assert((storage[i].queued | uniforms[i].queued) == (which ? 0 : 2));
        free(heap.queue[which].list);
    }
    return 0;
}
