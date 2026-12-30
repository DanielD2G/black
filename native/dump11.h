#pragma once
// Writes one D3D11 frame for a study away from the device: every draw, the
// shaders of its program and the constants that they see. BLACK_DUMP11 names a
// directory. A frame is taken each time that a file called `go` appears there.
#include <sys/stat.h>
#include <unistd.h>

static struct {
    const char *folder;
    int asked, open;
    uint64_t frame, seen[1 << 14];
    FILE *draws, *constants;
} dump11;

static int dumps11(void) {
    if (!dump11.asked) {
        dump11.asked = 1;
        dump11.folder = getenv("BLACK_DUMP11");
    }
    return dump11.folder && *dump11.folder;
}

static FILE *dump_file11(const char *name, const char *mode) {
    char path[512];
    snprintf(path, sizeof(path), "%s/%s", dump11.folder, name);
    return fopen(path, mode);
}

static void dump_words11(uint32_t program, const char *kind, const void *words, size_t bytes) {
    char name[64];
    snprintf(name, sizeof(name), "%u.%s", program, kind);
    FILE *f = bytes && dumps11() ? dump_file11(name, "wb") : NULL;
    if (f) {
        fwrite(words, 1, bytes, f);
        fclose(f);
    }
}

static uint64_t dump_hash11(const uint8_t *p, size_t n) {
    uint64_t h = UINT64_C(14695981039346656037);
    for (size_t i = 0; i < n; ++i)
        h = (h ^ p[i]) * UINT64_C(1099511628211);
    return h;
}

static uint64_t dump_constants11(const uint8_t *p, uint32_t bytes) {
    uint64_t h = dump_hash11(p, bytes), *slot = &dump11.seen[h % (1 << 14)];
    if (*slot != h) {
        *slot = h;
        fwrite(&h, 8, 1, dump11.constants);
        fwrite(&bytes, 4, 1, dump11.constants);
        fwrite(p, 1, bytes, dump11.constants);
    }
    return h;
}

static void dump_draw11(const Gpu *g, const DrawOp11 *d) {
    if (!dumps11() || !g->stats.time)
        return;
    const GpuTime *t = g->stats.time;
    if (dump11.frame != t->frame + 1) {
        dump11.frame = t->frame + 1;
        if (dump11.open) {
            fclose(dump11.draws);
            fclose(dump11.constants);
            dump11.open = 0;
            FILE *done = dump_file11("done", "wb");
            if (done)
                fclose(done);
        }
        char path[512];
        snprintf(path, sizeof(path), "%s/go", dump11.folder);
        // Keep a requested dump aligned with the sampled timing report.
        int sample = !strcmp(gpu_ops_list(), "passes") ? t->timing_ops : t->frame % 16 == 0;
        if (sample && !unlink(path)) {
            dump11.draws = dump_file11("draws.txt", "w");
            dump11.constants = dump_file11("constants.bin", "wb");
            memset(dump11.seen, 0, sizeof(dump11.seen));
            dump11.open = dump11.draws && dump11.constants;
            if (!dump11.open) {
                if (dump11.draws)
                    fclose(dump11.draws);
                if (dump11.constants)
                    fclose(dump11.constants);
            }
        }
    }
    if (!dump11.open)
        return;
    const Variant *v = d->variant;
    const struct Material *m = g->material;
    FILE *f = dump11.draws;
    fprintf(f, "pass=%u draw=%u program=%u depth=%x stencil=%x ref=%x cull=%u ccw=%u bias=%d count=%u first=%u instances=%u "
            "instance=%u base=%d format=%u ib=%llx:%u role=%d masks=%x view=%g,%g,%g,%g,%g,%g scissor=%d,%d,%u,%u",
            t->count, gpu_draws_open.draws, v->program, v->depth, v->stencil, d->masks_ref, d->cull, d->ccw, v->bias, d->count,
            d->first, d->instances, d->instance, d->base, d->format, d->format ? (unsigned long long)(uintptr_t)d->indices.buffer : 0,
            d->format ? d->indices.offset : 0, v->role11, v->masks11, d->viewport[0], d->viewport[1], d->viewport[2], d->viewport[3],
            d->viewport[4], d->viewport[5], d->scissor.offset.x, d->scissor.offset.y, d->scissor.extent.width, d->scissor.extent.height);
    const Bound *b = d->vertices;
    for (uint32_t mask = v->slots; mask; mask &= mask - 1, ++b)
        fprintf(f, " v%d=%llx:%u:%u", __builtin_ctz(mask), (unsigned long long)(uintptr_t)b->buffer, b->offset, v->strides[__builtin_ctz(mask)]);
    const DescriptorLayout *l = m ? m->active : NULL;
    for (uint32_t i = 0; l && i < l->slots; ++i) {
        const Resource *r = &m->objects[m->bound->ids[i]];
        const VkDescriptorSetLayoutBinding *k = &l->bindings[i];
        fprintf(f, " b%u=%u:%x:%u", k->binding, k->descriptorType, k->stageFlags, m->bound->ids[i]);
        if (k->descriptorType == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC && r->uniform.mapped) {
            uint32_t bytes = l->vectors[i] && l->vectors[i] * 16 < r->key.width ? l->vectors[i] * 16 : r->key.width;
            fprintf(f, ":%u:%u:%llx", r->uniform_offset, bytes,
                    (unsigned long long)dump_constants11((const uint8_t *)r->uniform.mapped + r->uniform_offset, bytes));
        } else {
            fprintf(f, ":%ux%u:%d", r->width, r->height, r->format);
        }
    }
    fprintf(f, " frame=%llu\n", (unsigned long long)dump11.frame);
}
