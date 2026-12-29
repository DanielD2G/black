// What the recorder knows of the device at any time: the live objects with
// the call that made them, the contents of every descriptor heap and the
// states of the textures. Kept from the creation of the device, because a
// frame uses objects that are minutes older than itself.
#pragma once
#include "format.h"

typedef u64(WINAPI *Host)(u64 op, u64 a, const void *b, u64 c);
static Host host;
static CRITICAL_SECTION lock;
static volatile LONG armed; // 1: recording the lists before the frame, 2: the frame
static u32 whole, lost, unsupported;
static HANDLE heap;

enum { F_BLOBS, F_EVENTS, F_DATA, F_FRAME, F_REPORT };

static void say(const char *text) {
    OutputDebugStringA(text);
    u32 n = 0;
    while (text[n])
        ++n;
    host(1, F_REPORT, text, n);
}

static void say_number(const char *text, u64 v) {
    char out[128];
    u32 n = 0;
    while (text[n] && n < 90)
        out[n] = text[n], ++n;
    char digits[24];
    u32 d = 0;
    do
        digits[d++] = '0' + v % 10;
    while (v /= 10);
    while (d)
        out[n++] = digits[--d];
    out[n++] = '\n';
    out[n] = 0;
    say(out);
}

static void *take(size_t n) {
    void *p = HeapAlloc(heap, HEAP_ZERO_MEMORY, n);
    if (!p) {
        say("frame12: out of memory\n");
        ExitProcess(0xf12);
    }
    return p;
}

static void give(void *p) {
    if (p)
        HeapFree(heap, 0, p);
}

typedef struct {
    uint8_t *p;
    size_t n, room;
} Bytes;

static void *grow(Bytes *b, size_t n) {
    if (b->n + n > b->room) {
        size_t room = b->room ? b->room * 2 : 256;
        while (room < b->n + n)
            room *= 2;
        uint8_t *p = take(room);
        memcpy(p, b->p, b->n);
        give(b->p);
        b->p = p;
        b->room = room;
    }
    void *at = b->p + b->n;
    b->n += n;
    return at;
}

static void put(Bytes *b, const void *p, size_t n) {
    memcpy(grow(b, n), p, n);
}

typedef struct Obj {
    void *ptr;
    u32 id, kind, dead, used;
    Bytes made; // The payload of its Object record.
    // Buffers and textures
    Resource12 res;
    u32 *states, *start; // Now, and when the frame starts
    u64 activated, size;
    uint8_t *mapped;
    // Descriptor heaps
    D3D12_DESCRIPTOR_HEAP_DESC dheap;
    u64 cpu, gpu;
    View *views;
    // Lists
    Bytes barriers;
    u32 reset; // The event that started its recording
    // Pipelines and signatures
    u32 root;
    // Fences
    u64 seen;
    struct Obj *next;
} Obj;

static Obj **objects;
static u32 object_count, object_room;
static Obj *table[1 << 14];
// Heaps by CPU address. Games make thousands of small ones, and look one up for every descriptor.
static Obj *dheaps[1 << 14];
static u32 dheap_count;
static u32 steps[4]; // Descriptor sizes

static u32 bucket(const void *p) {
    return (u32)((uintptr_t)p >> 4) * 2654435761u >> 18;
}

static Obj *find(const void *p) {
    if (!p)
        return NULL;
    for (Obj *o = table[bucket(p)]; o; o = o->next)
        if (o->ptr == p)
            return o;
    return NULL;
}

static void drop(Obj *o);

// The caller holds the lock.
static Obj *add(void *p, Kind kind) {
    Obj *o = find(p);
    if (o)
        drop(o);
    o = take(sizeof(*o));
    if (object_count + 1 >= object_room) {
        u32 room = object_room ? object_room * 2 : 4096;
        Obj **all = take(room * sizeof(*all));
        if (objects)
            memcpy(all, objects, object_room * sizeof(*all));
        give(objects);
        objects = all;
        object_room = room;
    }
    o->ptr = p;
    o->kind = kind;
    o->id = ++object_count;
    objects[o->id] = o;
    o->next = table[bucket(p)];
    table[bucket(p)] = o;
    return o;
}

static void discard(Obj *o) {
    if (o->views)
        VirtualFree(o->views, 0, MEM_RELEASE);
    give(o->states);
    give(o->start);
    give(o->made.p);
    give(o->barriers.p);
    objects[o->id] = NULL;
    give(o);
}

static void drop(Obj *o) {
    for (Obj **at = &table[bucket(o->ptr)]; *at; at = &(*at)->next)
        if (*at == o) {
            *at = o->next;
            break;
        }
    if (o->kind == K_DHEAP)
        for (u32 i = 0; i < dheap_count; ++i)
            if (dheaps[i] == o) {
                memmove(dheaps + i, dheaps + i + 1, (--dheap_count - i) * sizeof(*dheaps));
                break;
            }
    o->dead = 1;
    // The frame may still name it, and pipelines outlive their root signature.
    if (!armed && o->kind != K_ROOT)
        discard(o);
}

// Shader code repeats between pipelines. Each distinct block is stored once.
typedef struct {
    u64 hash, at;
} Known;
static Known *known;
static u32 known_room, known_count;
static u64 blob_end;

