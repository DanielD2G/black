#pragma once
#include <pthread.h>
// A game can create ten thousand pipelines and draw with a few hundred. Past
// KEEP_PIPELINES12, a pipeline retains only its SPIR-V in a compact form. The
// compiler still builds it ahead of time, which fills a driver cache on disk,
// and the first bind builds it again from there. The caches are numbered in
// the order they fill, so pipelines created together load together, and an
// index of what they hold saves a later run from building any of it ahead.
enum { STORE_BUCKETS12 = 4096, SHARD_ENTRIES12 = 64, OPEN_SHARDS12 = 12, INDEX_MAGIC12 = 0x32786964 };

typedef struct Stored12 {
    struct Stored12 *next;
    uint64_t hash;
    size_t words, bytes;
    uint8_t data[];
} Stored12;

// What the index knows of a pipeline besides its cache.
enum { SAVED12 = 1, DRAWN12 = 2 };

typedef struct {
    uint64_t key[2];
    uint32_t shard, state;
} Indexed12;

typedef struct {
    VkPipelineCache cache;
    uint64_t used;
    uint32_t id, users, unsaved;
    int open, restored;
} Shard12;

typedef struct Store12 {
    Stored12 *buckets[STORE_BUCKETS12];
    Shard12 shards[OPEN_SHARDS12];
    uint64_t clock;
    Indexed12 *index;
    uint32_t *chains, heads[STORE_BUCKETS12]; // one-based positions in index
    uint32_t count, capacity, first, current, filled; // first: of this run
    int persistent, changed; // changed: the index names more pipelines as drawn
    pthread_mutex_t lock;
} Store12;

static size_t put_word12(uint8_t *out, uint32_t value) {
    size_t n = 0;
    for (; value > 127; value >>= 7)
        out[n++] = (uint8_t)(value | 128);
    out[n++] = (uint8_t)value;
    return n;
}

static uint32_t get_word12(const uint8_t **in) {
    uint32_t value = 0;
    for (unsigned shift = 0;; shift += 7) {
        uint8_t byte = *(*in)++;
        value |= (uint32_t)(byte & 127) << shift;
        if (byte < 128)
            return value;
    }
}

// Most operands are small. Rotating a word brings the opcode of an
// instruction down, and leaves its length in the low bits.
static size_t pack_words12(uint8_t *out, const uint32_t *words, size_t count) {
    size_t n = 0, next = 5;
    for (size_t i = 0; i < count; ++i) {
        uint32_t w = words[i];
        if (i == next) {
            uint32_t length = w >> 16;
            next += length ? length : 1;
            w = (w & 65535) << 5 | (length < 31 ? length : 31);
            n += put_word12(out + n, w);
            if (length >= 31)
                n += put_word12(out + n, length);
        } else {
            n += put_word12(out + n, w);
        }
    }
    return n;
}

static void unpack_words12(uint32_t *words, const uint8_t *in, size_t count) {
    size_t next = 5;
    for (size_t i = 0; i < count; ++i) {
        uint32_t w = get_word12(&in);
        if (i == next) {
            uint32_t length = w & 31;
            if (length == 31)
                length = get_word12(&in);
            next += length ? length : 1;
            w = length << 16 | w >> 5;
        }
        words[i] = w;
    }
}

static void load_index12(Gpu *g, Store12 *s);

// Takes a time that depends on the shader, but neither the device nor the store.
static Stored12 *pack_module12(const uint32_t *words, size_t bytes) {
    size_t count = bytes / sizeof(*words);
    // At most five bytes a word, and three more for a long instruction.
    Stored12 *s = malloc(sizeof(*s) + count * 8 + 8);
    if (!s)
        return NULL;
    const size_t n = pack_words12(s->data, words, count);
    uint64_t hash = UINT64_C(0xcbf29ce484222325);
    for (size_t i = 0; i < n; i += sizeof(uint64_t)) {
        uint64_t part = 0;
        memcpy(&part, s->data + i, n - i < sizeof(part) ? n - i : sizeof(part));
        hash = (hash ^ part) * UINT64_C(0x100000001b3);
        hash ^= hash >> 32; // The bucket comes from the low bits.
    }
    *s = (Stored12){.hash = hash, .words = count, .bytes = n};
    Stored12 *exact = realloc(s, sizeof(*s) + n);
    return exact ? exact : s;
}

