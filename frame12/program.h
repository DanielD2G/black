// Turns the events of a frame into one program for each thread. Pointers and
// handles are final, so playing an operation back costs little more than the
// call itself. Threads wait for each other only where the frame needs it.
#pragma once
#include "load.h"

typedef uint16_t u16;

typedef struct {
    u16 op, post;
    u32 bytes, seq, zero;
    void *self;
} Op;
_Static_assert(sizeof(Op) == 24, "op");

enum { X_WAIT = 252, X_IMAGE, X_HALT };

typedef struct {
    Entry *fence;
    u64 value;
} Step;

typedef struct {
    u8 *code, *end, *limit;
    u32 used; // Has operations
    u32 waited[256];
    u32 last_view;
    volatile LONG done; // The last posted event
    HANDLE go;
    u64 busy, waiting, executing, presenting;
} Thread;
static Thread *threads;

// Pointers to the buffers of the swap chain change with every repetition.
typedef struct {
    void **at;
    u32 index;
} Fix;
static Fix *fixes;
static u32 fix_count, fix_room;

static u16 *thread_of; // By event
static Op **op_of;
static u32 last_queue, prologue;
static u32 serial, last_event;
static u32 missing, program_events, waits;

static void fix(void **at, u32 id) {
    Entry *e = entry_of(id);
    if (!e || !e->res || !e->res->swap)
        return;
    if (fix_count == fix_room) {
        u32 room = fix_room ? fix_room * 2 : 4096;
        Fix *all = take(room * sizeof(*all));
        if (fixes)
            memcpy(all, fixes, fix_count * sizeof(*all));
        fixes = all, fix_room = room;
    }
    fixes[fix_count++] = (Fix){at, e->res->swap - 1};
}

static void *emit(u32 t, u32 op, u32 seq, void *self, size_t bytes) {
    Thread *p = &threads[t];
    size_t n = (sizeof(Op) + bytes + 7) & ~(size_t)7;
    if (p->end + n + sizeof(Op) > p->limit)
        fail("the program of a thread does not fit", t);
    Op *o = (Op *)p->end;
    p->end += n;
    p->used = 1;
    *o = (Op){op, 0, n, seq, 0, self};
    if (op != X_WAIT && op != X_IMAGE)
        op_of[seq] = o;
    return o + 1;
}

static void after(u32 t, u32 seq) {
    if (!seq || !op_of[seq])
        return;
    u32 other = thread_of[seq];
    if (other == t || threads[t].waited[other] >= seq)
        return;
    threads[t].waited[other] = seq;
    op_of[seq]->post = 1;
    *(u64 *)emit(t, X_WAIT, seq, &threads[other], 8) = seq;
    ++waits;
}

static void reads(u32 t, u32 seq, Slot s) {
    Entry *e = entry_of(s.heap);
    if (!e || s.index >= e->count)
        return;
    after(t, e->writer[s.index]);
    e->reader[s.index] = seq;
}

// Descriptors that the frame leaves different from how it found them.
typedef struct {
    Entry *heap;
    u32 index;
    View first;
} Touched;
static Touched *touched;
static u32 touched_count, touched_room;

static void writes(u32 t, u32 seq, Entry *e, u32 i) {
    if (i >= e->count)
        return;
    after(t, e->writer[i]);
    after(t, e->reader[i]);
    if (!e->writer[i]) {
        if (touched_count == touched_room) {
            u32 room = touched_room ? touched_room * 2 : 4096;
            Touched *all = take(room * sizeof(*all));
            if (touched)
                memcpy(all, touched, touched_count * sizeof(*all));
            touched = all, touched_room = room;
        }
        touched[touched_count++] = (Touched){e, i, e->views[i]};
    }
    e->writer[i] = seq;
}

