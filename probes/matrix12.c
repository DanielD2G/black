// Tries every format, view, state and operation that a list names, and says in a journal what came out of each one.
// tools/check-matrix12 writes the list (cells.txt), reads the journal, and goes on behind a cell that ends the process.
//
// A line of the list is a key, its checks and its fields. A group is the first word of the key and one file of
// probes/matrix12, which says in a table of `Work` how its cells are made, recorded and checked. A cell whose key ends
// with a name of that table is done by that row. To add a group, add its file: nothing here changes.
//
//   matrix12/values.h   what a texel holds, and the only place that compares
//   matrix12/objects.h  textures, views, tables and pipelines from the words of a cell
//
// The journal: # header, + a cell begins, * its list is recorded, > the lists run, . - = an answer, ~ the batch is over
// and its answers count, ! the fence never came, < the time is over, ? the list does not fit this program.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "dxil/matrix.h"
#include "matrix12/values.h"

#define COUNT(a) (sizeof(a) / sizeof(*(a)))

// The fields of a line, with their value when it does not name them. MANY has as many as the digit behind the name.
// Zero stands for: all of them (mips vmips vcount), like the resource (view vdim), like the front (bfunc bpass),
// as many as the pipeline has (bound).
#define FIELDS(ONE, MANY) \
    ONE(res, 0) ONE(view, 0) ONE(to, 0) ONE(dim, W_2D) ONE(vdim, 0) ONE(mips, 0) ONE(count, 1) ONE(flags, 0) ONE(size, 0) \
    ONE(place, 0) ONE(vmip, 0) ONE(vmips, 0) ONE(vslice, 0) ONE(vcount, 0) ONE(map, 0x1688) ONE(clamp, 0) ONE(open, 0) \
    ONE(plane, 0) ONE(toplane, 0) ONE(how, 0) ONE(kind, 0) ONE(at, 0) ONE(stride, 0) ONE(mode, 0) \
    ONE(feature, 0) ONE(bytes, 0) ONE(word, 0) ONE(level, 0) \
    ONE(res0, 0) ONE(dim0, 0) ONE(w0, 0) ONE(h0, 0) ONE(flags0, 0) ONE(res1, 0) ONE(dim1, 0) ONE(w1, 0) ONE(h1, 0) \
    ONE(flags1, 0) ONE(step, 0) \
    ONE(addressv, 0) ONE(addressw, 0) ONE(ratio, 0) \
    ONE(filter, 0) ONE(address, 3) ONE(compare, 0) ONE(aniso, 1) ONE(low, 0) ONE(high, 0) MANY(border, 4, 0) \
    ONE(n, 1) ONE(bound, 0) MANY(rt, 8, 0) MANY(bind, 8, W_own) \
    MANY(blend, 8, 0) MANY(src, 8, 2) MANY(dst, 8, 1) MANY(op, 8, 1) MANY(srca, 8, 2) MANY(dsta, 8, 1) MANY(opa, 8, 1) \
    MANY(mask, 8, 15) ONE(ind, 0) ONE(logic, 0) ONE(logicop, 4) ONE(dest, 0) ONE(a2c, 0) ONE(smask, ~0u) \
    ONE(fill, 3) ONE(cull, 1) ONE(ccw, 0) ONE(bias, 0) ONE(slope, 0) ONE(clip, 1) ONE(ms, 0) ONE(aa, 0) ONE(forced, 0) \
    ONE(conservative, 0) \
    ONE(ds, 0) ONE(depth, 0) ONE(zwrite, 0) ONE(zfunc, 8) ONE(stencil, 0) ONE(sread, 255) ONE(swrite, 255) ONE(sfunc, 8) \
    ONE(sfail, 1) ONE(szfail, 1) ONE(spass, 1) ONE(bfunc, 0) ONE(bpass, 0) \
    ONE(topo, 3) ONE(strip, 0) ONE(shape, W_board) ONE(ps, W_plain) ONE(draw, 4) ONE(ref, 0) ONE(flip, 0) ONE(outside, 0) \
    ONE(startindex, 0) ONE(base, 0) ONE(startinstance, 0) ONE(startvertex, 0) \
    ONE(index, 0) ONE(port, 0) ONE(by, 0)