// Takes the module, and returns the equal one that came before if there is one.
static const Stored12 *store_module12(Gpu *g, Stored12 *item) {
    if (!item)
        return NULL;
    if (!g->store12) {
        Store12 *s = calloc(1, sizeof(*s));
        if (!s || pthread_mutex_init(&s->lock, NULL)) {
            free(s);
            free(item);
            return NULL;
        }
        s->persistent = pipelines_persist12();
        if (s->persistent)
            load_index12(g, s);
        g->store12 = s;
    }
    Stored12 **bucket = &g->store12->buckets[item->hash % STORE_BUCKETS12], *s = *bucket;
    while (s && (s->hash != item->hash || s->bytes != item->bytes || s->words != item->words ||
                 memcmp(s->data, item->data, s->bytes)))
        s = s->next;
    if (s) {
        free(item);
        return s;
    }
    item->next = *bucket;
    return *bucket = item;
}

static uint32_t *load_module12(const Stored12 *s) {
    uint32_t *words = malloc(s->words * sizeof(*words) + 1);
    if (words)
        unpack_words12(words, s->data, s->words);
    return words;
}

static Indexed12 *find_index12(Store12 *s, const uint64_t key[2]) {
    for (uint32_t at = s->heads[key[0] % STORE_BUCKETS12]; at; at = s->chains[at - 1])
        if (!memcmp(s->index[at - 1].key, key, sizeof(s->index[at - 1].key)))
            return &s->index[at - 1];
    return NULL;
}

static Indexed12 *add_index12(Store12 *s, const uint64_t key[2], uint32_t shard) {
    if (s->count == s->capacity) {
        uint32_t capacity = s->capacity ? 2 * s->capacity : 1024;
        Indexed12 *index = realloc(s->index, capacity * sizeof(*index));
        if (!index)
            return NULL;
        s->index = index;
        uint32_t *chains = realloc(s->chains, capacity * sizeof(*chains));
        if (!chains)
            return NULL;
        s->chains = chains;
        s->capacity = capacity;
    }
    Indexed12 *entry = &s->index[s->count];
    *entry = (Indexed12){{key[0], key[1]}, shard, 0};
    uint32_t *head = &s->heads[key[0] % STORE_BUCKETS12];
    s->chains[s->count++] = *head;
    *head = s->count;
    return entry;
}

static void load_index12(Gpu *g, Store12 *s) {
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
    size_t bytes = 0;
    CacheKey12 key = shard_key12(g, UINT32_MAX);
    uint8_t *data = black_cache_read12(&key, &bytes);
    uint32_t head[2];
    if (data && bytes >= sizeof(head) && !((bytes - sizeof(head)) % sizeof(Indexed12))) {
        memcpy(head, data, sizeof(head));
        uint32_t count = (uint32_t)((bytes - sizeof(head)) / sizeof(Indexed12));
        for (uint32_t i = 0; head[0] == INDEX_MAGIC12 && i < count; ++i) {
            Indexed12 item;
            memcpy(&item, data + sizeof(head) + i * sizeof(item), sizeof(item));
            Indexed12 *entry = add_index12(s, item.key, item.shard);
            if (!entry)
                break;
            entry->state = item.state | SAVED12;
            // Never extend a cache of an earlier run.
            if (item.shard >= s->current)
                s->current = item.shard + 1;
        }
    }
    free(data);
    s->first = s->current;
    if (g->pipeline_stats12)
        fprintf(stderr, "compat pso12-store seed=%02x%02x%02x%02x pipelines=%u shards=%u\n", g->cache_seed12[0],
                g->cache_seed12[1], g->cache_seed12[2], g->cache_seed12[3], s->count, s->current);
#else
    (void)g;
    (void)s;
#endif
}

static void save_index12(Gpu *g, Store12 *s) {
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
    const uint32_t head[2] = {INDEX_MAGIC12, 0};
    uint8_t *data = malloc(sizeof(head) + s->count * sizeof(Indexed12));
    if (!data)
        return;
    memcpy(data, head, sizeof(head));
    size_t bytes = sizeof(head);
    s->changed = 0;
    for (uint32_t i = 0; i < s->count; ++i)
        if (s->index[i].state & SAVED12) {
            memcpy(data + bytes, &s->index[i], sizeof(Indexed12));
            bytes += sizeof(Indexed12);
        }
    CacheKey12 key = shard_key12(g, UINT32_MAX);
    black_cache_write12(&key, data, bytes);
    free(data);
#else
    (void)g;
    (void)s;
#endif
}

// The index names a pipeline only once the cache that holds it is on disk.
static void save_cold12(Gpu *g, Store12 *s, Shard12 *shard) {
    shard->unsaved = 0;
    if (!s->persistent || !save_shard12(g, shard->cache, shard->id + 1))
        return;
    for (uint32_t i = 0; i < s->count; ++i)
        s->index[i].state |= s->index[i].shard == shard->id ? SAVED12 : 0;
    save_index12(g, s);
}