typedef struct {
    Slot x, y;
    u32 n;
} Run;
// Walks the ranges of a copy. Returns zero at the end.
static u32 next_run(const Range *r, u32 nd, u32 ns, u32 at[4], Run *out) {
    while (at[0] < nd && at[1] < ns) {
        const Range *d = r + at[0], *s = r + nd + at[1];
        u32 a = d->count - at[2], b = s->count - at[3], n = a < b ? a : b;
        *out = (Run){{d->at.heap, d->at.index + at[2]}, {s->at.heap, s->at.index + at[3]}, n};
        at[2] += n, at[3] += n;
        if (n == a)
            ++at[0], at[2] = 0;
        if (n == b)
            ++at[1], at[3] = 0;
        if (n)
            return 1;
    }
    return 0;
}

static void model_copy(const u32 *w) {
    const Range *r = (const Range *)(w + 4);
    u32 at[4] = {0};
    for (Run x; next_run(r, w[1], w[2], at, &x);) {
        Entry *d = entry_of(x.x.heap), *s = entry_of(x.y.heap);
        if (d && s && x.x.index + x.n <= d->count && x.y.index + x.n <= s->count)
            memmove(d->views + x.x.index, s->views + x.y.index, x.n * sizeof(View));
    }
}

static void mark_written(u32 id) {
    Entry *e = entry_of(id);
    if (e && e->res)
        e->written = 1;
}

static D3D12_TEXTURE_COPY_LOCATION location(const Place *p) {
    D3D12_TEXTURE_COPY_LOCATION l = {.pResource = pointer(p->res), .Type = p->kind};
    if (p->kind == D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT)
        l.PlacedFootprint = p->placed;
    else
        l.SubresourceIndex = p->sub;
    return l;
}

