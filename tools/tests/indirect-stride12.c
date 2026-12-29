// Check the commands consumed by Vulkan, including masks, padding and the
// last row at the exact end of the source buffer. No indirect draw is issued.
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static int exercise(Gpu *g, Heap12 *src, Heap12 *read, uint32_t rows, uint32_t stride,
                    uint32_t bytes, uint32_t expected_stride) {
    uint64_t span = (uint64_t)(rows - 1) * stride + bytes;
    assert(span <= src->storage.size);
    uint64_t offset = src->storage.size - span;
    const uint32_t counter = rows > 1 ? rows - 1 : rows;
    Heap12 *local;
    CHECK(black_heap_create12(g, DEFAULT12, 65536, 0, &local));
    CHECK(black_heap_immediate12(g, local, 0, &counter, sizeof(counter), 0));
    uint8_t *data = (uint8_t *)src->storage.mapped + offset;
    memset(data, 0xcd, span);
    for (uint32_t i = 0; i < rows; ++i) {
        uint32_t command[] = {i == 5 ? UINT32_MAX : 1 + i % 1024, 2, 3, 4, 5};
        memcpy(data + i * stride, command, bytes);
    }
    IndirectView12 args = {src, offset, data}, count = {.heap = local};
    int runs = rows == 4096 || rows == 1024 ? 12 : 1;
    uint64_t start = 0;
    for (int i = 0; i < runs; ++i) {
        if (i == 1)
            start = fence_clock();
        CHECK(black_indirect_prepare12(g, args, count, rows, stride, bytes, 1 << 24, 1));
        Heap12 *scratch = g->indirect12->scratch;
        assert(g->indirect.args == scratch->storage.buffer && g->indirect.rows == rows);
        assert(g->indirect.stride == expected_stride && g->indirect.offset == 4);
        if (!i) {
            access12(g, scratch, VK_ACCESS_TRANSFER_READ_BIT);
            access12(g, read, VK_ACCESS_TRANSFER_WRITE_BIT);
            VkBufferCopy copy = {4, 0, (uint64_t)(rows - 1) * expected_stride + bytes};
            vkCmdCopyBuffer(g->cmd, scratch->storage.buffer, read->storage.buffer, 1, &copy);
        }
        black_indirect_finish12(g);
        CHECK(black_gpu_submit12(g, 0));
        CHECK(black_gpu_complete(g, 1));
    }
    if (start)
        printf("mask rows=%u stride=%u step=%u ns=%llu\n", rows, stride, expected_stride,
               (unsigned long long)((fence_clock() - start) / (runs - 1)));
    const uint8_t *out = read->storage.mapped;
    for (uint32_t i = 0; i < rows; ++i) {
        uint32_t want[5] = {0};
        if (i < counter && i != 5) {
            memcpy(want, data + i * stride, bytes);
            if (bytes != 12)
                want[bytes / 4 - 1] = 0;
        }
        assert(!memcmp(out + i * expected_stride, want, bytes));
    }
    black_heap_release12(g, local);
    return 0;
}

static int binary_words(Gpu *g, Heap12 *read) {
    const uint64_t values[] = {UINT64_MAX, 0, 7, UINT64_C(1) << 32, UINT64_MAX};
    const uint64_t want[] = {UINT64_MAX, 0, 1, 1, UINT64_MAX};
    CHECK(ensure_indirect12(g));
    CHECK(begin(g));
    Heap12 *scratch = g->indirect12->scratch;
    access12(g, scratch, VK_ACCESS_TRANSFER_WRITE_BIT);
    vkCmdUpdateBuffer(g->cmd, scratch->storage.buffer, 0, sizeof(values), values);
    access12(g, scratch, UAV_ACCESS12);
    dispatch_scratch12(g, (IndirectLimits12){.rows = 3, .words = 2, .stride_words = 2});
    access12(g, scratch, VK_ACCESS_TRANSFER_READ_BIT);
    access12(g, read, VK_ACCESS_TRANSFER_WRITE_BIT);
    VkBufferCopy copy = {0, 0, sizeof(values)};
    vkCmdCopyBuffer(g->cmd, scratch->storage.buffer, read->storage.buffer, 1, &copy);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    assert(!memcmp(read->storage.mapped, want, sizeof(want)));
    return 0;
}

static int binary(Gpu *g, Heap12 *read) {
    Query12 *q;
    CHECK(black_query_pool12(g, 0, 2, &q));
    for (unsigned i = 0; i < 2; ++i) {
        CHECK(black_query_begin12(g, q, i, 0));
        CHECK(black_query_end12(g, q, i));
    }
    uint64_t *out = read->storage.mapped;
    memset(out, 0xff, 32);
    CHECK(black_query_resolve12(g, q, 0, 2, 1, read, 8));
    black_query_release12(g, q);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    assert(out[0] == UINT64_MAX && !out[1] && !out[2] && out[3] == UINT64_MAX);
    return 0;
}