static void close_cold12(Gpu *g, Store12 *s, Shard12 *shard) {
    if (shard->open && shard->unsaved)
        save_cold12(g, s, shard);
    if (shard->open)
        vkDestroyPipelineCache(g->device, shard->cache, NULL);
    *shard = (Shard12){0};
}

// An earlier run left a pipeline with SAVED12 in a cache: its first bind can
// wait. With DRAWN12 something was drawn with it, and probably will be again.
static uint32_t indexed12(Gpu *g, const uint64_t key[2]) {
    Store12 *s = g->store12;
    pthread_mutex_lock(&s->lock);
    const Indexed12 *entry = find_index12(s, key);
    const uint32_t state = entry ? entry->state : 0;
    pthread_mutex_unlock(&s->lock);
    return state;
}

static void drawn12(Gpu *g, const uint64_t key[2]) {
    Store12 *s = g->store12;
    pthread_mutex_lock(&s->lock);
    Indexed12 *entry = find_index12(s, key);
    if (entry && !(entry->state & DRAWN12)) {
        entry->state |= DRAWN12;
        s->changed = 1;
    }
    pthread_mutex_unlock(&s->lock);
}

// Borrow the cache that holds a pipeline, or the one being filled. At most two
// compiler threads and the recording one hold a cache at a time.
static Shard12 *acquire_cold12(Gpu *g, const uint64_t key[2], int *known) {
    Store12 *s = g->store12;
    pthread_mutex_lock(&s->lock);
    const Indexed12 *entry = find_index12(s, key);
    *known = !!entry;
    uint32_t id = entry ? entry->shard : s->current;
    if (!entry && s->filled == SHARD_ENTRIES12 && s->persistent) {
        id = ++s->current;
        s->filled = 0;
    }
    if (!entry && add_index12(s, key, id))
        ++s->filled;
    Shard12 *out = NULL, *oldest = NULL;
    for (unsigned i = 0; i < OPEN_SHARDS12 && !out; ++i) {
        Shard12 *at = &s->shards[i];
        if (at->open && at->id == id)
            out = at;
        else if (!at->users && (!oldest || at->used < oldest->used))
            oldest = at;
    }
    if (!out) {
        out = oldest;
        close_cold12(g, s, out);
        out->id = id;
        out->open = 1;
        out->cache = open_shard12(g, id + 1, &out->restored);
    }
    // A cache of an earlier run can be missing from the disk.
    *known &= out->restored || id >= s->first;
    ++out->users;
    out->used = ++s->clock;
    pthread_mutex_unlock(&s->lock);
    return out;
}

static void release_cold12(Gpu *g, Shard12 *shard, int added) {
    Store12 *s = g->store12;
    pthread_mutex_lock(&s->lock);
    shard->unsaved += !!added;
    if (!--shard->users && shard->unsaved && shard->id >= s->first && shard->id != s->current)
        save_cold12(g, s, shard);
    pthread_mutex_unlock(&s->lock);
}

static void checkpoint_cold12(Gpu *g) {
    Store12 *s = g->store12;
    if (!s)
        return;
    pthread_mutex_lock(&s->lock);
    for (unsigned i = 0; i < OPEN_SHARDS12; ++i)
        if (s->shards[i].unsaved && !s->shards[i].users)
            save_cold12(g, s, &s->shards[i]);
    if (s->changed && s->persistent)
        save_index12(g, s);
    pthread_mutex_unlock(&s->lock);
}

static void free_store12(Gpu *g) {
    Store12 *s = g->store12;
    if (!s)
        return;
    for (unsigned i = 0; i < OPEN_SHARDS12; ++i)
        close_cold12(g, s, &s->shards[i]);
    if (s->changed && s->persistent)
        save_index12(g, s);
    free(s->index);
    free(s->chains);
    for (unsigned i = 0; i < STORE_BUCKETS12; ++i)
        for (Stored12 *item = s->buckets[i], *next; item; item = next) {
            next = item->next;
            free(item);
        }
    pthread_mutex_destroy(&s->lock);
    free(s);
    g->store12 = NULL;
}

// Survives a round trip, including an instruction longer than 31 words.
int black_test_store12(const uint32_t *words, size_t count, size_t *packed) {
    uint8_t *data = malloc(count * 8 + 8);
    uint32_t *back = malloc(count * sizeof(*back) + 1);
    int same = 0;
    if (data && back) {
        *packed = pack_words12(data, words, count);
        unpack_words12(back, data, count);
        same = !memcmp(words, back, count * sizeof(*back));
    }
    free(data);
    free(back);
    return same;
}
