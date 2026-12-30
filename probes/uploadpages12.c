// Copies into disjoint pages of one heap, then conflicting and cross-page
// writes. Check the entire destination, including bytes left untouched.
#include "small12.h"
enum { PAGE = 65536, PAGES = 65, WORDS = PAGE * PAGES / 4 };
enum { BASE = 4096, SLOTS = 37, STRIDE = 64, WIDTH = 48, SPAN = SLOTS * STRIDE };

static void copy(ID3D12Resource *dst, UINT to, ID3D12Resource *src, UINT from, UINT bytes) {
    ID3D12GraphicsCommandList_CopyBufferRegion(list, dst, to, src, from, bytes);
}

uint64_t entry(void) {
    (void)desc;
    ID3D12Resource *src, *dst, *read;
    UINT *data;
    if (FAILED(start()) || FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, PAGE, &src)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, PAGES * PAGE, &dst)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, PAGES * PAGE + 2 * PAGE, &read)) ||
        FAILED(ID3D12Resource_Map(src, 0, NULL, (void **)&data)))
        return 1;
    for (UINT i = 0; i < PAGE / 4; ++i)
        data[i] = i + 1;
    ID3D12Resource_Unmap(src, 0, NULL);
    transition(list, dst, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
    for (UINT i = 0; i < PAGES; ++i)
        copy(dst, i * PAGE, src, i * 512, 416);
    copy(dst, 64 * PAGE + 4, src, 40000, 8);
    copy(dst, 32 * PAGE - 4, src, 41000, 8);
    copy(dst, 32 * PAGE, src, 42000, 4);
    // Two permutations of the same 37 disjoint destinations within one page.
    // The first values must be visible to an intervening reader.
    for (UINT round = 0; round < 2; ++round) {
        for (UINT i = 0; i < SLOTS; ++i) {
            UINT slot = (i * (round ? 5 : 7)) % SLOTS;
            copy(dst, BASE + slot * STRIDE, src, round * SPAN + slot * WIDTH, WIDTH);
        }
        if (!round) {
            transition(list, dst, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            copy(read, PAGES * PAGE, dst, BASE, SPAN);
            transition(list, dst, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
        }
    }
    // Overlap the third-to-last write (slot 22) and its neighbor, filling the gap.
    const UINT overlap = 22 * STRIDE + 32;
    copy(dst, BASE + overlap, src, 50000, STRIDE);
    transition(list, dst, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    copy(read, 0, dst, 0, PAGES * PAGE);
    // Direct uploads to a readback heap. Grow a run in both directions
    // up to the page boundaries, then overwrite its interior and its ends.
    const UINT base = (PAGES + 1) * PAGE;
    copy(read, base + 4, src, 4, 4);
    copy(read, base + 8, src, 8, PAGE - 12);
    copy(read, base, src, 0, 4);
    copy(read, base + PAGE - 4, src, PAGE - 4, 4);
    copy(read, base + 4, src, 100, 4);
    copy(read, base, src, 200, 4);
    copy(read, base + PAGE - 4, src, 300, 4);
    copy(read, base + PAGE - 4, src, 400, 4);
    const UINT *p = finish(read);
    if (!p)
        return 2;
    for (UINT i = 0; i < WORDS; ++i) {
        const UINT page = i * 4 / PAGE, byte = i * 4 % PAGE;
        UINT expected = byte < 416 ? (page * 512 + byte) / 4 + 1 : 0;
        if (page == 64 && (byte == 4 || byte == 8))
            expected = (40000 + byte) / 4;
        if (page == 31 && byte == PAGE - 4)
            expected = 41000 / 4 + 1;
        if (page == 32 && !byte)
            expected = 42000 / 4 + 1;
        if (!page && byte >= BASE && byte < BASE + SPAN) {
            const UINT pos = byte - BASE, slot = pos / STRIDE, offset = pos % STRIDE;
            const UINT original = offset < WIDTH ? (slot * WIDTH + offset) / 4 + 1 : 0;
            if (p[WORDS + pos / 4] != original)
                return ((uint64_t)(WORDS + pos / 4) << 32) | p[WORDS + pos / 4];
            expected = offset < WIDTH ? original + SPAN / 4 : 0;
            if (pos >= overlap && pos < overlap + STRIDE)
                expected = (50000 + pos - overlap) / 4 + 1;
        }
        if (p[i] != expected)
            return ((uint64_t)i << 32) | p[i];
    }
    for (UINT i = 0; i < PAGE / 4; ++i) {
        UINT expected = i == 0 ? 51 : i == 1 ? 26 : i == PAGE / 4 - 1 ? 101 : i + 1;
        if (p[base / 4 + i] != expected)
            return ((uint64_t)(base / 4 + i) << 32) | p[base / 4 + i];
    }
    return 0x5ca70041;
}