// The words that a field can have, and the names of the checks. The list writes a - where these have a _.
#define WORDS(WORD) \
    WORD(1D) WORD(1DA) WORD(2D) WORD(2DA) WORD(CUBE) WORD(CUBEA) WORD(3D) WORD(BUFFER) \
    WORD(rtv) WORD(dsv) WORD(uav) WORD(raw) WORD(structured) WORD(typed) WORD(written) WORD(atomic) WORD(vertex) WORD(index) \
    WORD(structured_srv) WORD(structured_uav) WORD(raw_srv) WORD(raw_uav) WORD(root_srv) WORD(root_uav) WORD(root_cbv) \
    WORD(counter) WORD(vertices_past_end) WORD(vertices_stride0) \
    WORD(average) WORD(min) WORD(max) WORD(clear) WORD(discard_draw) WORD(copy) \
    WORD(own) WORD(none) WORD(unwritten) WORD(half) WORD(slice) WORD(mip) WORD(bgra) \
    WORD(board) WORD(full) WORD(slope) WORD(clipped) \
    WORD(plain) WORD(plain_u) WORD(eight) WORD(dual) WORD(faded) WORD(gbuffer) WORD(hole) WORD(paint) \
    WORD(reversed_range) WORD(offset_viewport) WORD(fraction_viewport) WORD(small_scissor) WORD(empty_scissor) \
    WORD(two_viewports) WORD(stream_graphics) WORD(stream_depth_only) WORD(stream_compute) WORD(cached_blob) WORD(library) \
    WORD(sizes) WORD(footprints) WORD(refused) WORD(buffer) WORD(whole) WORD(region) WORD(cast) \
    WORD(rect) WORD(depth) WORD(stencil) WORD(both) WORD(uint) WORD(float) \
    WORD(load) WORD(point) WORD(linear) WORD(gather) WORD(compare) WORD(gathercmp) \
    WORD(store) WORD(exchange) WORD(add) WORD(and) WORD(or) WORD(xor) \
    WORD(at0) WORD(at1) WORD(at3) WORD(at4) WORD(at12) WORD(at16) WORD(at48) WORD(at256) WORD(at768) \
    WORD(fetch) WORD(append) WORD(consume) WORD(write) WORD(blend) \
    WORD(color) WORD(coverage) WORD(edges) WORD(row) WORD(samples) WORD(marks) WORD(painted) \
    WORD(chain) WORD(second) WORD(first_again) WORD(resolve) WORD(value)

#define NUMBER_OF_WORD(name) W_##name,
#define TEXT_OF_WORD(name) #name,
enum { W_NOTHING, WORDS(NUMBER_OF_WORD) W_END };
static const char *const words[] = {"", WORDS(TEXT_OF_WORD)};

enum { CELLS = 32, CHECKS = 8, KEPT = 24, SPACE = 32 << 20, ROOM = 8 << 20, FILL = 1 << 20 };

// A texture or buffer of a cell. `f` is the format of its pattern.
typedef struct {
    ID3D12Resource *res;
    ID3D12Heap *heap;
    D3D12_RESOURCE_DESC desc;
    const Format *f;
    UINT state, levels, layers, other;              // `other` is added to the slice in its pattern: another picture.
    UINT64 sent, shown;                             // Its texels in `upload` and in `picture`.
} Image;

typedef struct Cell Cell;
typedef struct {
    const char *name;                               // The last word of the key, or NULL for every other cell of the group.
    void (*make)(Cell *);                           // Creates everything. It can answer at once when nothing has to run.
    void (*record)(Cell *);                         // Fills the list of the cell. NULL: it has none.
    void (*check)(Cell *);                          // Behind the fence. One answer for each check that was not refused.
} Work;
typedef struct Group {
    const char *name;
    const Work *works;
    UINT count;
    const struct Group *next;
} Group;