// The operations of lists. `w` is the event as it was recorded.
static void list_op(u32 t, const Event *e, const u32 *w, Entry *l) {
    void *self = l->ptr;
    u32 seq = e->seq, op = e->op;
    size_t raw = e->bytes - sizeof(Event);
#define EMIT(n) emit(t, op, seq, self, n)
    after(t, l->touched);
    switch (op) {
    case L_RESET: {
        Entry *a = entry_of(w[0]);
        after(t, a ? a->touched : 0);
        void **p = EMIT(16);
        p[0] = a, p[1] = pointer(w[1]);
        if (a)
            a->touched = seq;
        l->turn_count = 0;
        break;
    }
    case L_CLEAR_STATE: case L_PIPELINE: case L_C_ROOT: case L_G_ROOT:
        *(void **)EMIT(8) = pointer(w[0]);
        break;
    case L_BUNDLE: {
        Entry *b = entry_of(w[0]);
        after(t, b ? b->touched : 0);
        *(void **)EMIT(8) = pointer(w[0]);
        break;
    }
    case L_COPY_BUFFER: {
        u64 *p = EMIT(40);
        p[0] = (u64)pointer(w[0]), p[1] = (u64)pointer(w[1]);
        memcpy(p + 2, w + 2, 24);
        mark_written(w[0]);
        break;
    }
    case L_COPY_TEXTURE: {
        const Place *s = (const Place *)w;
        D3D12_TEXTURE_COPY_LOCATION *p = EMIT(2 * sizeof(*p) + 40);
        p[0] = location(s), p[1] = location(s + 1);
        fix((void **)&p[0].pResource, s[0].res);
        fix((void **)&p[1].pResource, s[1].res);
        memcpy(p + 2, s + 2, 40);
        mark_written(s[0].res);
        break;
    }
    case L_COPY_RESOURCE: {
        void **p = EMIT(16);
        p[0] = pointer(w[0]), p[1] = pointer(w[1]);
        fix(p, w[0]), fix(p + 1, w[1]);
        mark_written(w[0]);
        break;
    }
    case L_RESOLVE: {
        void **p = EMIT(32);
        p[0] = pointer(w[0]), p[1] = pointer(w[2]);
        fix(p, w[0]), fix(p + 1, w[2]);
        u32 *q = (u32 *)(p + 2);
        q[0] = w[1], q[1] = w[3], q[2] = w[4];
        mark_written(w[0]);
        break;
    }
    case L_BARRIER: {
        u32 n = w[0];
        const Barrier *b = (const Barrier *)(w + 2);
        for (u32 i = 0; i < n; ++i) {
            Entry *r = entry_of(b[i].res);
            // The image has to be read before the buffer goes away.
            if (r && r->res && r->res->swap && !(b[i].kind & 0xff) && !(b[i].kind >> 8 & 1) && !b[i].after) {
                u64 *p = emit(t, X_IMAGE, seq, self, 16);
                p[0] = (u64)r->ptr, p[1] = b[i].before;
                fix((void **)p, b[i].res);
            }
        }
        u32 *p = EMIT(8 + n * sizeof(D3D12_RESOURCE_BARRIER));
        p[0] = n;
        D3D12_RESOURCE_BARRIER *q = (void *)(p + 2);
        memset(q, 0, n * sizeof(*q));
        for (u32 i = 0; i < n; ++i) {
            q[i].Type = b[i].kind & 0xff, q[i].Flags = b[i].kind >> 8;
            if (q[i].Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION) {
                q[i].Transition.pResource = pointer(b[i].res);
                q[i].Transition.Subresource = b[i].sub;
                q[i].Transition.StateBefore = b[i].before;
                q[i].Transition.StateAfter = b[i].after;
                fix((void **)&q[i].Transition.pResource, b[i].res);
                if (!(q[i].Flags & 1)) {
                    if (l->turn_count + 3 > l->turn_room) {
                        u32 room = l->turn_room ? l->turn_room * 2 : 300;
                        u32 *all = take(room * 4);
                        if (l->turns)
                            memcpy(all, l->turns, l->turn_count * 4);
                        l->turns = all, l->turn_room = room;
                    }
                    u32 *x = l->turns + l->turn_count;
                    x[0] = b[i].res, x[1] = b[i].sub, x[2] = b[i].after;
                    l->turn_count += 3;
                }
            } else if (q[i].Type == D3D12_RESOURCE_BARRIER_TYPE_ALIASING) {
                q[i].Aliasing.pResourceBefore = pointer(b[i].res);
                q[i].Aliasing.pResourceAfter = pointer(b[i].second);
            } else {
                q[i].UAV.pResource = pointer(b[i].res);
                fix((void **)&q[i].UAV.pResource, b[i].res);
            }
        }
        break;
    }
    case L_HEAPS: {
        u64 *p = EMIT(8 + w[0] * 8);
        p[0] = w[0];
        for (u32 i = 0; i < w[0]; ++i)
            p[i + 1] = (u64)pointer(w[i + 1]);
        break;
    }
    case L_C_TABLE: case L_G_TABLE: {
        u64 *p = EMIT(16);
        p[0] = w[0], p[1] = gpu_of(*(const Slot *)(w + 1));
        break;
    }
    case L_C_CBV: case L_G_CBV: case L_C_SRV: case L_G_SRV: case L_C_UAV: case L_G_UAV: {
        u64 *p = EMIT(16);
        p[0] = w[0], p[1] = va_of(*(const Address *)(w + 2));
        if (op == L_C_UAV || op == L_G_UAV)
            mark_written(w[2]);
        break;
    }
    case L_INDEX: {
        u64 *p = EMIT(8 + sizeof(D3D12_INDEX_BUFFER_VIEW));
        p[0] = w[0];
        *(D3D12_INDEX_BUFFER_VIEW *)(p + 1) =
            (D3D12_INDEX_BUFFER_VIEW){w[0] ? va_of(*(const Address *)(w + 4)) : 0, w[1], w[2]};
        break;
    }
    case L_VERTEX: {
        u32 *p = EMIT(16 + w[1] * sizeof(D3D12_VERTEX_BUFFER_VIEW));
        memcpy(p, w, 12);
        D3D12_VERTEX_BUFFER_VIEW *v = (void *)(p + 4);
        for (u32 i = 0; w[2] && i < w[1]; ++i) {
            const u32 *s = w + 4 + i * 6;
            v[i] = (D3D12_VERTEX_BUFFER_VIEW){va_of(*(const Address *)s), s[4], s[5]};
        }
        break;
    }
    case L_TARGETS: {
        const Slot *s = (const Slot *)(w + 4);
        u32 n = w[3] + (w[2] != 0);
        for (u32 i = 0; i < n; ++i)
            reads(t, seq, s[i]);
        u32 *p = EMIT(16 + n * 8 + 8);
        memcpy(p, w, 16);
        for (u32 i = 0; i < n; ++i)
            ((u64 *)(p + 4))[i] = cpu_of(s[i]);
        break;
    }
    case L_CLEAR_DSV: case L_CLEAR_RTV:
        reads(t, seq, *(const Slot *)w);
        {
            u32 *p = EMIT(raw);
            memcpy(p, w, raw);
            *(u64 *)p = cpu_of(*(const Slot *)w);
        }
        break;
    case L_CLEAR_UAV_UINT: case L_CLEAR_UAV_FLOAT: {
        const Slot *s = (const Slot *)w;
        reads(t, seq, s[1]);
        u64 *p = EMIT(raw + 8);
        p[0] = gpu_of(s[0]), p[1] = cpu_of(s[1]), p[2] = (u64)pointer(w[4]);
        fix((void **)(p + 2), w[4]);
        memcpy(p + 3, w + 5, raw - 20);
        mark_written(w[4]);
        break;
    }
    case L_DISCARD: {
        u64 *p = EMIT(8 + raw);
        p[0] = (u64)pointer(w[0]);
        fix((void **)p, w[0]);
        memcpy(p + 1, w + 1, raw - 4);
        mark_written(w[0]);
        break;
    }
    case L_BEGIN_QUERY: case L_END_QUERY: {
        u64 *p = EMIT(16);
        p[0] = (u64)pointer(w[0]);
        memcpy(p + 1, w + 1, 8);
        break;
    }
    case L_RESOLVE_QUERY: {
        u64 *p = EMIT(40);
        p[0] = (u64)pointer(w[0]), p[1] = (u64)pointer(w[4]), p[2] = *(const u64 *)(w + 6);
        memcpy(p + 3, w + 1, 12);
        mark_written(w[4]);
        break;
    }
    case L_PREDICATION: {
        u64 *p = EMIT(24);
        p[0] = (u64)pointer(w[0]), p[1] = *(const u64 *)(w + 2), p[2] = w[1];
        break;
    }
    case L_INDIRECT: {
        u64 *p = EMIT(48);
        p[0] = (u64)pointer(w[0]), p[1] = (u64)pointer(w[2]), p[2] = (u64)pointer(w[3]);
        p[3] = ((const u64 *)w)[2], p[4] = ((const u64 *)w)[3], p[5] = w[1];
        break;
    }
    case L_RESOLVE_REGION: {
        void **p = EMIT(16 + raw);
        p[0] = pointer(w[0]), p[1] = pointer(w[4]);
        fix(p, w[0]), fix(p + 1, w[4]);
        memcpy(p + 2, w, raw);
        mark_written(w[0]);
        break;
    }
    case L_IMMEDIATE: {
        u32 n = w[0];
        u64 *p = EMIT(8 + n * 24);
        p[0] = n;
        D3D12_WRITEBUFFERIMMEDIATE_PARAMETER *q = (void *)(p + 1);
        u32 *m = (u32 *)(q + n);
        for (u32 i = 0; i < n; ++i) {
            const u32 *s = w + 2 + i * 6;
            q[i] = (D3D12_WRITEBUFFERIMMEDIATE_PARAMETER){va_of(*(const Address *)s), s[4]};
            m[i] = s[5];
            mark_written(s[0]);
        }
        break;
    }
    case L_BEGIN_PASS: {
        u8 *p = EMIT(raw);
        memcpy(p, w, raw);
        D3D12_RENDER_PASS_RENDER_TARGET_DESC *q = (void *)(p + 16);
        for (u32 i = 0; i < w[0]; ++i) {
            Slot s = *(Slot *)&q[i].cpuDescriptor;
            reads(t, seq, s);
            q[i].cpuDescriptor.ptr = cpu_of(s);
        }
        if (w[1]) {
            D3D12_RENDER_PASS_DEPTH_STENCIL_DESC *d = (void *)(q + w[0]);
            Slot s = *(Slot *)&d->cpuDescriptor;
            reads(t, seq, s);
            d->cpuDescriptor.ptr = cpu_of(s);
        }
        break;
    }
    default: // Nothing in these to turn into a pointer.
        memcpy(EMIT(raw), w, raw);
    }
    l->touched = seq;
}

