#pragma once
// BLACK_IMAGE_DUMP_DIR=DIR: writing the first eight digits of a compute PSO's
// digest to DIR/go copies every render target and storage image as they stand
// before that PSO's next dispatch, "last" as they stand at the end of the
// batch. DIR/NAME.txt lists what DIR/NAME.bin holds. For diagnostics only.
typedef struct Capture12 {
    char dir[384], name[12];
    Heap12 *heap;
    uint64_t bytes;
    unsigned submits;
    FILE *list;
} Capture12;

static const char *capture_dir12(void) {
    static int known;
    static const char *dir;
    if (!known) {
        dir = getenv("BLACK_IMAGE_DUMP_DIR");
        known = 1;
    }
    return dir && *dir ? dir : NULL;
}

static uint64_t captured_bytes12(const Surface12 *s, TexelBlock *block, int *depth) {
    const VkImageUsageFlags made = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_STORAGE_BIT |
                                   VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
    *depth = depth_image12(s);
    *block = *depth ? (TexelBlock){depth_bytes12(s, 0), 1} : surface_block12(s->format12);
    if (!(s->usage & made) || !(s->usage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT) || s->bc || s->inactive || s->hidden ||
        s->samples != VK_SAMPLE_COUNT_1_BIT || block->dim != 1 || !block->bytes || !s->target.image ||
        s->extent.width < 4 || s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
        return 0;
    return ((uint64_t)s->extent.width * s->extent.height * s->extent.depth * block->bytes + 255) & ~UINT64_C(255);
}

static int capture_images12(Gpu *g, const char *name) {
    static Capture12 c;
    const char *dir = capture_dir12();
    TexelBlock block;
    int depth;
    if (c.heap) {
        // The batch that made the copies has long finished.
        if (strcmp(name, "last") || ++c.submits < 12)
            return VK_SUCCESS;
        char path[420];
        snprintf(path, sizeof(path), "%s/%s.bin", dir, c.name);
        FILE *f = fopen(path, "wb");
        if (f) {
            fwrite(c.heap->storage.mapped, 1, c.bytes, f);
            fclose(f);
        }
        fclose(c.list);
        black_heap_release12(g, c.heap);
        fprintf(stderr, "compat captured images before=%s bytes=%llu\n", c.name, (unsigned long long)c.bytes);
        memset(&c, 0, sizeof(c));
        return VK_SUCCESS;
    }
    char path[420], want[12] = {0};
    snprintf(path, sizeof(path), "%s/go", dir);
    FILE *go = fopen(path, "rb");
    if (!go)
        return VK_SUCCESS;
    size_t n = fread(want, 1, 8, go);
    fclose(go);
    while (n && want[n - 1] <= ' ')
        want[--n] = 0;
    if (strcmp(want, name))
        return VK_SUCCESS;
    unlink(path);
    uint64_t total = 0;
    for (Surface12 *s = g->surfaces12; s; s = s->next)
        total += captured_bytes12(s, &block, &depth);
    if (!total)
        return VK_SUCCESS;
    if (total > (384u << 20))
        total = 384u << 20;
    CHECK(black_heap_create12(g, READBACK12, (total + 65535) & ~UINT64_C(65535), 0, &c.heap));
    snprintf(c.name, sizeof(c.name), "%s", name);
    snprintf(path, sizeof(path), "%s/%s.txt", dir, name);
    c.list = fopen(path, "wb");
    if (!c.list) {
        black_heap_release12(g, c.heap);
        c.heap = NULL;
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    end_draw(g);
    // Render targets come first in case the rest does not fit.
    for (unsigned pass = 0; pass < 2; ++pass)
    for (Surface12 *s = g->surfaces12; s; s = s->next) {
        uint64_t bytes = captured_bytes12(s, &block, &depth);
        const int target = !!(s->usage & (VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                                          VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT));
        if (!bytes || c.bytes + bytes > total || target == (int)pass)
            continue;
        CHECK(prepare_transfer12(g, s, 0, 0, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
        VkBufferImageCopy copy = {.bufferOffset = c.bytes,
            .imageSubresource = {depth ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT, 0, s->target.slice, 1},
            .imageExtent = s->extent};
        access12(g, c.heap, VK_ACCESS_TRANSFER_WRITE_BIT);
        vkCmdCopyImageToBuffer(g->cmd, s->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                               c.heap->storage.buffer, 1, &copy);
        s->batch = g->batch;
        fprintf(c.list, "%llu %u %d %u %u %u %u %u %u %p\n", (unsigned long long)c.bytes, s->format12, depth, block.bytes,
                s->extent.width, s->extent.height, s->extent.depth, s->layers, s->target.levels, (void *)s->target.image);
        c.bytes += bytes;
    }
    return VK_SUCCESS;
}