#define ONE_FIELD(name, value) UINT name;
#define MANY_FIELD(name, many, value) UINT name[many];
struct Cell {
    const char *key;                                // Inside the text of cells.txt.
    const Work *work;
    UINT number, batch, checks, check[CHECKS];
    FIELDS(ONE_FIELD, MANY_FIELD)                   // c->res, c->rt[2]
    // The rest is cleared before the cell runs.
    HRESULT hr[CHECKS];                             // The first call that failed in the way of each check.
    const char *call[CHECKS];
    UINT bad, seat;                                 // Checks with wrong values. Its place in the batch.
    Image image[8];
    ID3D12PipelineState *pso[4];                    // The cache or `kept` lets them go.
    IUnknown *kept[KEPT];                           // What release() lets go behind the fence.
    UINT keeps;
    ID3D12GraphicsCommandList *list;
    UINT slots, sampler_slots, targets, depths, asides;     // How many it took of each descriptor heap.
    UINT results, results_end;                      // Its part of `work`, which comes back in `back`.
    UINT note[16];                                  // For what its group has to remember from make to check.
};
enum { RUN_FROM = offsetof(Cell, hr) };

static ID3D12Device *device;
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *pool;
static ID3D12Fence *fence;
static HANDLE event;
static UINT64 serial;
// 32 MiB each: what the processor writes, what programs write, its copy for the processor, and textures for the processor.
static ID3D12Resource *upload, *work, *back, *picture;
static BYTE *up, *down, *shown;
static struct { UINT64 upload, work, picture; } used;
static struct { UINT64 pipelines, us; } spent;
static int alone;                                   // This cell runs by itself: nothing is taken from a cache.
static int full;                                    // This cell is large, the next one goes to another batch.
static Format formats[192];
static Cell *cells;
static UINT cell_count, seconds = 60, prints;

// ---- Journal

static void say(const char *text, ...) {
    static char line[1024];
    va_list args;
    va_start(args, text);
    const int size = _vsnprintf(line, sizeof(line) - 2, text, args);
    va_end(args);
    if (prints) {
        DWORD end = size < 0 ? sizeof(line) - 2 : (DWORD)size;
        line[end++] = '\n';
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), line, end, &end, NULL);
    } else
        OutputDebugStringA(line);
}
static __attribute__((noreturn)) void give_up(const char *what, const char *about, UINT hr) {
    say(hr ? "? %s %s: 0x%x" : "? %s %s", what, about, hr);
    ExitProcess(3);
}

static inline int asked(const Cell *c, UINT word) { // Where a check stands in the cell, from 1 on.
    for (UINT i = 0; i < c->checks; ++i)
        if (c->check[i] == word)
            return (int)i + 1;
    return 0;
}
static const char *name_of(UINT word) {             // As the list writes it.
    static char text[4][32];
    static UINT turn;
    char *s = text[turn++ % 4];
    for (const char *t = words[word]; (*s = *t == '_' ? '-' : *t); ++s, ++t)
        ;
    return text[(turn - 1) % 4];
}
// A call failed. It takes one check away, or with 0 all that the cell still has.
static void refuse(Cell *c, UINT word, HRESULT hr, const char *call) {
    for (UINT i = 0; i < c->checks; ++i)
        if (!c->call[i] && (!word || c->check[i] == word))
            c->hr[i] = hr, c->call[i] = call;
}
static inline int refused(const Cell *c, UINT word) {
    const int i = asked(c, word);
    return !i || c->call[i - 1];
}
// Whether a call gave its object. A success without one is a refusal too.
static inline int got(Cell *c, UINT word, HRESULT hr, const void *object, const char *call) {
    if (SUCCEEDED(hr) && object)
        return 1;
    refuse(c, word, hr, call);
    return 0;
}
static inline void raw_answer(Cell *c, UINT word, const char *text) { say("= %u %s %s", c->number, name_of(word), text); }