static void view_op(u32 t, const Event *e, const u32 *w) {
    u32 seq = e->seq;
    if (e->op == D_VIEW) {
        const SlotWrite *s = (const SlotWrite *)w;
        Entry *h = entry_of(e->obj);
        if (!h || s->index >= h->count)
            return;
        writes(t, seq, h, s->index);
        struct { D3D12_CPU_DESCRIPTOR_HANDLE at; Ready v; } *p = emit(t, D_VIEW, seq, NULL, sizeof(*p));
        p->at.ptr = h->cpu + (u64)s->index * h->step;
        p->v = ready(&s->view);
        fix((void **)&p->v.res, s->view.res);
        h->views[s->index] = s->view;
        return;
    }
    const Range *r = (const Range *)(w + 4);
    u32 nd = w[1], ns = w[2], at[4] = {0};
    for (Run x; next_run(r, nd, ns, at, &x);) {
        Entry *d = entry_of(x.x.heap);
        for (u32 i = 0; i < x.n; ++i) {
            reads(t, seq, (Slot){x.y.heap, x.y.index + i});
            if (d)
                writes(t, seq, d, x.x.index + i);
        }
    }
    model_copy(w);
    u32 *p = emit(t, D_COPY, seq, NULL, 16 + (nd + ns) * 16);
    memcpy(p, w, 12);
    u64 *to = (u64 *)(p + 4), *from = to + nd;
    u32 *nto = (u32 *)(from + ns), *nfrom = nto + nd;
    for (u32 i = 0; i < nd; ++i)
        to[i] = cpu_of(r[i].at), nto[i] = r[i].count;
    for (u32 i = 0; i < ns; ++i)
        from[i] = cpu_of(r[nd + i].at), nfrom[i] = r[nd + i].count;
}