static u64 digest(const uint8_t *p, size_t n) {
    u64 h = 0x9e3779b97f4a7c15 ^ n;
    size_t i = 0;
    for (; i + 8 <= n; i += 8) {
        u64 v;
        memcpy(&v, p + i, 8);
        h = (h ^ v) * 0xff51afd7ed558ccd;
        h ^= h >> 32;
    }
    for (; i < n; ++i)
        h = (h ^ p[i]) * 0x100000001b3;
    h ^= h >> 29;
    return h ? h : 1;
}

static const int restoring = 0;

static void blob(const void **p, size_t n) {
    u64 h = digest(*p, n);
    if (known_count * 2 >= known_room) {
        u32 room = known_room ? known_room * 2 : 8192;
        Known *all = take(room * sizeof(*all));
        for (u32 i = 0; i < known_room; ++i)
            if (known[i].hash) {
                u32 k = (u32)known[i].hash & (room - 1);
                while (all[k].hash)
                    k = (k + 1) & (room - 1);
                all[k] = known[i];
            }
        give(known);
        known = all;
        known_room = room;
    }
    u32 k = (u32)h & (known_room - 1);
    while (known[k].hash && known[k].hash != h)
        k = (k + 1) & (known_room - 1);
    if (!known[k].hash) {
        static const u64 zero[2];
        if (!blob_end) {
            host(1, F_BLOBS, zero, 16);
            blob_end = 16;
        }
        known[k].hash = h;
        known[k].at = blob_end;
        ++known_count;
        host(1, F_BLOBS, *p, n);
        blob_end += n;
        if (blob_end & 7) {
            u64 pad = 8 - (blob_end & 7);
            host(1, F_BLOBS, zero, pad);
            blob_end += pad;
        }
    }
    *p = (const void *)known[k].at;
}

static void object(void **p, Kind kind) {
    (void)kind;
    Obj *o = find(*p);
    *p = (void *)(uintptr_t)(o ? o->id : 0);
}

// Events
static Bytes events;
static u64 event_bytes;
static u32 sequence, threads[256], thread_count;

static u32 thread_index(void) {
    u32 id = GetCurrentThreadId();
    for (u32 i = 0; i < thread_count; ++i)
        if (threads[i] == id)
            return i;
    if (thread_count == 256)
        return 255;
    threads[thread_count] = id;
    return thread_count++;
}

static void flush_events(void) {
    if (events.n)
        host(1, F_EVENTS, events.p, events.n);
    event_bytes += events.n;
    events.n = 0;
}

static void *event(u32 op, u32 obj, size_t bytes) {
    size_t n = (sizeof(Event) + bytes + 7) & ~(size_t)7;
    if (events.n > 4 << 20)
        flush_events();
    Event *e = grow(&events, n);
    memset(e, 0, n);
    *e = (Event){op, thread_index(), n, obj, ++sequence};
    return e + 1;
}

// The caller holds the lock and checked that there is room.
static void add_dheap(Obj *o) {
    u32 i = dheap_count++;
    for (; i && dheaps[i - 1]->cpu > o->cpu; --i)
        dheaps[i] = dheaps[i - 1];
    dheaps[i] = o;
}

static int in_heap(const Obj *o, u64 base, u64 h) {
    return base && h >= base && h < base + (u64)steps[o->dheap.Type] * o->dheap.NumDescriptors;
}

// The heap and the index of a descriptor handle.
static Slot slot_of(u64 h, int gpu) {
    Obj *found = NULL;
    if (h && gpu) {
        for (u32 i = 0; i < dheap_count && !found; ++i)
            if (in_heap(dheaps[i], dheaps[i]->gpu, h))
                found = dheaps[i];
    } else if (h) {
        u32 low = 0, high = dheap_count;
        while (low < high) {
            u32 middle = (low + high) / 2;
            if (dheaps[middle]->cpu <= h)
                low = middle + 1;
            else
                high = middle;
        }
        if (low && in_heap(dheaps[low - 1], dheaps[low - 1]->cpu, h))
            found = dheaps[low - 1];
    }
    if (!found)
        return (Slot){0, 0};
    return (Slot){found->id, (u32)((h - (gpu ? found->gpu : found->cpu)) / steps[found->dheap.Type])};
}

// Buffers by address. Aliases share addresses, any live one that covers the
// range gives the same memory back.
static Obj *buffers[1 << 15];
static u32 buffer_count;

static void add_buffer(Obj *o) {
    if (!o->res.address || buffer_count == sizeof(buffers) / sizeof(*buffers))
        return;
    u32 i = buffer_count++;
    for (; i && buffers[i - 1]->res.address > o->res.address; --i)
        buffers[i] = buffers[i - 1];
    buffers[i] = o;
}

static void drop_buffer(Obj *o) {
    for (u32 i = 0; i < buffer_count; ++i)
        if (buffers[i] == o) {
            memmove(buffers + i, buffers + i + 1, (--buffer_count - i) * sizeof(*buffers));
            return;
        }
}

static Address address_of(u64 va) {
    u32 lo = 0, hi = buffer_count;
    while (lo < hi) {
        u32 mid = (lo + hi) / 2;
        if (buffers[mid]->res.address <= va)
            lo = mid + 1;
        else
            hi = mid;
    }
    for (u32 n = 0; va && lo && n < 4096; ++n) {
        Obj *o = buffers[--lo];
        if (va - o->res.address < o->res.desc.Width) {
            o->used = 1;
            return (Address){o->id, 0, va - o->res.address};
        }
    }
    return (Address){0, 0, va};
}
