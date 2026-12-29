// A resident heap names an attachment that the vertex shader never reads.
#include "../../native/vulkan.c"

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

enum Test { WRITE_DEPTH, READ_STENCIL, READ_BOTH, CHANGE_COLOR };

static int draws(Gpu *g, unsigned layers, enum Test test) {
    const int stencil = test == READ_STENCIL;
    Surface12 *image;
    CHECK(create_image12(g, 3, 32, 32, layers, 1, 19, 2, 1, &image));
    Surface12 *color = NULL;
    if (test == CHANGE_COLOR)
        CHECK(black_surface_create12(g, 32, 32, 28, 1, &color));
    uint32_t format = stencil ? 22 : 21;
    Bound12 view = {.surface = image, .format = format,
                    .sampler = {format, layers == 1 ? 4 : 5, 0, 1, 0, layers, VK_IMAGE_USAGE_SAMPLED_BIT}};
    VkDescriptorImageInfo info = {0};
    Resident12 *heaps[2];
    uint32_t element;
    CHECK(black_resident_open12(g, 0, 64, &heaps[0]));
    CHECK(black_resident_open12(g, 1, 1, &heaps[1]));
    CHECK(black_resident_write12(g, heaps[0], IMAGE_CLASS12, 1, &view, NULL, &element));
    const Slot12 slot = {.stage = 1, .count = UINT32_MAX, .heap = 4, .type = VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE};
    Pipeline12 *p[2];
    for (int i = 0; i < 2; ++i) {
        Module12 vertex = {.words = upscale_vertex, .bytes = sizeof(upscale_vertex), .stage = 1};
        const uint32_t replace = (7 << 9) | (2 << 6);
        Graphics12 graphics = {.depth_format = 20, .samples = 1, .topology = 3, .depth = 16 | 7,
                               .stencil = i ? replace | replace << 12 : 0};
        // Alternate a heap that can sample depth with a plain depth test.
        // Stencil compares on both faces but all operations keep its value.
        if (test == READ_BOTH || test == CHANGE_COLOR) {
            graphics.depth = 7;
            graphics.stencil = i ? (7 << 9) | (7 << 21) : 0;
        }
        if (color && i) {
            graphics.count = 1;
            graphics.formats[0] = 28;
        }
        const int sampled = test == WRITE_DEPTH || stencil || i == 0;
        CHECK(black_pipeline12(g, &vertex, 1, &slot, sampled, &graphics, NULL, 0, (uint8_t[32]){test, i}, &p[i]));
    }
    Stream streams[STREAMS] = {0};
    VkRect2D area = {.extent = {32, 32}};
    g->stats.frame = (FrameStats){0};
    for (unsigned layer = 0; layer < layers; ++layer) {
        Surface12 *depth = image;
        if (layers > 1)
            CHECK(black_image_window12(g, image, 0, layer, &depth));
        CHECK(black_surface_clear_depth_stencil12(g, depth, 3, 1, 0));
        for (unsigned i = 0; i < (color ? 2 : 8); ++i) {
            Pipeline12 *pipeline = p[stencil ? 0 : i % 2];
            Surface12 *target = i ? color : NULL;
            CHECK(black_bind_spirv12(g, pipeline, heaps, NULL, NULL, 0, streams, target, depth, NULL, 1, 0, UINT32_MAX, 0));
            if (test == READ_BOTH || color) {
                VkImageLayout wanted = target ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL
                                              : VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
                if (depth->target.layout != wanted)
                    return 4;
                if (g->tiles.begin && g->tiles.depth_kept != (!target && g->tiles.keep_depth))
                    return 5;
            }
            if (stencil) {
                if (depth->target.layout != VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_STENCIL_READ_ONLY_OPTIMAL)
                    return 2;
                if (layers == 1) {
                    CHECK(image_descriptor12(g, &view, 0, &info));
                    if (!g->rendering || info.imageLayout != depth->target.layout)
                        return 3;
                }
            }
            CHECK(black_gpu_topology12(g, 3, 0));
            CHECK(black_gpu_draw_instanced(g, (float[6]){0, 0, 32, 32, 0, 1}, streams, 0, 3, NULL,
                                           (uint32_t[STREAMS]){0}, &area, 1, 0, 0xffffff, (uint32_t[4]){0}));
        }
        end_draw(g);
    }
    FrameStats f = g->stats.frame;
    printf("layers=%u test=%d passes=%u loads=%u clears=%u\n", layers, test, f.passes, f.ops.loads, f.ops.clears);
    CHECK(black_gpu_submit12(g, 0));
    CHECK(black_gpu_complete(g, 1));
    CHECK(black_resident_close12(g, heaps[0]));
    CHECK(black_resident_close12(g, heaps[1]));
    if (color)
        return f.passes != 2 * layers;
    // A window clear uses a transfer and the pass loads that slice.
    unsigned loads = layers > 1 || test != WRITE_DEPTH ? layers : 0;
    return f.passes != layers || f.ops.loads != loads || f.ops.clears != layers - loads;
}

int main(void) {
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    CHECK(offscreen_chain(g, 32, 32, 3));
    int rc = 0;
    for (enum Test test = WRITE_DEPTH; test <= CHANGE_COLOR; ++test) {
        rc |= draws(g, 1, test);
        rc |= draws(g, 4, test);
    }
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return rc;
}