// if (open_check(&k, c, W_load, texels)) { ... same(&k, ...) or near_to(&k, ...) `texels` times ... close_check(&k, c); }
static inline int open_check(Check *k, Cell *c, UINT word, UINT total) {
    *k = (Check){.cell = c->number, .step = name_of(word), .total = total};
    return !refused(c, word);
}
static inline void close_check(Check *k, Cell *c) { c->bad += finish(k) != 0; }

static UINT64 clock_us(void) {
    LARGE_INTEGER now, second;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&second);
    const UINT64 t = (UINT64)now.QuadPart, f = (UINT64)second.QuadPart;
    return t / f * 1000000 + t % f * 1000000 / f;
}

// ---- Queue

static int wait_gpu(void) {
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, ++serial)))
        return 0;
    for (UINT i = 0; i < 8; ++i) {
        const UINT64 done = ID3D12Fence_GetCompletedValue(fence);
        if (done >= serial)
            return done != ~(UINT64)0;              // The value of a device that is gone.
        if (!i)
            ID3D12Fence_SetEventOnCompletion(fence, serial, event);
        WaitForSingleObject(event, 1000);
    }
    return ID3D12Fence_GetCompletedValue(fence) == serial;
}
static void barrier(ID3D12GraphicsCommandList *list, ID3D12Resource *r, UINT sub, UINT before, UINT after) {
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Transition = {r, sub, before, after}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}
static UINT64 take(UINT64 *from, UINT64 bytes) {
    const UINT64 at = (*from + 511) & ~(UINT64)511;
    if (at + bytes > SPACE)
        give_up("no room for", "a cell", (UINT)(bytes >> 10));
    *from = at + bytes;
    return at;
}
static ID3D12Resource *buffer(UINT kind, UINT flags, UINT state, BYTE **data) {
    const D3D12_HEAP_PROPERTIES heap = {.Type = kind};
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = SPACE, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    ID3D12Resource *r = NULL;
    HRESULT hr = ID3D12Device_CreateCommittedResource(device, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource, (void **)&r);
    if (SUCCEEDED(hr) && data)
        hr = ID3D12Resource_Map(r, 0, NULL, (void **)data);
    if (FAILED(hr) || !r)
        give_up("no", "buffer", (UINT)hr);
    return r;
}

#include "matrix12/objects.h"

// ---- Groups. The file is enough: it ends with GROUP(name).

#define GROUP(name) static const Group group_##name = {#name, name##_works, COUNT(name##_works), LAST_GROUP}
#define LAST_GROUP NULL
#include "matrix12/groups.h"

static const Work *work_of(const char *key) {
    const char *last = key;
    for (const char *s = key; *s; ++s)
        if (*s == '/')
            last = s + 1;
    for (const Group *g = LAST_GROUP; g; g = g->next) {
        const size_t size = strlen(g->name);
        if (strncmp(key, g->name, size) || key[size] != '/')
            continue;
        const Work *rest = NULL;
        for (UINT i = 0; i < g->count; ++i) {
            if (g->works[i].name && !strcmp(g->works[i].name, last))
                return g->works + i;
            if (!g->works[i].name)
                rest = g->works + i;
        }
        return rest;
    }
    return NULL;
}

// ---- List

#define ONE_ROW(name, value) {#name, offsetof(Cell, name), 0, value},
#define MANY_ROW(name, many, value) {#name, offsetof(Cell, name), many, value},
static const struct { const char *name; UINT at, many, value; } fields[] = {FIELDS(ONE_ROW, MANY_ROW)};

