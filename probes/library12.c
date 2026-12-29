// Delay only the optional optimization. The first command must be recorded
// with the fast link and stay valid when the worker publishes its replacement.
#include <assert.h>
#include <stdatomic.h>
#include <time.h>
#define VK_USE_PLATFORM_METAL_EXT
#define VK_ENABLE_BETA_EXTENSIONS
#include <vulkan/vulkan.h>

static atomic_int submitted;

static void pause_for_worker(unsigned attempt) {
    assert(attempt < 5000);
    nanosleep(&(struct timespec){.tv_nsec = 1000000}, NULL);
}

static VkResult create_pipeline(VkDevice device, VkPipelineCache cache, uint32_t count,
                       const VkGraphicsPipelineCreateInfo *info,
                       const VkAllocationCallbacks *allocator, VkPipeline *out) {
    if (info->flags & VK_PIPELINE_CREATE_LINK_TIME_OPTIMIZATION_BIT_EXT)
        for (unsigned i = 0; !atomic_load(&submitted); ++i)
            pause_for_worker(i);
    return vkCreateGraphicsPipelines(device, cache, count, info, allocator, out);
}

#define vkCreateGraphicsPipelines create_pipeline
#include "../native/vulkan.c"
// A host without memory to spare: the first budget is all there is.
void black_host_memory(uint64_t *total, uint64_t *available) { *total = *available = 0; }
#undef CHECK
#define CHECK(expr)                                                                                  \
    do {                                                                                             \
        int rc = (expr);                                                                             \
        if (rc) {                                                                                    \
            fprintf(stderr, "%s returned %d\n", #expr, rc);                                          \
            return 1;                                                                                \
        }                                                                                            \
    } while (0)

static Module12 load(const char *path, int stage) {
    FILE *f = fopen(path, "rb");
    assert(f && fseek(f, 0, SEEK_END) == 0);
    long bytes = ftell(f);
    assert(bytes > 0 && !(bytes & 3));
    rewind(f);
    void *data = malloc(bytes);
    assert(data && fread(data, bytes, 1, f) == 1);
    fclose(f);
    return (Module12){.words = data, .bytes = bytes, .stage = stage};
}

int main(int argc, char **argv) {
    assert(argc == 3);
    Catalog *catalog;
    uint32_t count;
    CHECK(black_catalog_open(&catalog, &count));
    Gpu *g;
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    black_catalog_release(catalog);
    CHECK(black_gpu_target(g, 64, 64));
    CHECK(black_gpu_staging(g));
    Module12 stages[] = {load(argv[1], 1), load(argv[2], 0)};
    Graphics12 state = {.formats = {28}, .count = 1, .samples = 1, .topology = 3, .writes = {15}};
    Pipeline12 *p;
    CHECK(black_pipeline12(g, stages, 2, NULL, 0, &state, NULL, 0, (uint8_t[32]){2}, &p));
    Stream streams[STREAMS] = {0};
    for (unsigned frame = 0; frame < 6; ++frame) {
        if (frame == 3)
            atomic_store(&submitted, 0);
        // From the second corner on, a strip of five covers the target and a list nothing of it.
        const int strip = frame < 3 && g->tiles.topology;
        if (frame < 3) {
            CHECK(black_bind_spirv12(g, p, NULL, NULL, NULL, 0, streams, NULL, NULL, NULL, 1, 0, UINT32_MAX, 0));
            CHECK(black_gpu_topology12(g, strip ? VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP :
                                                  VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST, strip));
        } else {
            Raster raster = {.program = 2, .write_mask = 15};
            CHECK(black_gpu_pipeline12(g, stages[0].words, stages[0].bytes, stages[1].words, stages[1].bytes,
                                       NULL, 0, streams, raster, NULL, NULL, 0, NULL, 0, NULL, NULL));
        }
        Variant *v = g->draw->active;
        Link12 *link = v->link;
        assert(!!link == (g->graphics_library12 && g->compiler12->count));
        if (link) {
            VkPipeline expected = frame % 3 ? atomic_load(&link->optimized) : link->fast;
            assert(v->pipeline && v->pipeline == expected);
        }
        CHECK(black_gpu_draw_instanced(g, (float[]){0, 0, 64, 64, 0, 1}, streams, strip, strip ? 5 : 3, NULL,
                                        (uint32_t[STREAMS]){0}, NULL, 1, 0, 0, NULL));
        CHECK(black_gpu_copy(g));
        CHECK(black_gpu_submit(g));
        atomic_store(&submitted, 1);
        if (link)
            for (unsigned i = 0; !atomic_load(&link->optimized); ++i)
                pause_for_worker(i);
        uint32_t pixels[64 * 64];
        CHECK(black_gpu_read(g, pixels, sizeof(pixels)));
        for (unsigned i = 0; i < 64 * 64; ++i)
            assert(pixels[i] == 0xffff00ff);
    }
    printf("library12 fast=%d frames=6 pixels=24576\n", !!g->draw->active->link);
    black_gpu_destroy(g);
    free((void *)stages[0].words);
    free((void *)stages[1].words);
}
