#pragma once

enum { STREAMS = 16 };

typedef struct {
    VkBuffer buffer;
    uint32_t offset;
} Bound;

// Only changed slots, never a hole or a view with an explicit byte limit.
// A recorder keeps strides plus one, so zero can stand for an unknown stride.
static void bind_streams12(VkCommandBuffer cmd, PFN_vkCmdBindVertexBuffers2EXT bind,
                           uint32_t changed, const Bound *slots, const uint32_t *strides) {
    _Static_assert(STREAMS < 32, "a run of set bits ends before bit 32");
    while (changed) {
        const unsigned first = __builtin_ctz(changed);
        const unsigned count = __builtin_ctz(~(changed >> first));
        changed &= ~(((1u << count) - 1) << first);
        VkBuffer local[STREAMS], *buffers = local;
        VkDeviceSize data[2 * STREAMS], *offsets = data;
        VkCommandBuffer raw = cmd;
        Driver12 *d = dictated12(&raw);
        if (d && bind) {
            Steps12 *s = dictate12(d, raw, play_steps12, sizeof(*s) + count * (sizeof(*buffers) + 2 * sizeof(*offsets)));
            *s = (Steps12){bind, first, count};
            buffers = (void *)(s + 1);
            offsets = (void *)(buffers + count);
        } else if (d) {
            Slots12 *s = dictate12(d, raw, play_BindVertexBuffers, sizeof(*s) + count * (sizeof(*buffers) + sizeof(*offsets)));
            *s = (Slots12){first, count};
            buffers = (void *)(s + 1);
            offsets = (void *)(buffers + count);
        }
        for (unsigned j = 0; j < count; ++j) {
            const Bound b = slots[first + j];
            buffers[j] = b.buffer;
            offsets[j] = b.buffer ? b.offset : 0;
            if (bind)
                offsets[count + j] = strides[first + j] - 1;
        }
        if (!d) {
            if (bind)
                bind(raw, first, count, buffers, offsets, NULL, offsets + count);
            else
                vkCmdBindVertexBuffers(raw, first, count, buffers, offsets);
        }
    }
}