static UINT *field(Cell *c, const char *name) {
    size_t size = strlen(name);
    for (UINT i = 0; i < COUNT(fields); ++i)
        if (!fields[i].many && !strcmp(fields[i].name, name))
            return (UINT *)((BYTE *)c + fields[i].at);
    const UINT digit = size > 1 ? (UINT)(name[--size] - '0') : 10;
    for (UINT i = 0; i < COUNT(fields); ++i)
        if (digit < fields[i].many && strlen(fields[i].name) == size && !strncmp(fields[i].name, name, size))
            return (UINT *)((BYTE *)c + fields[i].at) + digit;
    return NULL;
}
static UINT word_of(const char *text) {
    for (UINT w = 1; w < W_END; ++w) {
        const char *a = words[w], *b = text;
        while (*a && (*a == *b || (*a == '_' && *b == '-')))
            ++a, ++b;
        if (!*a && !*b)
            return w;
    }
    return 0;
}
// 2D is a word, 28, 0x15 and -4 are numbers.
static int value_of(const char *text, UINT *value) {
    char *end;
    if ((*value = word_of(text)))
        return 1;
    *value = (UINT)strtoul(text, &end, 0);
    return end != text && !*end;
}
static char *split(char **rest, char at) {
    char *s = *rest;
    if (!s)
        return NULL;
    char *end = strchr(s, at);
    if (end)
        *end++ = 0;
    *rest = end;
    return s;
}

static void read_cell(Cell *c, char *line, UINT batch) {
    char *checks, *check, *item;
    for (UINT i = 0; i < COUNT(fields); ++i)
        for (UINT k = 0; k < (fields[i].many ? fields[i].many : 1); ++k)
            ((UINT *)((BYTE *)c + fields[i].at))[k] = fields[i].value;
    c->rt[0] = ~0u;
    c->batch = batch;
    c->number = cell_count;
    c->key = split(&line, ' ');
    if (!(c->work = work_of(c->key)))
        give_up("no code for", c->key, 0);
    for (checks = split(&line, ' '); (check = split(&checks, ','));) {
        const UINT word = word_of(check);
        if (!word || c->checks == CHECKS)
            give_up("unknown check in", c->key, 0);
        c->check[c->checks++] = word;
    }
    while ((item = split(&line, ' '))) {
        char *name = split(&item, '=');
        UINT *to = field(c, name);
        if (!to || !item || !value_of(item, to))
            give_up("unknown field or word in", c->key, 0);
    }
    if (!c->checks)
        give_up("no checks in", c->key, 0);
    if (!c->view)
        c->view = c->res;
    if (!c->vdim)
        c->vdim = c->dim;
    if (c->rt[0] == ~0u)                            // The board is of half floats, a cell with a texture draws to its view.
        c->rt[0] = c->res ? c->view : 10;
}

static void read_list(void) {
    LARGE_INTEGER size;
    DWORD count = 0;
    const HANDLE file = CreateFileA("cells.txt", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE || !GetFileSizeEx(file, &size) || size.QuadPart > 16 << 20)
        give_up("no list", "cells.txt", GetLastError());
    char *text = VirtualAlloc(NULL, (SIZE_T)size.QuadPart + 1, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE), *line;
    if (!text || !ReadFile(file, text, (DWORD)size.QuadPart, &count, NULL) || count != size.QuadPart)
        give_up("cannot read", "cells.txt", GetLastError());
    CloseHandle(file);
    UINT lines = 1, batch = CELLS;
    for (UINT i = 0; i < count; ++i)
        lines += text[i] == '\n';
    cells = VirtualAlloc(NULL, lines * sizeof(Cell), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!cells)
        give_up("no memory for", "the cells", lines);
    while ((line = split(&text, '\n'))) {
        const size_t end = strlen(line);
        if (end && line[end - 1] == '\r')
            line[end - 1] = 0;
        char *item = strchr(line, ' ');
        if (!*line)
            continue;
        if (!item)
            give_up("a line without checks", line, 0);
        if (memchr(line, '/', (size_t)(item - line))) {
            read_cell(cells + cell_count, line, batch);
            ++cell_count;
            continue;
        }
        const char *what = split(&line, ' ');
        char *one = split(&line, ' '), *two = split(&line, ' '), *three = split(&line, ' ');
        UINT value = 0, parent = 0;
        if (!value_of(one, &value))
            give_up("no number in", what, 0);
        if (!strcmp(what, "format")) {
            if (!three || !value_of(three, &parent) || value >= COUNT(formats) || !read_format(formats + value, value, two, parent))
                give_up("unknown format", two ? two : one, value);
        } else if (!strcmp(what, "batch") && value)
            batch = value < CELLS ? value : CELLS;
        else if (!strcmp(what, "seconds"))
            seconds = value;
        else if (!strcmp(what, "spoil"))
            spoil = value;
        else if (!strcmp(what, "stdout"))           // For a run on Windows, where nobody shows the other lines.
            prints = value;
        else
            give_up("unknown line", what, 0);
    }
}