static int fragmented(Gpu *g, Heap12 *src, Heap12 *read) {
    // Cross two workgroup boundaries and keep both edge runs unwritten.
    enum { N = 137 };
    const unsigned slots[] = {2, 4, 5, 65, 66, 130, 132};
    Query12 *q;
    CHECK(black_query_pool12(g, 0, N, &q));
    for (unsigned i = 0; i < sizeof(slots) / sizeof(*slots); ++i) {
        CHECK(black_query_begin12(g, q, slots[i], 0));
        CHECK(black_query_end12(g, q, slots[i]));
    }
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    uint64_t *out = read->storage.mapped;
    memset(out, 0xff, (N + 2) * 8);
    CHECK(black_query_resolve12(g, q, 6, 5, 1, read, 8));
    assert(!g->indirect12);
    // Refuse scratch allocation. The CPU must still resolve the written runs.
    VkDeviceSize limit = g->adapter->max_allocation_size;
    g->adapter->max_allocation_size = 65536;
    CHECK(black_query_resolve12(g, q, 1, 6, 1, read, 48));
    g->adapter->max_allocation_size = limit;
    assert(!g->indirect12);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    for (unsigned i = 1; i <= 11; ++i)
        assert(!out[i]);
    assert(out[0] == UINT64_MAX && out[12] == UINT64_MAX);

    // The pending indirect command owns scratch. Resolving must leave it intact.
    const uint32_t args[] = {3, 2, 1, 0};
    memcpy(src->storage.mapped, args, sizeof(args));
    IndirectView12 view = {src, 0, src->storage.mapped};
    CHECK(black_indirect_prepare12(g, view, (IndirectView12){0}, 1, 16, 16, 1024, 1));
    Heap12 *scratch = g->indirect12->scratch;
    assert(g->indirect.args == scratch->storage.buffer);
    CHECK(black_query_resolve12(g, q, 2, 4, 1, read, 96));
    access12(g, scratch, VK_ACCESS_TRANSFER_READ_BIT);
    access12(g, read, VK_ACCESS_TRANSFER_WRITE_BIT);
    VkBufferCopy copy = {4, 128, sizeof(args)};
    vkCmdCopyBuffer(g->cmd, scratch->storage.buffer, read->storage.buffer, 1, &copy);
    black_indirect_finish12(g);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    assert(!memcmp(out + 16, args, sizeof(args)));
    for (unsigned i = 12; i < 16; ++i)
        assert(!out[i]);

    // Leave stale nonzero counts in the previous batch and overwrite the
    // same destination again before the second submission completes.
    memset(out, 0xff, (N + 2) * 8);
    CHECK(begin(g));
    access12(g, scratch, VK_ACCESS_TRANSFER_WRITE_BIT);
    vkCmdFillBuffer(g->cmd, scratch->storage.buffer, 0, VK_WHOLE_SIZE, UINT32_MAX);
    CHECK(black_gpu_submit12(g, 0));
    int deferred = black_gpu_defer12(g);
    assert(deferred);
    CHECK(black_query_resolve12(g, q, 0, N, 1, read, 8));
    CHECK(black_query_resolve12(g, q, 2, 4, 1, read, 24));
    black_query_release12(g, q);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    assert(out[0] == UINT64_MAX && out[N + 1] == UINT64_MAX);
    for (unsigned i = 1; i <= N; ++i)
        assert(!out[i]);
    return 0;
}

int main(void) {
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    CHECK(black_gpu_target(g, 8, 8));
    Heap12 *src, *read;
    CHECK(black_heap_create12(g, UPLOAD12, 2 << 20, 0, &src));
    CHECK(black_heap_create12(g, READBACK12, 2 << 20, 0, &read));
    CHECK(fragmented(g, src, read));
    CHECK(exercise(g, src, read, 1024, 16, 12, 16));
    CHECK(exercise(g, src, read, 4096, 16, 12, 16));
    CHECK(exercise(g, src, read, 65, 32, 20, 32));
    CHECK(binary(g, read));
    CHECK(binary_words(g, read));
    CHECK(exercise(g, src, read, 129, 32, 16, 32));
    CHECK(exercise(g, src, read, 1, 64, 16, 16));
    CHECK(exercise(g, src, read, 65, 12, 12, 12));
    CHECK(exercise(g, src, read, 129, 128, 12, 12));
    // 4 bytes of counter + 57,343 strides + 20 final bytes exactly fill scratch.
    CHECK(exercise(g, src, read, 57344, 24, 20, 24));
    CHECK(exercise(g, src, read, 65536, 24, 20, 20));
    black_heap_release12(g, src);
    black_heap_release12(g, read);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}
