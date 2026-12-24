#pragma once

// What the program wrote into a mapped D3D11 vertex or index buffer reaches
// the GPU when a draw is about to read it, and only the part that it reads.
// Unmap says nothing about where the program wrote, and looking for it in the
// whole of a large buffer takes longer than everything else in the call.
//
// The program's own memory holds the current content. The shadow is what the
// page holds, in memory that is quick to read back.

enum { MIRROR_BLOCK = 1024 };

typedef struct Mirror11 {
    const uint8_t *guest;
    uint64_t *held, *checked; // By block: the page agrees with the shadow, and also with the program.
    uint8_t *shadow;
    size_t words; // Of each set.
} Mirror11;

static void free_mirror11(GeometryBuffer *b) {
    free(b->mirror);
    b->mirror = NULL;
}

static int mirror11(GeometryBuffer *b, const uint8_t *guest) {
    size_t words = (b->size + MIRROR_BLOCK * 64 - 1) / (MIRROR_BLOCK * 64);
    Mirror11 *m = malloc(sizeof(*m) + words * 16 + b->size);
    if (!m)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    uint64_t *sets = (uint64_t *)(m + 1);
    memset(sets, 0, words * 16);
    *m = (Mirror11){guest, sets, sets + words, (uint8_t *)(sets + 2 * words), words};
    b->mirror = m;
    return VK_SUCCESS;
}

// Recorded draws keep the old page, and nobody has asked for the new one yet.
static int renew_page11(Gpu *g, GeometryBuffer *b) {
    Page *old = b->page;
    CHECK(geometry_page(g, b->size, GEOMETRY_BUDGET, &b->page));
    release_geometry_page(g, old);
    memset(b->mirror->held, 0, b->mirror->words * 8);
    b->content = ++g->geometry->version;
    return VK_SUCCESS;
}

// The program is done writing. `guest` stays valid until the buffer goes.
int black_gpu_buffer_written11(Gpu *g, uint32_t id, const uint8_t *guest, int discard) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!b || !guest || b->bind & 0x88 || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!b->mirror || b->mirror->guest != guest) {
        free_mirror11(b);
        CHECK(mirror11(b, guest));
    }
    memset(b->mirror->checked, 0, b->mirror->words * 8);
    b->initialized = 1;
    if (!in_flight(g, b->page->used))
        b->page->read_end = 0;
    else if (discard)
        return renew_page11(g, b);
    return VK_SUCCESS;
}

// Brings [start, end) of the page up to date. `moved` says that the buffer has
// a new page, where the parts that this draw had already checked are missing.
static int read_mirror11(Gpu *g, GeometryBuffer *b, uint64_t start, uint64_t end, int *moved) {
    Mirror11 *m = b->mirror;
    if (!m || start >= end || end > b->size)
        return VK_SUCCESS;
    size_t copied = 0;
    int again = 0; // Something that a draw may have read is different now.
    for (size_t i = start / MIRROR_BLOCK; i <= (end - 1) / MIRROR_BLOCK; ++i) {
        uint64_t bit = UINT64_C(1) << (i % 64), *held = &m->held[i / 64];
        if (m->checked[i / 64] & bit)
            continue;
        size_t at = i * MIRROR_BLOCK, size = b->size - at < MIRROR_BLOCK ? b->size - at : MIRROR_BLOCK;
        if (*held & bit) {
            if (!memcmp(m->shadow + at, m->guest + at, size)) {
                m->checked[i / 64] |= bit;
                continue;
            }
            // Behind what recorded draws read, a program may append in place.
            uint32_t read = in_flight(g, b->page->used) ? b->page->read_end : 0;
            if (at < read && memcmp(m->shadow + at, m->guest + at, read - at < size ? read - at : size)) {
                memset(m->checked, 0, m->words * 8);
                *moved = 1;
                return renew_page11(g, b);
            }
            again = 1;
        }
        memcpy(m->shadow + at, m->guest + at, size);
        memcpy((uint8_t *)b->page->storage.mapped + at, m->shadow + at, size);
        *held |= bit;
        m->checked[i / 64] |= bit;
        copied += size;
    }
    if (copied) {
        g->stats.frame.upload_bytes += copied;
        b->version = ++g->geometry->version;
        if (again)
            b->content = b->version;
    }
    return VK_SUCCESS;
}