// ---- Run

static void release(Cell *c, UINT count) {
    for (; count--; ++c) {
        if (c->list)
            ID3D12GraphicsCommandList_Release(c->list);
        for (UINT i = 0; i < c->keeps; ++i)
            IUnknown_Release(c->kept[i]);
        for (UINT i = 0; i < COUNT(c->image); ++i) {
            if (c->image[i].res)
                ID3D12Resource_Release(c->image[i].res);
            if (c->image[i].heap)
                ID3D12Heap_Release(c->image[i].heap);
        }
        memset((BYTE *)c + RUN_FROM, 0, sizeof(Cell) - RUN_FROM);
    }
}
static UINT left(const Cell *c) {                   // How many checks no call has taken away.
    UINT count = 0;
    for (UINT i = 0; i < c->checks; ++i)
        count += !c->call[i];
    return count;
}
static int roomy(void) {
    return !full && used.upload + ROOM < SPACE && used.work + ROOM < SPACE && used.picture + ROOM < SPACE;
}

static int stuck;
// One batch: a list for each cell, all in one submission. Returns how many cells it took.
static UINT run(Cell *c, UINT count) {
    ID3D12CommandList *lists[CELLS];
    UINT made = 0, ready = 0, bad[CELLS];
    const UINT64 start = clock_us();
    memset(&spent, 0, sizeof(spent));
    used.upload = FILL, used.work = used.picture = 0;
    ID3D12CommandAllocator_Reset(pool);
    alone = count == 1, full = 0;
    for (; made < count && (!made || roomy()); ++made) {
        Cell *now = c + made;
        memset((BYTE *)now + RUN_FROM, 0, sizeof(Cell) - RUN_FROM);
        now->seat = made;
        say("+ %u %s", now->number, now->key);
        now->work->make(now);
    }
    const UINT first = c->number, last = first + made - 1;
    const UINT64 recorded = clock_us();
    for (UINT i = 0; i < made; ++i)
        if (c[i].work->record && left(c + i)) {
            say("* %u", c[i].number);
            if (begin(c + i)) {
                c[i].work->record(c + i);
                if (end(c + i))
                    lists[ready++] = (ID3D12CommandList *)c[i].list;
            }
        }
    const UINT64 sent = clock_us();
    say("> %u %u", first, last);
    if (ready)
        ID3D12CommandQueue_ExecuteCommandLists(queue, ready, lists);
    if (!wait_gpu()) {
        say("! %u %u", first, last);
        stuck = 1;
        return made;
    }
    const UINT64 done = clock_us();
    for (UINT i = 0; i < made; ++i) {
        for (UINT k = 0; k < c[i].checks; ++k)
            if (c[i].call[k])
                say("- %u %s hr=0x%x %s", c[i].number, name_of(c[i].check[k]), (UINT)c[i].hr[k], c[i].call[k]);
        if (c[i].work->check && left(c + i))
            c[i].work->check(c + i);
        bad[i] = c[i].bad;
    }
    release(c, made);
    say("~ %u %u make=%u record=%u gpu=%u check=%u pipelines=%u pipeline_us=%u", first, last, (UINT)((recorded - start) / 1000),
        (UINT)((sent - recorded) / 1000), (UINT)((done - sent) / 1000), (UINT)((clock_us() - done) / 1000), (UINT)spent.pipelines,
        (UINT)spent.us);
    // A cell with wrong values runs again, alone: then what Black says is about it, and it is right if a neighbor was guilty.
    for (UINT i = 0; made > 1 && !spoil && !stuck && i < made; ++i)
        if (bad[i])
            run(c + i, 1);
    return made;
}

