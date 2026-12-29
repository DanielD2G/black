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
enum { SAVED12 = 1, DRAWN12 = 2, COMPILED12 = 4 };

typedef struct {
    uint64_t key[2];
    uint32_t shard, state;
} Indexed12;

typedef struct {
    VkPipelineCache cache;
    uint64_t used;
    uint32_t id, users, unsaved;
    int open, restored, busy;
    uint32_t incoming; // During eviction both ids belong to this slot.
} Shard12;

typedef struct Store12 {
    Stored12 *buckets[STORE_BUCKETS12];
    Shard12 shards[OPEN_SHARDS12];
    uint64_t clock;
    Indexed12 *index;
    uint32_t *chains, heads[STORE_BUCKETS12]; // one-based positions in index
    uint32_t count, capacity, first, current, filled; // first: of this run
    int persistent, changed; // changed: the index names more pipelines as drawn
    uint32_t loaded; // The entries of earlier runs, before this run's contiguous shards.
    pthread_mutex_t lock;
    pthread_cond_t ready;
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
    // The recorder is the sole producer. An idle compiler may already be
    // checkpointing the device when we publish its first cold pipeline.
    Store12 *store = atomic_load_explicit(&g->store12, memory_order_acquire);
    if (!store) {
        Store12 *s = calloc(1, sizeof(*s));
        if (!s || pthread_mutex_init(&s->lock, NULL)) {
            free(s);
            free(item);
            return NULL;
        }
        if (pthread_cond_init(&s->ready, NULL)) {
            pthread_mutex_destroy(&s->lock);
            free(s);
            free(item);
            return NULL;
        }
        s->persistent = pipelines_persist12();
        if (s->persistent)
            load_index12(g, s);
        store = s;
        atomic_store_explicit(&g->store12, store, memory_order_release);
    }
    Stored12 **bucket = &store->buckets[item->hash % STORE_BUCKETS12], *s = *bucket;
    while (s && (s->hash != item->hash || s->bytes != item->bytes || s->words != item->words ||
                 memcmp(s->data, item->data, s->bytes)))
        s = s->next;
    atomic_fetch_add(&ledger.shaders_asked, item->bytes);
    if (s) {
        free(item);
        return s;
    }
    atomic_fetch_add(&ledger.shaders, 1);
    atomic_fetch_add(&ledger.shaders_kept, item->bytes);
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
    s->loaded = s->count;
    if (g->pipeline_stats12)
        fprintf(stderr, "compat pso12-store seed=%02x%02x%02x%02x pipelines=%u shards=%u\n", g->cache_seed12[0],
                g->cache_seed12[1], g->cache_seed12[2], g->cache_seed12[3], s->count, s->current);
#else
    (void)g;
    (void)s;
#endif
}

// Called by the single checkpoint worker, then at shutdown after it joined.
// A concurrent append or draw belongs to the next checkpoint.
static void save_index12(Gpu *g, Store12 *s) {
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
    const uint32_t head[2] = {INDEX_MAGIC12, 0};
    pthread_mutex_lock(&s->lock);
    uint32_t count = s->changed && s->persistent ? s->count : 0;
    pthread_mutex_unlock(&s->lock);
    if (!count)
        return;
    uint8_t *data = malloc(sizeof(head) + count * sizeof(Indexed12));
    if (!data)
        return;
    memcpy(data, head, sizeof(head));
    pthread_mutex_lock(&s->lock);
    memcpy(data + sizeof(head), s->index, count * sizeof(Indexed12));
    s->changed = count != s->count;
    pthread_mutex_unlock(&s->lock);
    Indexed12 *items = (Indexed12 *)(data + sizeof(head));
    size_t saved = 0;
    for (uint32_t i = 0; i < count; ++i)
        if (items[i].state & SAVED12)
            items[saved++] = items[i];
    CacheKey12 key = shard_key12(g, UINT32_MAX);
    if (!black_cache_write12(&key, data, sizeof(head) + saved * sizeof(Indexed12))) {
        pthread_mutex_lock(&s->lock);
        s->changed = 1;
        pthread_mutex_unlock(&s->lock);
    }
    free(data);
#else
    (void)g;
    (void)s;
#endif
}

