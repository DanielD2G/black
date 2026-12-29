// Work spread over hundreds of small functions, as in a game frame. No loop
// here is hot enough to be learned by heart: every object picks its methods
// from its class, and 256 classes share the same helpers.
#include "core.c"

struct entity;
typedef u32 (*method)(struct entity *, u32);
struct entity {
    method const *vtable;
    struct entity *next, *target;
    u32 state, hits, flags, salt;
    u32 slots[8];
};

#define EACH4(M, a) M(a##0) M(a##1) M(a##2) M(a##3)
#define EACH16(M, a) EACH4(M, a##0) EACH4(M, a##1) EACH4(M, a##2) EACH4(M, a##3)
#define EACH64(M) EACH16(M, 0) EACH16(M, 1) EACH16(M, 2) EACH16(M, 3)
#define EACH256(M) EACH64X(M, 0) EACH64X(M, 1) EACH64X(M, 2) EACH64X(M, 3)
#define EACH64X(M, a) EACH16(M, a##0) EACH16(M, a##1) EACH16(M, a##2) EACH16(M, a##3)
#define N(id) (0##id##u) // octal, unique per name

// 64 shared leaves. Each one is called from many places.
#define LEAF(id) static NOINLINE u32 leaf##id(struct entity *e, u32 x) { \
    u32 *p = e->slots + (x + N(id) & 7); \
    if (x & 1u << (N(id) & 15)) *p += x; else e->hits++; \
    return rot(x ^ *p, 1 + (N(id) & 7)) + e->salt; }
EACH64(LEAF)
#define NAME(id) leaf##id,
static const method leaves[] = {EACH64(NAME)};

#define LINK(id) static NOINLINE u32 link##id(struct entity *e, u32 x) { \
    struct entity *t = e->target; \
    if (t->flags & 1u << (N(id) & 7)) x = leaf##id(t, x + N(id)); \
    if (e->state > x) e->state -= x >> 3; else e->state += N(id); \
    return leaf##id(e, x) ^ t->state; }
EACH64(LINK)
#define LINKED(id) link##id,
static const method links[] = {EACH64(LINKED)};

// 256 classes with two methods each.
#define CLASS(id) \
static NOINLINE u32 check##id(struct entity *e, u32 x) { \
    return (e->flags + x) % (N(id) + 3) < 4 ? leaves[N(id) & 63](e, x) : e->slots[N(id) & 7] ^ x; } \
static NOINLINE u32 update##id(struct entity *e, u32 x) { \
    x += N(id); \
    if (e->next->vtable[1](e->next, x) & 3) x = links[N(id) >> 2](e, x); \
    if (x & 64) e->flags = rot(e->flags, 3) + x; \
    e->slots[x & 7] ^= x; \
    return links[(N(id) * 5) & 63](e, x) + 1; } \
static const method class##id[] = {update##id, check##id};
EACH256(CLASS)
#define TABLE(id) class##id,
static const method *const classes[] = {EACH256(TABLE)};

EXPORT u64 spread(void) {
    enum { COUNT = 1024 };
    static struct entity all[COUNT];
    u32 x = 7;
    for (u32 i = 0; i < COUNT; ++i) {
        struct entity *e = all + i;
        x = next(x);
        e->vtable = classes[x >> 9 & 255];
        e->next = all + (x >> 3 & COUNT - 1);
        e->target = all + (x >> 17 & COUNT - 1);
        e->state = x, e->hits = 0, e->flags = x >> 5, e->salt = i * 13;
        for (u32 j = 0; j < 8; ++j) e->slots[j] = x + j;
    }
    u32 h = 1;
    // One iteration updates one entity, in a different order on every pass.
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        struct entity *e = all + ((i * 167 ^ i >> 10) & COUNT - 1);
        h = rot(h, 5) ^ e->vtable[0](e, i ^ h);
    }
    return digest(all[3].slots, sizeof all[3].slots) ^ h;
}
