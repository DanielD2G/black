#pragma once

// Keep complete, as yet unused, sampled images in host memory when repeated
// texel blocks make this cheaper than a device allocation. The packets span
// whole blocks (including BC endpoints and selectors), never decoded colors.
// A length with the high bit set is followed by just one repeated block.
static int same_block11(const uint8_t *a, const uint8_t *b, size_t block) {
    return block == 4 ? !memcmp(a, b, 4) :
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

static int unpack_blocks11(const uint8_t *src, size_t length, uint8_t *dst, size_t size, size_t block) {
    while (length >= sizeof(uint32_t)) {
        uint32_t header;
        memcpy(&header, src, sizeof(header));
        src += sizeof(header);
        length -= sizeof(header);
        size_t count = header & 0x7fffffffu;
        if (!count || count > size / block)
            return 0;
        size_t span = count * block, stored = (header >> 31) ? block : span;
        if (stored > length)
            return 0;
        memcpy(dst, src, stored);
        for (size_t filled = stored; filled < span; filled *= 2)
            memcpy(dst + filled, dst, filled < span - filled ? filled : span - filled);
        src += stored;
        length -= stored;
        dst += span;
        size -= span;
    }
    return !length && !size;
}

// Called only after pixels11 has checked the complete input layout. Keep
// the usual path for small working sets, partial updates and mutable views.
static int pack_texture11(Gpu *g, Resource *r, const Pixels *src) {
    ResourceKey key = r->key;
    if (g->material->bytes < (512u << 20) || r->bytes < (256u << 10) ||
        key.kind != SAMPLED_TEXTURE || key.layers != 1 || key.depth || key.cube ||
        key.storage || key.attachment || r->attachment || r->views || r->initialized || r->referenced ||
        (r->block_bytes != 4 && r->block_bytes != 8 && r->block_bytes != 16))
        return 0;
    size_t capacity = r->bytes - r->bytes / 4;
    uint8_t *data = malloc(capacity), *cursor = data;
    if (!data)
        return 0;
    uint32_t dim = sample_formats[key.format].block.dim;
    for (uint32_t i = 0; i < key.levels; ++i) {
        uint32_t row = blocks(mip_size(key.width, i), dim) * r->block_bytes;
        size_t size = (size_t)row * blocks(mip_size(key.height, i), dim);
        if (src[i].pitch != row ||
            !pack_blocks11(&cursor, data + capacity, src[i].data, size, r->block_bytes)) {
            free(data);
            return 0;
        }
    }
    size_t length = cursor - data;
    uint8_t *packed = realloc(data, length);
    if (!packed) {
        free(data);
        return 0;
    }
    Resource cold = {.key = key, .source = r->source, .serial = r->serial, .format = r->format,
                     .width = r->width, .height = r->height, .levels = r->levels,
                     .block_bytes = r->block_bytes, .bytes = length, .packed11 = packed};
    destroy_resource(g, r);
    *r = cold;
    g->material->bytes += length;
    return 1;
}
