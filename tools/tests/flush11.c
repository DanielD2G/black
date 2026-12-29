// Flush must leave its own fence for GetData, even as the next commands
// overwrite the same back buffer. Run with and without frame overlap.
#ifdef __APPLE__
#define VK_USE_PLATFORM_METAL_EXT
#define VK_ENABLE_BETA_EXTENSIONS
#endif
#include <vulkan/vulkan.h>
#include <assert.h>

// Exercise both branches even when Metal finishes a tiny copy before we poll.
static VkFence busy;
static unsigned waits;
static VkResult poll_fence(VkDevice device, VkFence fence) {
    return busy && busy == fence ? VK_NOT_READY : vkGetFenceStatus(device, fence);
}
static VkResult wait_fences(VkDevice device, uint32_t n, const VkFence *fences, VkBool32 all, uint64_t ns) {
    ++waits;
    return vkWaitForFences(device, n, fences, all, ns);
}
#define vkGetFenceStatus poll_fence
#define vkWaitForFences wait_fences
#include "../../native/vulkan.c"

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

enum { SIDE = 32, BYTES = SIDE * SIDE * 4 };

static int check_pixels(Gpu *g, unsigned id, unsigned green) {
    uint8_t pixels[BYTES];
    int pending = 0;
    CHECK(black_gpu_stage_read(g, id, pixels, sizeof(pixels), 1, &pending));
    assert(!pending);
    const uint8_t expected[] = {green ? 0 : 255, green ? 255 : 0, green ? 0 : 255, 255};
    for (unsigned i = 0; i < BYTES; i += 4)
        assert(!memcmp(pixels + i, expected, 4));
    return 0;
}

