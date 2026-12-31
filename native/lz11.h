#pragma once

// Independent LZ4 blocks for texture data. Bound both search history and
// decode scratch to 64 KiB, including for mips split across staging pages.
// https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md
enum { HISTORY11 = 65536, HASH_BITS11 = 12 };

static inline uint32_t word11(const uint8_t *p) {
    uint32_t v;
    memcpy(&v, p, sizeof(v));
    return v;
}

static uint8_t *extended11(uint8_t *p, size_t n) {
    while (n >= 255) {
        *p++ = 255;
        n -= 255;
    }
    *p++ = (uint8_t)n;
    return p;
}

// Emit only a block that fits the caller's savings target. Increase the
// search stride across long literal spans to bound work on noisy images.
static size_t lz_pack11(const uint8_t *src, size_t size, uint8_t *out, size_t capacity) {
    if (size > HISTORY11 || !size)
        return 0;
    uint16_t index[1 << HASH_BITS11] = {0};
    uint8_t *dst = out, *limit = out + capacity;
    size_t anchor = 0, i = 1;
    while (i + 12 <= size) {
        uint32_t word = word11(src + i);
        uint32_t key = (word * 2654435761u) >> (32 - HASH_BITS11);
        size_t prior = index[key];
        index[key] = (uint16_t)i;
        if (word != word11(src + prior)) {
            i += 1 + ((i - anchor) >> 4);
            continue;
        }
        while (i > anchor && prior && src[i - 1] == src[prior - 1])
            --i, --prior;
        size_t offset = i - prior, start = i;
        i += 4;
        for (;;) {
            if (i + 8 > size - 5) {
                while (i < size - 5 && src[i] == src[i - offset])
                    ++i;
                break;
            }
            uint64_t a, b;
            memcpy(&a, src + i, 8);
            memcpy(&b, src + i - offset, 8);
            if (a != b) {
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
                i += __builtin_ctzll(a ^ b) / 8;
#else
                i += __builtin_clzll(a ^ b) / 8;
#endif
                break;
            }
            i += 8;
        }
        size_t len = start - anchor, match = i - start - 4;
        if ((size_t)(limit - dst) < len + 3 + (len + 240) / 255 + (match + 240) / 255)
            return 0;
        *dst++ = (uint8_t)((len < 15 ? len : 15) << 4 | (match < 15 ? match : 15));
        if (len >= 15)
            dst = extended11(dst, len - 15);
        if (len) {
            memcpy(dst, src + anchor, len);
            dst += len;
        }
        *dst++ = (uint8_t)offset;
        *dst++ = (uint8_t)(offset >> 8);
        if (match >= 15)
            dst = extended11(dst, match - 15);
        anchor = i;
    }
    size_t len = size - anchor;
    if ((size_t)(limit - dst) < len + 1 + (len + 240) / 255)
        return 0;
    *dst++ = (uint8_t)((len < 15 ? len : 15) << 4);
    if (len >= 15)
        dst = extended11(dst, len - 15);
    memcpy(dst, src + anchor, len);
    return (size_t)(dst - out) + len;
}

static int read_length11(const uint8_t **p, const uint8_t *end, size_t *n) {
    if (*n == 15) {
        unsigned extra;
        do {
            if (*p == end)
                return 0;
            extra = *(*p)++;
            *n += extra;
        } while (extra == 255);
    }
    return 1;
}

static int lz_unpack11(const uint8_t *src, size_t length, uint8_t *out, size_t size) {
    if (!length || length > HISTORY11 || !size || size > HISTORY11)
        return 0;
    const uint8_t *end = src + length;
    size_t pos = 0;
    while (src < end) {
        uint8_t token = *src++;
        size_t len = token >> 4, match = token & 15;
        if (len) {
            if (!read_length11(&src, end, &len) || len > (size_t)(end - src) || len > size - pos)
                return 0;
            memcpy(out + pos, src, len);
            src += len;
            pos += len;
        }
        if (src == end)
            return pos == size && (len >= 5 || pos == len);
        if (end - src < 2 || size - pos < 12)
            return 0;
        size_t offset = src[0] | (size_t)src[1] << 8;
        src += 2;
        if (!offset || offset > pos || !read_length11(&src, end, &match) || match > size - pos - 9)
            return 0;
        // There are at least twelve bytes of output left. A short copy may
        // populate the next few bytes of scratch, but never read them.
        if (offset >= 8 && match <= 4) {
            memcpy(out + pos, out + pos - offset, 8);
            pos += 4 + match;
            continue;
        }
        match += 4;
        // A match can extend into itself. Double the available pattern at
        // every step and never use memcpy on overlapping ranges.
        while (match > offset) {
            memcpy(out + pos, out + pos - offset, offset);
            pos += offset;
            match -= offset;
            offset *= 2;
        }
        memcpy(out + pos, out + pos - offset, match);
        pos += match;
    }
    return 0;
}