static void queue_op(u32 t, const Event *e, const u32 *w, const u32 *segment_of_list) {
    u32 seq = e->seq;
    after(t, last_queue);
    switch (e->op) {
    case Q_EXECUTE: {
        for (u32 i = 0; i < head.threads && i < 256; ++i)
            after(t, threads[i].last_view);
        u32 n = 0;
        for (u32 i = 0; i < w[0]; ++i)
            if (entry_of(w[i + 1]) && segment_of_list[w[i + 1]])
                after(t, entry_of(w[i + 1])->touched);
        void *q = pointer(e->obj);
        u64 *p = emit(t, Q_EXECUTE, seq, q ? q : main_queue, 8 + w[0] * 8);
        for (u32 i = 0; i < w[0]; ++i) {
            Entry *l = entry_of(w[i + 1]);
            if (!l || !segment_of_list[l->id]) {
                ++missing;
                continue;
            }
            p[++n] = (u64)l->ptr;
            l->touched = seq;
            for (u32 k = 0; k < l->turn_count; k += 3) {
                Entry *r = entry_of(l->turns[k]);
                if (!r || r->res->swap || r->res->desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER)
                    continue;
                if (!r->turns) {
                    r->turns = take(r->res->subs * 4);
                    memcpy(r->turns, r->states, r->res->subs * 4);
                }
                for (u32 s = 0; s < r->res->subs; ++s)
                    if (l->turns[k + 1] == ~0u || l->turns[k + 1] == s)
                        r->turns[s] = l->turns[k + 2];
            }
        }
        p[0] = n;
        break;
    }
    case Q_SIGNAL: case Q_WAIT: {
        const Point *s = (const Point *)w;
        Entry *f = entry_of(s->fence);
        if (!f || (e->op == Q_WAIT && s->value > f->start + f->span))
            return;
        if (e->op == Q_SIGNAL && s->value > f->last)
            f->last = s->value;
        void *q = pointer(e->obj);
        *(Step *)emit(t, e->op, seq, q ? q : main_queue, sizeof(Step)) = (Step){f, s->value};
        break;
    }
    case F_SIGNAL: {
        Entry *f = entry_of(e->obj);
        if (!f)
            return;
        u64 v = *(const u64 *)w;
        if (v > f->last)
            f->last = v;
        *(Step *)emit(t, F_SIGNAL, seq, f->ptr, sizeof(Step)) = (Step){f, v};
        break;
    }
    case M_WRITE: case M_EXPECT: {
        const Chunk *c = (const Chunk *)w;
        Entry *r = entry_of(e->obj);
        if (!r || !r->mapped)
            return;
        u64 *p = emit(t, e->op, seq, r, 24);
        u8 *bytes = NULL;
        if (c->data != ~0ull) {
            bytes = take(c->bytes);
            read_at(data, c->data, bytes, c->bytes);
        }
        p[0] = (u64)(r->mapped + c->offset), p[1] = (u64)bytes, p[2] = c->bytes;
        r->written = 1;
        break;
    }
    case Q_PRESENT:
        emit(t, Q_PRESENT, seq, swap, 0);
        break;
    }
    last_queue = seq;
}

