#pragma once
#include <pthread.h>
#ifdef __ANDROID__
#include <malloc.h>
#endif

// Where the memory goes, for BLACK_MEMORY_STATS=1: what each function of ours
// asked of the device, what the driver holds for each kind of object, which
// covers what it needs for itself, and what malloc serves to both.
enum { LEDGER_FIXED, LEDGER_INDEXED, LEDGER_HEAP, LEDGER_POOLS }; // Who owns a descriptor pool.
enum { LEDGER_ROWS = 32, LEDGER_KINDS = 32, LEDGER_STEP = 64 << 20 };

typedef struct { uint64_t id; int64_t bytes; uint32_t kind, users; } LedgerObject;

static struct {
    pthread_mutex_t lock;
    struct { const char *who; int64_t bytes; uint32_t count; } rows[LEDGER_ROWS];
    struct { VkDeviceMemory memory; VkDeviceSize size; uint32_t row; } *live;
    uint32_t count, capacity;
    int64_t bytes, told;
    _Atomic int64_t driver[LEDGER_KINDS], held, held_told;
    // What the driver holds, by its id. Nothing else happens under this lock, as
    // the driver may have locks of its own when it reports.
    pthread_mutex_t objects_lock;
    LedgerObject *objects;
    uint32_t objects_used, objects_size; // A power of two.
    // The shaders that store12.h keeps, and what they would take without looking for equal ones.
    _Atomic int64_t shaders, shaders_kept, shaders_asked;
    // The descriptor pools and what the driver took to create them.
    _Atomic int64_t pools[LEDGER_POOLS], pooled[LEDGER_POOLS];
} ledger = {.lock = PTHREAD_MUTEX_INITIALIZER, .objects_lock = PTHREAD_MUTEX_INITIALIZER};

static int ledger_on(void) {
    static int on = -1;
    if (on < 0) {
        const char *v = getenv("BLACK_MEMORY_STATS");
        on = v && !strcmp(v, "1");
    }
    return on;
}

// With the lock held.
static void ledger_tell(void) {
    static const char *const kinds[LEDGER_KINDS] = {[3] = "device", [6] = "commands", [8] = "memory", [9] = "buffer",
        [10] = "image", [12] = "queries", [15] = "shader", [16] = "cache", [19] = "pipeline", [22] = "descriptors",
        [23] = "set", [25] = "pool"};
    char line[1024];
    int n = snprintf(line, sizeof(line), "compat gpu_memory asked_mb=%lld count=%u held_mb=%lld", (long long)(ledger.bytes >> 20),
                     ledger.count, (long long)(atomic_load(&ledger.held) >> 20));
#ifdef __ANDROID__
    struct mallinfo heap = mallinfo();
    n += snprintf(line + n, sizeof(line) - n, " malloc_mb=%zu mapped_mb=%zu", heap.uordblks >> 20, heap.hblkhd >> 20);
#endif
    if (atomic_load(&ledger.shaders))
        n += snprintf(line + n, sizeof(line) - n, " shaders=%lld shaders_mb=%.1f shaders_asked_mb=%.1f",
                      (long long)atomic_load(&ledger.shaders), atomic_load(&ledger.shaders_kept) / 1048576.0,
                      atomic_load(&ledger.shaders_asked) / 1048576.0);
    static const char *const pools[LEDGER_POOLS] = {"fixed", "indexed", "heap"};
    for (unsigned i = 0; i < LEDGER_POOLS; ++i)
        if (atomic_load(&ledger.pools[i]))
            n += snprintf(line + n, sizeof(line) - n, " pools_%s=%.1f/%lld", pools[i],
                          atomic_load(&ledger.pooled[i]) / 1048576.0, (long long)atomic_load(&ledger.pools[i]));
    for (unsigned i = 0; i < LEDGER_ROWS && ledger.rows[i].who && n < 900; ++i)
        if (ledger.rows[i].bytes)
            n += snprintf(line + n, sizeof(line) - n, " %s=%.1f/%u", ledger.rows[i].who, ledger.rows[i].bytes / 1048576.0, ledger.rows[i].count);
    for (unsigned i = 0; i < LEDGER_KINDS && n < 1000; ++i) {
        const int64_t bytes = atomic_load(&ledger.driver[i]);
        if (bytes >> 18)
            n += kinds[i] ? snprintf(line + n, sizeof(line) - n, " driver_%s=%.1f", kinds[i], bytes / 1048576.0) :
                            snprintf(line + n, sizeof(line) - n, " driver_%u=%.1f", i, bytes / 1048576.0);
    }
    fprintf(stderr, "%s\n", line);
#ifdef BLACK_SAMPLE_MALLOC
    black_malloc_report(0);
#endif
    ledger.told = ledger.bytes;
    atomic_store(&ledger.held_told, atomic_load(&ledger.held));
}

static int ledger_moved(int64_t now, int64_t told) { return now - told >= LEDGER_STEP || told - now >= LEDGER_STEP; }

// With the lock held.
static void ledger_look(void) {
    if (ledger_moved(ledger.bytes, ledger.told) || ledger_moved(atomic_load(&ledger.held), atomic_load(&ledger.held_told)))
        ledger_tell();
}

// The driver takes memory for itself without a call of ours, as when it builds shaders.
static void ledger_frame(void) {
    if (!ledger_on() || !ledger_moved(atomic_load(&ledger.held), atomic_load(&ledger.held_told)))
        return;
    pthread_mutex_lock(&ledger.lock);
    ledger_look();
    pthread_mutex_unlock(&ledger.lock);
}

