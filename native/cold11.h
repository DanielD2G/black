#pragma once

// Keep complete, as yet unused, sampled images in host memory when repeated
// texel blocks make this cheaper than a device allocation. The packets span
// whole blocks (including BC endpoints and selectors), never decoded colors.
// A length with the high bit set is followed by just one repeated block.
static int same_block11(const uint8_t *a, const uint8_t *b, size_t block) {
    return block == 1 ? *a == *b :
           block == 2 ? !memcmp(a, b, 2) :
           block == 4 ? !memcmp(a, b, 4) :
           block == 8 ? !memcmp(a, b, 8) : !memcmp(a, b, 16);
}

static int pack_blocks11(uint8_t **dst, uint8_t *end, const uint8_t *data, size_t size, size_t block) {
    const uint8_t *literal = data, *limit = data + size;
    while (data < limit) {
        const uint8_t *run = data;
        data += block;
        while (data < limit && same_block11(run, data, block))
            data += block;
        int repeat = (size_t)(data - run) >= 3 * block;
        if (!repeat && data < limit)
            continue;
        size_t span = (repeat ? run : data) - literal;
        if (span) {
            uint32_t count = (uint32_t)(span / block);
            if ((size_t)(end - *dst) < sizeof(count) + span)
                return 0;
            memcpy(*dst, &count, sizeof(count));
            memcpy(*dst + sizeof(count), literal, span);
            *dst += sizeof(count) + span;
        }
        if (repeat) {
            uint32_t count = 0x80000000u | (uint32_t)((data - run) / block);
            if ((size_t)(end - *dst) < sizeof(count) + block)
                return 0;
            memcpy(*dst, &count, sizeof(count));
            memcpy(*dst + sizeof(count), run, block);
            *dst += sizeof(count) + block;
        }
        literal = data;
    }
    return 1;
}

// Transfer space can run out in the middle of a packet. Keep the input
// cursor across staging pages and never read back write-combined memory.
typedef struct {
    const uint8_t *src;
    size_t length, left;
    int repeat;
} PackedRead11;

static int unpack_blocks11(PackedRead11 *p, uint8_t *dst, size_t size, size_t block) {
    if ((!block || block > 16 || (block & (block - 1))) || size % block)
        return 0;
    while (size) {
        if (!p->left) {
            uint32_t header;
            if (p->length < sizeof(header))
                return 0;
            memcpy(&header, p->src, sizeof(header));
            p->src += sizeof(header);
            p->length -= sizeof(header);
            p->repeat = header >> 31;
            p->left = (size_t)(header & 0x7fffffffu) * block;
            if (!p->left || (p->repeat ? block : p->left) > p->length)
                return 0;
        }
        size_t span = p->left < size ? p->left : size;
        p->left -= span;
        if (p->repeat) {
            uint8_t pattern[16];
            memcpy(pattern, p->src, block);
            for (size_t i = block; i < sizeof(pattern); i *= 2)
                memcpy(pattern + i, pattern, i);
            size_t i = 0;
            for (; i + sizeof(pattern) <= span; i += sizeof(pattern))
                memcpy(dst + i, pattern, sizeof(pattern));
            if (span != i)
                memcpy(dst + i, pattern, span - i);
        } else {
            memcpy(dst, p->src, span);
        }
        size_t used = p->repeat ? (p->left ? 0 : block) : span;
        p->src += used;
        p->length -= used;
        dst += span;
        size -= span;
    }
    return 1;
}

// Called only after pixels11 has checked the complete input layout. Keep
// the usual path for small working sets, partial updates and mutable views.
static int pack_texture11(Gpu *g, Resource *r, uint32_t base, uint32_t count,
                          size_t bytes, const Pixels *src) {
    ResourceKey key = r->key;
    struct Material *m = g->material;
    uint32_t first = base % key.levels;
    if ((!r->packed11 && m->bytes < (512u << 20) && r->bytes < (16u << 20) &&
         r->pending_image11 < (16u << 20)) ||
        (!first && bytes < (256u << 10)) || key.kind != SAMPLED_TEXTURE || key.depth ||
        key.storage || key.attachment || r->attachment || r->views || r->initialized || r->referenced ||
        (r->block_bytes != 4 && r->block_bytes != 8 && r->block_bytes != 16))
        return 0;
    // Each layer must save space on its first upload. Its smaller mips
    // may need a literal header even for a single block. Allow that tail
    // only after the leading levels of this layer have already qualified.
    size_t capacity = first ? bytes + count * sizeof(uint32_t) : bytes - bytes / 4;
    PackedLayer11 *p = malloc(sizeof(*p) + capacity);
    if (!p)
        return 0;
    uint8_t *cursor = p->data;
    uint32_t dim = sample_formats[key.format].block.dim;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t row = blocks(mip_size(key.width, first + i), dim) * r->block_bytes;
        size_t size = (size_t)row * blocks(mip_size(key.height, first + i), dim);
        if (src[i].pitch != row ||
            !pack_blocks11(&cursor, p->data + capacity, src[i].data, size, r->block_bytes)) {
            free(p);
            return 0;
        }
    }
    size_t length = cursor - p->data, charge = sizeof(*p) + length;
    if ((r->packed11 || r->pending_image11) && (m->bytes > m->limit || charge > m->limit - m->bytes)) {
        free(p);
        return 0;
    }
    PackedLayer11 *packed = realloc(p, charge);
    if (!packed) {
        free(p);
        return 0;
    }
    packed->base = base;
    packed->count = count;
    packed->length = length;
    packed->previous = r->packed11;
    if (!base) {
        Resource cold = {.key = key, .source = r->source, .serial = r->serial, .format = r->format,
                         .width = r->width, .height = r->height, .levels = r->levels,
                         .block_bytes = r->block_bytes};
        destroy_resource(g, r);
        *r = cold;
    }
    r->packed11 = packed;
    r->bytes += charge;
    m->bytes += charge;
    return 1;
}