static void build(void) {
    u32 count = 0, boundary = 0, end = ~0u;
    for (u64 at = 0; at < head.events_bytes; at += ((const Event *)(events + at))->bytes) {
        const Event *e = (const Event *)(events + at);
        if (!e->bytes)
            fail("bad event at", at);
        count = e->seq;
        if (e->op == X_BOUNDARY)
            boundary = e->seq;
        if (e->op == X_END)
            end = e->seq;
    }
    thread_of = take((count + 1) * 2);
    op_of = take((count + 1) * 8);
    threads = take((head.threads + 1) * sizeof(Thread));
    // Which recordings run in the frame. A recording is named by the event
    // that opened it.
    u32 *open = take(entry_count * 4), *runs = take((count + 1) * 4), *inside = take((count + 1) * 4);
    u64 *room = take(257 * 8);
#define EACH(e)                                                                                                        \
    for (const Event *e = (const Event *)events; (const u8 *)e < events + head.events_bytes;                          \
         e = (const Event *)((const u8 *)e + e->bytes))
    EACH(e) {
        const u32 *w = (const u32 *)(e + 1);
        thread_of[e->seq] = e->thread;
        room[e->thread & 255] += e->bytes;
        if (e->op == L_RESET && e->obj < entry_count)
            open[e->obj] = e->seq;
        if (e->op < Q_EXECUTE && e->obj < entry_count)
            inside[e->seq] = open[e->obj];
        if (e->op == Q_EXECUTE && e->seq > boundary && e->seq < end)
            for (u32 i = 0; i < w[0]; ++i)
                if (w[i + 1] < entry_count)
                    runs[open[w[i + 1]]] = 1;
        if (e->op == L_BUNDLE && w[0] < entry_count) // Kept simple: any bundle counts.
            runs[open[w[0]]] = 1;
        // What the fences advance in one frame
        Entry *f = e->seq < boundary ? NULL
                   : e->op == Q_SIGNAL ? entry_of(((const Point *)w)->fence) : e->op == F_SIGNAL ? entry_of(e->obj) : NULL;
        u64 v = !f ? 0 : e->op == Q_SIGNAL ? ((const Point *)w)->value : *(const u64 *)w;
        if (f && v > f->start && v - f->start > f->span)
            f->span = v - f->start;
    }
    runs[0] = 0;
    prologue = boundary;
    for (u32 i = 1; i <= count; ++i)
        if (runs[i]) {
            if (i < prologue)
                prologue = i;
            break;
        }
    for (u32 i = 0; i < head.threads; ++i) {
        size_t n = room[i] * 6 + (4 << 20);
        threads[i].code = threads[i].end = take(n);
        threads[i].limit = threads[i].code + n;
    }
    // Descriptors as the frame finds them
    const HeapSlot *s = (const HeapSlot *)(frame + head.slots_at);
    for (u32 i = 0; i < head.slots; ++i) {
        Entry *h = entry_of(s[i].heap);
        if (h && s[i].index < h->count)
            h->views[s[i].index] = s[i].view;
    }
    EACH(e) {
        if (e->seq >= prologue)
            break;
        const SlotWrite *v = (const SlotWrite *)(e + 1);
        Entry *h = entry_of(e->obj);
        if (e->op == D_VIEW && h && v->index < h->count)
            h->views[v->index] = v->view;
        if (e->op == D_COPY)
            model_copy((const u32 *)v);
    }
    for (u32 i = 1; i < entry_count; ++i)
        for (u32 k = 0; entries[i].kind == K_DHEAP && k < entries[i].count; ++k)
            if (entries[i].views[k].kind) {
                Ready r = ready(&entries[i].views[k]);
                D3D12_CPU_DESCRIPTOR_HANDLE h = {entries[i].cpu + (u64)k * entries[i].step};
                apply(&r, h);
            }
    memset(open, 0, entry_count * 4);
    EACH(e) {
        const u32 *w = (const u32 *)(e + 1);
        u32 t = e->thread;
        if (e->op == X_BOUNDARY || e->op == X_END || e->seq > end)
            continue;
        if (serial)
            after(t, last_event);
        if (e->op == L_RESET && e->obj < entry_count)
            open[e->obj] = runs[e->seq] ? e->seq : 0;
        if (e->op < Q_EXECUTE) {
            Entry *l = entry_of(e->obj);
            if (!l || !runs[inside[e->seq]])
                continue;
            list_op(t, e, w, l);
        } else if (e->op == D_VIEW || e->op == D_COPY) {
            if (e->seq < prologue)
                continue;
            view_op(t, e, w);
            if (op_of[e->seq])
                threads[t].last_view = e->seq;
        } else if (e->seq > boundary) {
            Entry *o = entry_of(e->obj);
            if (e->op == A_RESET) {
                if (!o)
                    continue;
                after(t, o->touched);
                after(t, last_queue);
                if (!o->touched)
                    o->first_reset = 1;
                emit(t, A_RESET, e->seq, o, 0);
                o->touched = e->seq;
            } else if (e->op == F_SEEN) {
                u64 v = *(const u64 *)w;
                // A value that nobody signaled yet is not something to wait for here.
                if (o && v <= o->last)
                    *(Step *)emit(t, F_SEEN, e->seq, o->ptr, sizeof(Step)) = (Step){o, v};
            } else {
                queue_op(t, e, w, open);
            }
        }
        if (op_of[e->seq])
            last_event = e->seq, ++program_events;
    }
    for (u32 i = 0; i < head.threads; ++i)
        emit(i, X_HALT, 0, NULL, 0);
}