static void ledger_add(VkDeviceMemory memory, VkDeviceSize size, const char *who) {
    if (!ledger_on())
        return;
    pthread_mutex_lock(&ledger.lock);
    unsigned row = 0;
    while (row < LEDGER_ROWS - 1 && ledger.rows[row].who && strcmp(ledger.rows[row].who, who))
        ++row;
    if (!ledger.rows[row].who)
        ledger.rows[row].who = who;
    if (ledger.count == ledger.capacity) {
        const uint32_t capacity = ledger.capacity ? ledger.capacity * 2 : 1024;
        void *live = realloc(ledger.live, capacity * sizeof(*ledger.live));
        if (!live) {
            pthread_mutex_unlock(&ledger.lock);
            return;
        }
        ledger.live = live;
        ledger.capacity = capacity;
    }
    ledger.live[ledger.count].memory = memory;
    ledger.live[ledger.count].size = size;
    ledger.live[ledger.count++].row = row;
    ledger.rows[row].bytes += size;
    ++ledger.rows[row].count;
    ledger.bytes += size;
    ledger_look();
    pthread_mutex_unlock(&ledger.lock);
}

static void ledger_remove(VkDeviceMemory memory) {
    if (!ledger_on())
        return;
    pthread_mutex_lock(&ledger.lock);
    for (uint32_t i = ledger.count; i-- > 0;)
        if (ledger.live[i].memory == memory) {
            const uint32_t row = ledger.live[i].row;
            ledger.rows[row].bytes -= ledger.live[i].size;
            --ledger.rows[row].count;
            ledger.bytes -= ledger.live[i].size;
            ledger.live[i] = ledger.live[--ledger.count];
            break;
        }
    ledger_look();
    pthread_mutex_unlock(&ledger.lock);
}

static uint32_t ledger_home(uint64_t id) { return (uint32_t)(id * UINT64_C(0x9e3779b97f4a7c15) >> 32) & (ledger.objects_size - 1); }

// The place of an object, or the empty one where it belongs.
static uint32_t ledger_place(uint64_t id) {
    uint32_t at = ledger_home(id);
    while (ledger.objects[at].users && ledger.objects[at].id != id)
        at = (at + 1) & (ledger.objects_size - 1);
    return at;
}

static int ledger_room(void) {
    if (ledger.objects && 2 * ledger.objects_used < ledger.objects_size)
        return 1;
    LedgerObject *old = ledger.objects;
    const uint32_t size = ledger.objects_size;
    LedgerObject *objects = calloc(size ? 2 * size : 4096, sizeof(*objects));
    if (!objects)
        return 0;
    ledger.objects = objects;
    ledger.objects_size = size ? 2 * size : 4096;
    for (uint32_t i = 0; i < size; ++i)
        if (old[i].users)
            ledger.objects[ledger_place(old[i].id)] = old[i];
    free(old);
    return 1;
}

static void ledger_drop(uint32_t at) {
    const uint32_t mask = ledger.objects_size - 1;
    for (uint32_t next = (at + 1) & mask; ledger.objects[next].users; next = (next + 1) & mask)
        if (((next - ledger_home(ledger.objects[next].id)) & mask) >= ((next - at) & mask)) {
            ledger.objects[at] = ledger.objects[next];
            at = next;
        }
    ledger.objects[at].users = 0;
    --ledger.objects_used;
}

// An object that is imported again takes no more memory. Its size is only told when it comes.
static int64_t ledger_object(uint64_t id, int comes, int64_t size, uint32_t *kind) {
    int64_t change = 0;
    pthread_mutex_lock(&ledger.objects_lock);
    if (comes && ledger_room()) {
        LedgerObject *o = &ledger.objects[ledger_place(id)];
        if (!o->users) {
            *o = (LedgerObject){.id = id, .bytes = size, .kind = *kind};
            ++ledger.objects_used;
            change = size;
        }
        ++o->users;
    } else if (!comes && ledger.objects) {
        const uint32_t at = ledger_place(id);
        LedgerObject *o = &ledger.objects[at];
        if (o->users == 1) {
            change = -o->bytes;
            *kind = o->kind;
            ledger_drop(at);
        } else if (o->users) {
            --o->users;
        }
    }
    pthread_mutex_unlock(&ledger.objects_lock);
    return change;
}

// The driver may call it from any thread and with locks of its own held.
static int64_t ledger_pooled(void) { return atomic_load(&ledger.driver[VK_OBJECT_TYPE_DESCRIPTOR_POOL]); }

// The driver reports what a pool takes before the call that creates it returns.
static void ledger_pool(unsigned kind, int64_t before) {
    atomic_fetch_add(&ledger.pools[kind], 1);
    atomic_fetch_add(&ledger.pooled[kind], ledger_pooled() - before);
}

static VKAPI_ATTR void VKAPI_CALL ledger_report(const VkDeviceMemoryReportCallbackDataEXT *r, void *user) {
    (void)user;
    const int in = r->type == VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT || r->type == VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT;
    const int out = r->type == VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT || r->type == VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT;
    if (!in && !out)
        return;
    uint32_t kind = (unsigned)r->objectType < LEDGER_KINDS ? (uint32_t)r->objectType : 0;
    const int64_t bytes = ledger_object(r->memoryObjectId, in, (int64_t)r->size, &kind);
    atomic_fetch_add(&ledger.driver[kind], bytes);
    atomic_fetch_add(&ledger.held, bytes);
}