static const char *open_device(UINT *level) {
    static char name[128] = "none";
    static const UINT levels[] = {D3D_FEATURE_LEVEL_12_0, D3D_FEATURE_LEVEL_11_0};
    IDXGIFactory1 *factory = NULL;
    IDXGIAdapter1 *adapter = NULL;
    DXGI_ADAPTER_DESC1 about = {0};
    const D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (SUCCEEDED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) && factory &&
        SUCCEEDED(IDXGIFactory1_EnumAdapters1(factory, 0, &adapter)) && adapter &&
        SUCCEEDED(IDXGIAdapter1_GetDesc1(adapter, &about)))
        for (UINT i = 0; i < COUNT(name) - 1; ++i)  // The journal is plain text.
            name[i] = (char)(about.Description[i] > 126 || about.Description[i] == '"' || about.Description[i] == '\\' ? '?' :
                             about.Description[i]);
    HRESULT hr = E_FAIL;
    for (UINT i = 0; i < COUNT(levels) && !device; ++i) {
        hr = D3D12CreateDevice(NULL, levels[i], &IID_ID3D12Device, (void **)&device);
        *level = levels[i];
    }
    if (FAILED(hr) || !device)
        give_up("no", "device", (UINT)hr);
    if (FAILED(hr = ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(hr = ID3D12Device_CreateCommandAllocator(device, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(hr = ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        !(event = CreateEventA(NULL, FALSE, FALSE, NULL)))
        give_up("no", "queue", (UINT)hr);
    upload = buffer(D3D12_HEAP_TYPE_UPLOAD, 0, D3D12_RESOURCE_STATE_GENERIC_READ, &up);
    work = buffer(D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON, NULL);
    back = buffer(D3D12_HEAP_TYPE_READBACK, 0, D3D12_RESOURCE_STATE_COPY_DEST, &down);
    picture = buffer(D3D12_HEAP_TYPE_READBACK, 0, D3D12_RESOURCE_STATE_COPY_DEST, &shown);
    return name;
}
// A copy and a fence. The tool also starts the program with an empty list to know whether the GPU still answers.
static int alive(void) {
    ID3D12GraphicsCommandList *list = NULL;
    memset(up, 0xcd, FILL);
    memset(down, 0, 256);
    if (FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) || !list)
        return 0;
    ID3D12GraphicsCommandList_CopyBufferRegion(list, back, 0, upload, 0, 256);
    const int closed = SUCCEEDED(ID3D12GraphicsCommandList_Close(list));
    if (closed)
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
    const int done = wait_gpu();
    ID3D12GraphicsCommandList_Release(list);
    return closed && done && !memcmp(down, up, 256);
}

UINT64 entry(void) {
    const UINT64 start = clock_us();
    UINT level = 0;
    read_list();
    const char *adapter = open_device(&level);
    const int answers = alive();
    say("# level=0x%x cells=%u spoil=%u alive=%u adapter=%s", level, cell_count, spoil, answers, adapter);
    if (!answers)
        return 0;
    for (UINT i = 0; i < cell_count; ++i)
        if (cells[i].work->record || cells[i].work->check) {
            prepare();
            break;
        }
    for (UINT i = 0, count; i < cell_count && !stuck; i += run(cells + i, count)) {
        if (clock_us() - start > (UINT64)seconds * 1000000) {
            say("< %u", i);
            break;
        }
        for (count = 1; count < cells[i].batch && i + count < cell_count && cells[i + count].batch == cells[i].batch; ++count)
            ;
    }
    return 0;
}
