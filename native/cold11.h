#pragma once

#include "lz11.h"

// Keep complete, as yet unused, sampled images in host memory when repeated
// texel blocks make this cheaper than a device allocation. The packets span
// whole blocks (including BC endpoints and selectors), never decoded colors.
// The high two bits select literals, LZ4, one repeated block or planar
// LZ4. Counts always describe the original number of texel blocks.
static int same_block11(const uint8_t *a, const uint8_t *b, size_t block) {
    return block == 1 ? *a == *b :
           block == 2 ? !memcmp(a, b, 2) :
           block == 4 ? !memcmp(a, b, 4) :
           block == 8 ? !memcmp(a, b, 8) : !memcmp(a, b, 16);
}

static int pack_repeat11(uint8_t **dst, uint8_t *end, const uint8_t *run, size_t size, size_t block) {
    uint32_t count = 0x80000000u | (uint32_t)(size / block);
    if ((size_t)(end - *dst) < sizeof(count) + block)
        return 0;
    memcpy(*dst, &count, sizeof(count));
    memcpy(*dst + sizeof(count), run, block);
    *dst += sizeof(count) + block;
    return 1;
}

static int pack_runs11(uint8_t **dst, uint8_t *end, const uint8_t *data, size_t size, size_t block) {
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
        if (repeat && !pack_repeat11(dst, end, run, data - run, block))
            return 0;
        literal = data;
    }
    return 1;
}

// Group the same bytes of adjacent words. This lets constant channels
// compress even when the rest of the texel varies. Preserve the exact
// bits, including NaN payloads and sRGB values. Keep larger BC blocks
// intact since their adjacent words have different layouts.
static void planar11(const uint8_t *restrict src, uint8_t *restrict dst, size_t words) {
    for (size_t i = 0; i < words; ++i)
        for (size_t b = 0; b < 4; ++b)
            dst[b * words + i] = src[i * 4 + b];
}

static void interleave11(const uint8_t *restrict src, uint8_t *restrict dst, size_t words, size_t stride) {
    for (size_t i = 0; i < words; ++i)
        for (size_t b = 0; b < 4; ++b)
            dst[i * 4 + b] = src[b * stride + i];
}

static int pack_chunks11(uint8_t **dst, uint8_t *end, const uint8_t *data, size_t size, size_t block,
                         uint8_t *planes) {
    while (size) {
        size_t bytes = size > HISTORY11 ? HISTORY11 : size;
        size_t room = end - *dst;
        if (room < 4 + block)
            return 0;
        size_t cap = bytes - bytes / 8;
        if (room < cap + 6)
            cap = room > 6 ? room - 6 : 0;
        int uniform = !memcmp(data, data + block, bytes - block);
        size_t packed = 0;
        if (bytes >= 4096 && !uniform && cap) {
            if (planes)
                planar11(data, planes, bytes / 4);
            packed = lz_pack11(planes ? planes : data, bytes, *dst + 6, cap);
        }
        if (uniform) {
            if (!pack_repeat11(dst, end, data, bytes, block))
                return 0;
        } else if (packed) {
            uint32_t header = (planes ? 0xc0000000u : 0x40000000u) | (uint32_t)(bytes / block);
            uint16_t length = (uint16_t)packed;
            memcpy(*dst, &header, 4);
            memcpy(*dst + 4, &length, 2);
            *dst += 6 + packed;
        } else if (!pack_runs11(dst, end, data, bytes, block)) {
            return 0;
        }
        size -= bytes;
        data += bytes;
    }
    return 1;
}

// Keep flat regions in a single run. Use a small independent dictionary
// to catch repeated rows and patterns in the other regions. Neither path
// reads outside the source mip or writes beyond the total savings target.
static int pack_blocks11(uint8_t **dst, uint8_t *end, const uint8_t *data, size_t size, size_t block) {
    if (!packable_block11(block) || size % block || size / block > 0x3fffffff)
        return 0;
    if (size < 4096)
        return pack_runs11(dst, end, data, size, block);
    if (!memcmp(data, data + block, size - block))
        return pack_repeat11(dst, end, data, size, block);
    uint8_t *planes = block == 4 ? malloc(size < HISTORY11 ? size : HISTORY11) : NULL;
    uint8_t *start = *dst;
    int ok = pack_chunks11(dst, end, data, size, block, planes);
    free(planes);
    // A noisy tail mip may have room for just one literal header. Do
    // not materialize the entire image because of the per-chunk headers.
    if (!ok && (size_t)(end - start) >= size + sizeof(uint32_t)) {
        uint32_t count = (uint32_t)(size / block);
        memcpy(start, &count, sizeof(count));
        memcpy(start + sizeof(count), data, size);
        *dst = start + sizeof(count) + size;
        return 1;
    }
    return ok;
}

// Transfer space can run out in the middle of a packet. Keep the input
// cursor across staging pages and never read back write-combined memory.
typedef struct {
    const uint8_t *src;
    size_t length, left, stride;
    int repeat;
    uint8_t *scratch;
    const uint8_t *decoded;
} PackedRead11;

static int unpack_blocks11(PackedRead11 *p, uint8_t *dst, size_t size, size_t block) {
    if (!packable_block11(block) || size % block)
        return 0;
    while (size) {
        if (!p->left) {
            uint32_t header;
            if (p->length < sizeof(header))
                return 0;
            memcpy(&header, p->src, sizeof(header));
            p->src += sizeof(header);
            p->length -= sizeof(header);
            p->repeat = (header >> 30) == 2;
            p->left = (size_t)(header & 0x3fffffffu) * block;
            if (!p->left)
                return 0;
            if (header & 0x40000000u) {
                uint16_t length;
                int planar = header >> 31;
                if ((planar && block != 4) || p->left > HISTORY11 || p->length < sizeof(length))
                    return 0;
                memcpy(&length, p->src, sizeof(length));
                p->src += sizeof(length);
                p->length -= sizeof(length);
                if (!p->scratch)
                    p->scratch = malloc(HISTORY11);
                if (!p->scratch || length > p->length || !lz_unpack11(p->src, length, p->scratch, p->left))
                    return 0;
                p->src += length;
                p->length -= length;
                p->decoded = p->scratch;
                p->stride = planar ? p->left / 4 : 0;
            } else if ((p->repeat ? block : p->left) > p->length) {
                return 0;
            }
        }
        size_t span = p->left < size ? p->left : size;
        p->left -= span;
        if (p->decoded) {
            if (p->stride)
                interleave11(p->decoded, dst, span / 4, p->stride);
            else
                memcpy(dst, p->decoded, span);
            p->decoded = p->left ? p->decoded + (p->stride ? span / 4 : span) : NULL;
            dst += span;
            size -= span;
            continue;
        }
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
        !packable_block11(r->block_bytes))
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