static int pressure(Gpu *g) {
    // Leave room for exactly one vertex buffer, including its backing chunk.
    CHECK(ensure_geometry(g));
    uint8_t before[64], after[64];
    memset(before, 1, sizeof(before));
    memset(after, 2, sizeof(after));
    g->geometry->bytes = GEOMETRY_BUDGET - sizeof(before);
    uint32_t id;
    CHECK(black_gpu_buffer_create(g, 1, sizeof(before), before, &id));
    GeometryBuffer *b = geometry_buffer(g, id);
    Page *page = b->page;
    for (int discard = 0; discard <= 1; ++discard) {
        CHECK(begin(g));
        const Stream stream = {.id = id, .stride = 4};
        Bound vb = stream_bound(g, &stream, 0, 0);
        page->read_end = sizeof(before);
        VkBufferCopy copy = {vb.offset, 0, sizeof(before)};
        vkCmdCopyBuffer(g->cmd, vb.buffer, g->readback.buffer, 1, &copy);
        g->host_write12 = 1;
        // No fence can release the version still being recorded.
        assert(black_gpu_buffer_update(g, id, 4, after, 4) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
        int pending;
        CHECK(black_gpu_flush11(g, &pending));
        CHECK(black_gpu_resume11(g, 0));
        assert(g->held12 == 1);
        if (discard)
            busy = g->prior12[0]->ready;
        else
            CHECK(vkQueueWaitIdle(g->queue));
        waits = 0;
        if (discard) {
            CHECK(black_gpu_buffer_written11(g, id, after, 1));
            int moved = 0;
            CHECK(read_mirror11(g, b, 0, sizeof(after), &moved));
            assert(!moved);
        } else {
            CHECK(black_gpu_buffer_update(g, id, 4, after, 4));
        }
        busy = VK_NULL_HANDLE;
        assert(waits == (unsigned)discard && !g->held12 && b->page == page);
        assert(!memcmp(g->readback.mapped, before, sizeof(before)));
        memcpy(before + 4, after, 4);
        assert(!memcmp(page->storage.mapped, discard ? after : before, sizeof(before)));
    }
    // Retiring the previous submission cannot release the current recording.
    const Stream stream = {.id = id, .stride = 4};
    int pending;
    CHECK(begin(g));
    stream_bound(g, &stream, 0, 0);
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    CHECK(begin(g));
    stream_bound(g, &stream, 0, 0);
    page->read_end = sizeof(after);
    assert(black_gpu_buffer_update(g, id, 0, before, 4) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!memcmp(page->storage.mapped, after, sizeof(after)));
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    // Releasing the buffer before the fence leaves a retired slice, not a
    // live page. Creation must retry the allocation after retirement.
    black_gpu_buffer_release(g, id);
    CHECK(black_gpu_buffer_create(g, 1, sizeof(before), before, &id));
    assert(!g->held12 && geometry_buffer(g, id)->page == page);
    g->geometry->bytes = page->chunk->storage.size;
    black_gpu_buffer_release(g, id);
    return 0;
}

static int material_pressure(Gpu *g) {
    struct Material *m = g->material;
    enum { CB = 65536, SIDE_PX = 1024, SIZE = SIDE_PX * SIDE_PX * 4 };
    uint8_t *data = malloc(SIZE);
    assert(data);
    int pending;
    CHECK(black_gpu_uniform(g, 2, CB));
    memset(data, 3, CB);
    CHECK(black_gpu_constants(g, 2, data, CB));
    Resource *r = &m->objects[2];
    VkBuffer original = r->uniform.buffer;
    size_t bytes = m->bytes;
    m->bytes = m->limit;
    CHECK(begin(g));
    r->referenced = g->batch;
    VkBufferCopy copy = {0, 0, BYTES};
    vkCmdCopyBuffer(g->cmd, original, g->readback.buffer, 1, &copy);
    g->host_write12 = 1;
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    memset(data, 4, CB);
    CHECK(black_gpu_constants(g, 2, data, CB));
    assert(!g->held12 && r->uniform.buffer == original && !memcmp(uniform_slice11(r), data, CB));
    for (unsigned i = 0; i < BYTES; ++i)
        assert(((uint8_t *)g->readback.mapped)[i] == 3);
    m->bytes = bytes;
    // Release after resume belongs to the submitted batch. Reclaim its
    // object before requesting driver memory, even below the byte limit.
    CHECK(begin(g));
    r->referenced = g->batch;
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    CHECK(black_gpu_material_release(g, 2));
    CHECK(black_gpu_uniform(g, 2, CB));
    assert(!g->held12 && m->objects[2].uniform.buffer == original);

    // The last slice of a full ring is also read by the next recording.
    // Retirement frees the others, never the one still being read.
    CHECK(begin(g));
    r->referenced = g->batch;
    for (unsigned i = 0; i < 8; ++i)
        CHECK(black_gpu_constants(g, 2, data, CB));
    assert(!r->available && r->uniform_offset == 7 * CB);
    original = r->uniform.buffer;
    bytes = m->bytes;
    m->bytes = m->limit;
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    CHECK(begin(g));
    r->referenced = g->batch;
    copy.srcOffset = r->uniform_offset;
    vkCmdCopyBuffer(g->cmd, original, g->readback.buffer, 1, &copy);
    g->host_write12 = 1;
    memset(data, 7, CB);
    CHECK(black_gpu_constants(g, 2, data, CB));
    assert(!g->held12 && r->uniform.buffer == original && !r->uniform_offset);
    assert(!memcmp(uniform_slice11(r), data, CB));
    CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    for (unsigned i = 0; i < BYTES; ++i)
        assert(((uint8_t *)g->readback.mapped)[i] == 4);
    m->bytes = bytes;

    CHECK(black_gpu_texture(g, 3, SIDE_PX, SIDE_PX, 28, 1, 1, 0, 0));
    const Pixels src = {.data = data, .size = SIZE, .pitch = SIDE_PX * 4};
    const StageCopy region = {.src = 3, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    memset(data, 5, SIZE);
    CHECK(black_gpu_pixels(g, 3, 0, 1, NULL, &src));
    CHECK(black_gpu_stage_copy(g, 0, &region, NULL));
    Upload *page = m->uploads;
    bytes = m->bytes;
    m->bytes = m->limit;
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    memset(data, 6, SIZE);
    CHECK(black_gpu_pixels(g, 3, 0, 1, NULL, &src));
    assert(!g->held12 && m->uploads == page && !page->next);
    CHECK(black_gpu_stage_copy(g, 1, &region, NULL));
    uint8_t pixels[BYTES];
    for (unsigned i = 0; i < 2; ++i) {
        CHECK(black_gpu_stage_read(g, i, pixels, BYTES, 1, &pending));
        for (unsigned j = 0; j < BYTES; ++j)
            assert(pixels[j] == 5 + i);
    }
    m->bytes = bytes;
    free(data);
    return 0;
}

int main(void) {
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    CHECK(offscreen_chain(g, SIDE, SIDE, 2));
    for (unsigned i = 0; i < 2; ++i)
        CHECK(black_gpu_stage_buffer(g, i, BYTES));
    const float colors[][4] = {{1, 0, 1, 1}, {0, 1, 0, 1}};
    const StageCopy copy = {.src = UINT32_MAX, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    const char *serial = getenv("BLACK_SERIAL_FRAMES11");
    int overlap = (!serial || strcmp(serial, "1") != 0) && !g->stats.time;
    uint64_t event = 0, stamp = 0, ticks[2];
    QueryClock *clock = NULL;
    if (g->tick_hz)
        CHECK(black_gpu_clock11(g, &clock));
    int pending, submitted = 0;
    for (unsigned i = 0; i < 8; ++i) {
        CHECK(black_gpu_clear(g, colors[0]));
        CHECK(black_gpu_stage_copy(g, 0, &copy, NULL));
        if (clock)
            CHECK(black_gpu_mark11(g, clock, 0, &stamp));
        CHECK(black_gpu_flush11(g, &pending));
        assert(pending);
        CHECK(black_gpu_mark11(g, NULL, 0, &event));
        CHECK(black_gpu_resume11(g, 0));
        assert(g->held12 == (unsigned)overlap && !g->pending);
        if (clock)
            assert(clock->refs == 1u + overlap);
        CHECK(black_gpu_clear(g, colors[1]));
        CHECK(black_gpu_stage_copy(g, 1, &copy, NULL));
        assert(g->batch != event);
        int poll = black_gpu_poll11(g, NULL, event, 0, &submitted, ticks);
        assert((!poll || poll == VK_NOT_READY) && !submitted && g->recording);
        CHECK(check_pixels(g, 0, 0));
        CHECK(black_gpu_poll11(g, NULL, event, 0, &submitted, ticks));
        assert(ticks[0] && !submitted && g->recording);
        if (clock) {
            CHECK(black_gpu_poll11(g, clock, stamp, 0, &submitted, ticks));
            assert(stamp == event && !submitted && clock->refs == 1);
        }
        CHECK(check_pixels(g, 1, 1));
    }
    // Consecutive flushes must not recycle the pool or fence still in use.
    uint64_t start = fence_clock();
    for (unsigned i = 0; i < 256; ++i) {
        CHECK(black_gpu_clear(g, colors[i % 2]));
        CHECK(black_gpu_stage_copy(g, i % 2, &copy, NULL));
        CHECK(black_gpu_flush11(g, &pending));
        CHECK(black_gpu_resume11(g, 0));
        assert(g->held12 == (unsigned)overlap && !g->pending);
    }
    CHECK(check_pixels(g, 1, 1));
    CHECK(check_pixels(g, 0, 0));
    printf("flush11 overlap=%d ns=%llu\n", overlap, (unsigned long long)(fence_clock() - start));
    CHECK(black_gpu_clear(g, colors[1]));
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 1));
    assert(g->flush11 == FLUSH_PRESENT);
    int connected = 0;
    CHECK(offscreen_flip11(g, NULL, &connected));
    CHECK(black_gpu_complete(g, 1));
    // A host copy must still finish synchronously, including behind a Flush.
    CHECK(black_gpu_staging(g));
    CHECK(black_gpu_clear(g, colors[0]));
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    CHECK(black_gpu_copy(g));
    CHECK(black_gpu_flush11(g, &pending));
    CHECK(black_gpu_resume11(g, 0));
    assert(idle(g) && g->readable);
    uint8_t pixels[BYTES];
    CHECK(black_gpu_readback(g, pixels, sizeof(pixels)));
    for (unsigned i = 0; i < BYTES; i += 4)
        assert(!memcmp(pixels + i, "\xff\x00\xff\xff", 4));
    if (overlap) {
        CHECK(pressure(g));
        CHECK(material_pressure(g));
    }
    black_gpu_clock_release11(clock);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}
