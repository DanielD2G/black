// D3D11 reuses draws by content. D3D12 upload pages only need the bounds.
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static void check_indices(Gpu *g, unsigned width, int upload, int strip) {
    uint8_t bytes[5 * 4] = {0};
    const uint32_t values[] = {0, 12, 2, 35000, UINT32_MAX};
    for (unsigned i = 0; i < 5; ++i)
        memcpy(bytes + i * width, &values[i], width);
    Page page = {.storage.mapped = bytes};
    GeometryBuffer *b = g->geometry->parts[0];
    *b = (GeometryBuffer){.page = &page, .size = 5 * width, .bind = 2, .initialized = 1,
                          .held = upload ? 5 * width : 0, .version = ++g->geometry->version};
    g->geometry->strips = strip;
    Index index = {.id = 1, .offset = width, .format = width == 2 ? 57 : 42, .base = -2};
    uint32_t lo, hi;
    int moved = 0, known = 1, whole = 0;
    for (int i = 0; i < 2; ++i) {
        int rc = index_bounds(g, &index, 0, 4, &lo, &hi, &known, &moved, &whole);
        assert(!whole); // A negative base always needs exact bounds.
        if (!strip && width == 4) {
            assert(rc == INDEX_VALUE_ERROR);
        } else {
            assert(!rc && known && !moved && lo == 0 && hi == (strip ? 34998u : 65533u));
        }
        const IndexRange *r = index_range(g, b, width, 4, width);
        assert(r->version == b->version && r->strip == 35000);
        assert(r->content == (upload ? 0 : sign_bytes11(4, bytes + width, 4 * width)));
    }
    index.base = -3;
    assert(index_bounds(g, &index, 0, 4, &lo, &hi, &known, &moved, NULL) == INDEX_VALUE_ERROR);
    assert(index_bounds(g, &index, 0, 5, &lo, &hi, &known, &moved, NULL) == INDEX_RANGE_ERROR);
    index.base = 3;
    assert(!index_bounds(g, &index, 0, 3, &lo, &hi, &known, &moved, &whole));
    assert(whole == (upload && width == 2));
    if (whole) {
        assert(lo == 3 && hi == 3 + UINT16_MAX);
        assert(!index_bounds(g, &index, 0, 3, &lo, &hi, &known, &moved, NULL));
    }
    assert(lo == 5 && hi == 35003);
    b->page = NULL;
}

// Exercise vector lanes and the scalar tail at different alignments. Moving
// the extrema must change the bounds even when all values have bit 15 set.
static void check_lanes(Gpu *g) {
    uint16_t data[8 + 129];
    Page page = {.storage.mapped = data};
    GeometryBuffer *b = g->geometry->parts[0];
    *b = (GeometryBuffer){.page = &page, .size = sizeof(data), .bind = 2, .initialized = 1,
                          .held = sizeof(data)};
    Index index = {.id = 1, .format = 57};
    g->geometry->strips = 0;
    for (unsigned i = 0; i < sizeof(data) / sizeof(*data); ++i)
        data[i] = 0xc000;
    for (unsigned first = 0; first < 8; ++first) {
        for (unsigned count = 2; count <= 129; ++count) {
            for (unsigned i = 0; i < count; ++i) {
                unsigned a = first + i, z = first + (i + 1) % count;
                data[a] = 0x8001;
                data[z] = 0xfffe;
                b->version = ++g->geometry->version;
                uint32_t lo, hi;
                int moved = 0, known = 1;
                assert(!index_bounds(g, &index, first, count, &lo, &hi, &known, &moved, NULL));
                assert(known && !moved && lo == 0x8001 && hi == 0xfffe);
                data[a] = data[z] = 0xc000;
            }
        }
    }
    b->page = NULL;
}

// A zero in the first vector fixes only the minimum. The maximum may
// be anywhere, including a strip cut or the overlap of the last vectors.
static void check_zero_prefix(void) {
    uint16_t data[8 + 257];
    for (unsigned i = 0; i < sizeof(data) / sizeof(*data); ++i)
        data[i] = 1;
    for (unsigned first = 0; first < 8; ++first) {
        for (unsigned count = 31; count <= 257; ++count) {
            uint16_t *values = data + first;
            unsigned zero = count % 9;
            values[zero] = 0;
            for (unsigned i = 0; i < count; ++i) {
                if (i == zero)
                    continue;
                values[i] = i % 2 ? UINT16_MAX : 0x8000;
                Bounds16 range = scan16((const uint8_t *)values, count);
                assert(!range.min && range.max == values[i]);
                values[i] = 1;
            }
            values[zero] = 1;
        }
    }
}

int main(void) {
    Gpu *g = calloc(1, sizeof(*g));
    GeometryBuffer b = {0};
    assert(g && !ensure_geometry(g));
    g->geometry->parts[0] = &b;
    for (unsigned width = 2; width <= 4; width += 2)
        for (int upload = 0; upload <= 1; ++upload)
            for (int strip = 0; strip <= 1; ++strip)
                check_indices(g, width, upload, strip);
    check_lanes(g);
    check_zero_prefix();
    free(g->geometry);
    free(g);
    return 0;
}