// Called with the slot reserved and the mutex released. No user can touch
// this cache. A failed write must not publish its entries in the disk index.
static int save_cold12(Gpu *g, Store12 *s, const Shard12 *shard, int evicting) {
    if (!shard->unsaved || !s->persistent)
        return 0;
    int saved = save_shard12(g, shard->cache, shard->id + 1);
    if (!saved && !evicting)
        return 0; // A later checkpoint can retry this live cache.
    if (shard->id >= s->first) {
        uint32_t begin = s->loaded + (shard->id - s->first) * SHARD_ENTRIES12;
        pthread_mutex_lock(&s->lock);
        for (uint32_t i = begin; i < s->count && s->index[i].shard == shard->id; ++i)
            if (s->index[i].state & COMPILED12)
                s->index[i].state = (s->index[i].state & DRAWN12) | (saved ? SAVED12 : 0);
        s->changed = 1;
        pthread_mutex_unlock(&s->lock);
    }
    return saved;
}

// An earlier run left a pipeline with SAVED12 in a cache: its first bind can
// wait. With DRAWN12 something was drawn with it, and probably will be again.
static uint32_t indexed12(Gpu *g, const uint64_t key[2]) {
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
    pthread_mutex_lock(&s->lock);
    const Indexed12 *entry = find_index12(s, key);
    const uint32_t state = entry ? entry->state : 0;
    pthread_mutex_unlock(&s->lock);
    return state;
}

static void drawn12(Gpu *g, const uint64_t key[2]) {
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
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
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
    pthread_mutex_lock(&s->lock);
    for (;;) {
        const Indexed12 *entry = find_index12(s, key);
        int rotate = !entry && s->filled == SHARD_ENTRIES12 && s->persistent;
        uint32_t id = entry ? entry->shard : s->current + rotate;
        Shard12 *out = NULL, *oldest = NULL;
        int waiting = 0;
        for (unsigned i = 0; i < OPEN_SHARDS12; ++i) {
            Shard12 *at = &s->shards[i];
            if (at->busy) {
                if (at->incoming == id || (at->open && at->id == id))
                    waiting = 1;
            } else if (at->open && at->id == id) {
                out = at;
                break;
            } else if (!at->users && (!oldest || at->used < oldest->used)) {
                oldest = at;
            }
        }
        if (waiting || (!out && !oldest)) {
            pthread_cond_wait(&s->ready, &s->lock);
            continue;
        }
        *known = entry && (entry->state & (COMPILED12 | SAVED12));
        if (rotate) {
            s->current = id;
            s->filled = 0;
        }
        if (!entry && add_index12(s, key, id))
            ++s->filled;
        if (!out) {
            out = oldest;
            out->busy = 1;
            out->incoming = id;
            pthread_mutex_unlock(&s->lock);
            if (out->open) {
                save_cold12(g, s, out, 1);
                vkDestroyPipelineCache(g->device, out->cache, NULL);
            }
            Shard12 next = {.id = id, .open = 1};
            next.cache = open_shard12(g, id + 1, &next.restored);
            pthread_mutex_lock(&s->lock);
            *known &= next.restored;
            *out = next;
            pthread_cond_broadcast(&s->ready);
        }
        if (id < s->first && !out->restored)
            *known = 0;
        ++out->users;
        out->used = ++s->clock;
        pthread_mutex_unlock(&s->lock);
        return out;
    }
}

static void release_cold12(Gpu *g, Shard12 *shard, const uint64_t *added) {
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
    pthread_mutex_lock(&s->lock);
    if (added) {
        ++shard->unsaved;
        Indexed12 *entry = find_index12(s, added);
        if (entry && !(entry->state & SAVED12))
            entry->state |= COMPILED12;
    }
    if (!--shard->users)
        pthread_cond_signal(&s->ready);
    pthread_mutex_unlock(&s->lock);
}

static void checkpoint_cold12(Gpu *g) {
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
    if (!s || !s->persistent)
        return;
    pthread_mutex_lock(&s->lock);
    for (unsigned i = 0; i < OPEN_SHARDS12; ++i) {
        Shard12 *at = &s->shards[i];
        if (at->busy || at->users || !at->unsaved)
            continue;
        at->busy = 1;
        at->incoming = at->id;
        pthread_mutex_unlock(&s->lock);
        int saved = save_cold12(g, s, at, 0);
        pthread_mutex_lock(&s->lock);
        if (saved)
            at->unsaved = 0;
        at->busy = 0;
        pthread_cond_broadcast(&s->ready);
    }
    pthread_mutex_unlock(&s->lock);
    save_index12(g, s);
}

static void free_store12(Gpu *g) {
    Store12 *s = atomic_load_explicit(&g->store12, memory_order_acquire);
    if (!s)
        return;
    checkpoint_cold12(g);
    for (unsigned i = 0; i < OPEN_SHARDS12; ++i)
        if (s->shards[i].open)
            vkDestroyPipelineCache(g->device, s->shards[i].cache, NULL);
    pthread_cond_destroy(&s->ready);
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
