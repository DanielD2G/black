#pragma once

// Where the commands of a batch come from. A driver may give all the memory of a
// pool back when the pool is reset and ask for it again at once, on the thread
// that records. BLACK_COMMAND_POOL and BLACK_TRIAL12 choose among these ways.
enum { POOL_TRANSIENT12, POOL_KEPT12, POOL_BUFFER12, POOL_GATHER12, POOL_APART12, POOL_WAYS12 };

// Pools that wait for the other thread or come back from it. It wakes up for several.
enum { SPARES12 = 16, SPARES_WAKE12 = 4 };

typedef struct Cleaner12 {
    VkDevice device;
    pthread_t thread;
    pthread_mutex_t lock;
    pthread_cond_t work;
    Commands12 dirty[SPARES12], clean[SPARES12];
    unsigned dirty_count, clean_count, made;
    VkResult error;
    int stop;
} Cleaner12;

static unsigned pool_way12(void) {
    static int chosen = -1;
    if (chosen < 0) {
        static const char *const names[] = {"transient", "pool", "buffer", "gather", "apart"};
        const char *mode = getenv("BLACK_COMMAND_POOL");
        chosen = POOL_TRANSIENT12;
        for (unsigned i = 0; mode && i < POOL_WAYS12; ++i)
            if (!strcmp(mode, names[i]))
                chosen = i;
    }
    unsigned trial = trial_pool12();
    return trial && trial <= POOL_WAYS12 ? trial - 1 : (unsigned)chosen;
}

static VkResult pool_buffer12(VkDevice device, VkCommandPool pool, VkCommandBufferLevel level, VkCommandBuffer *out) {
    VkCommandBufferAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = pool, .level = level, .commandBufferCount = 1};
    return vkAllocateCommandBuffers(device, &info, out);
}

// A buffer beside the main one of the open batch. It lives as long as the pool.
static VkResult batch_buffer12(Gpu *g, VkCommandBufferLevel level, VkCommandBuffer *out) {
    g->commands12.shared = 1;
    return pool_buffer12(g->device, g->commands12.pool, level, out);
}

// The driver's thread may be recording in another buffer of the pool, so with it
// they are all there from the start.
static VkResult open_pool12(Gpu *g, unsigned way, Commands12 *c) {
    static const VkCommandPoolCreateFlags flags[POOL_WAYS12] = {
        [POOL_TRANSIENT12] = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT,
        [POOL_BUFFER12] = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT};
    *c = (Commands12){.way = way};
    VkCommandPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .queueFamilyIndex = g->adapter->family, .flags = flags[way]};
    CHECK(vkCreateCommandPool(g->device, &info, NULL, &c->pool));
    for (unsigned i = 0; i < (g->driver12 && way == POOL_GATHER12 ? GATHER12 : 1); ++i) {
        CHECK(pool_buffer12(g->device, c->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, &c->cmds[i]));
        CHECK(disguise12(g->driver12, &c->cmds[i]));
    }
    return VK_SUCCESS;
}

static void close_pool12(VkDevice device, Commands12 *c) {
    // Buffers that are not in disguise go with the pool, so nobody looks at them later.
    for (unsigned i = 0; i < GATHER12; ++i)
        drop_disguise12(c->cmds[i]);
    vkDestroyCommandPool(device, c->pool, NULL);
    *c = (Commands12){0};
}

static void *clean_pools12(void *arg) {
    Cleaner12 *c = arg;
#ifdef __linux__
    pthread_setname_np(pthread_self(), "black-pools");
    // The thread that started this one may be pinned to a core.
    cpu_set_t all;
    memset(&all, 0xff, sizeof(all));
    sched_setaffinity(0, sizeof(all), &all);
#elif defined(__APPLE__)
    pthread_setname_np("black-pools");
#endif
    pthread_mutex_lock(&c->lock);
    while (!c->stop) {
        if (!c->dirty_count) {
            pthread_cond_wait(&c->work, &c->lock);
            continue;
        }
        Commands12 next = c->dirty[--c->dirty_count];
        pthread_mutex_unlock(&c->lock);
        VkResult rc = vkResetCommandPool(c->device, next.pool, 0);
        pthread_mutex_lock(&c->lock);
        if (rc)
            c->error = rc;
        c->clean[c->clean_count++] = next;
    }
    pthread_mutex_unlock(&c->lock);
    return NULL;
}

static void stop_cleaner12(Gpu *g) {
    Cleaner12 *c = g->cleaner12;
    if (!c)
        return;
    pthread_mutex_lock(&c->lock);
    c->stop = 1;
    pthread_cond_signal(&c->work);
    pthread_mutex_unlock(&c->lock);
    pthread_join(c->thread, NULL);
    for (unsigned i = 0; i < c->dirty_count; ++i)
        close_pool12(g->device, &c->dirty[i]);
    for (unsigned i = 0; i < c->clean_count; ++i)
        close_pool12(g->device, &c->clean[i]);
    pthread_cond_destroy(&c->work);
    pthread_mutex_destroy(&c->lock);
    free(c);
    g->cleaner12 = NULL;
}

static Cleaner12 *start_cleaner12(Gpu *g) {
    if (g->cleaner12)
        return g->cleaner12;
    Cleaner12 *c = calloc(1, sizeof(*c));
    if (!c)
        return NULL;
    c->device = g->device;
    pthread_mutex_init(&c->lock, NULL);
    pthread_cond_init(&c->work, NULL);
    if (pthread_create(&c->thread, NULL, clean_pools12, c)) {
        pthread_cond_destroy(&c->work);
        pthread_mutex_destroy(&c->lock);
        free(c);
        return NULL;
    }
    return g->cleaner12 = c;
}

// Trades the pool of a finished batch for one that is clean already.
static VkResult trade_pool12(Gpu *g) {
    Commands12 *mine = &g->commands12;
    Cleaner12 *c = start_cleaner12(g);
    if (!c)
        return reset_pool12(g->driver12, g->device, mine->pool);
    Commands12 next = {0};
    pthread_mutex_lock(&c->lock);
    VkResult rc = c->error;
    if (c->clean_count)
        next = c->clean[--c->clean_count];
    else if (c->made < SPARES12 && !rc && !(rc = open_pool12(g, POOL_APART12, &next)))
        ++c->made;
    if (next.pool && !rc) {
        c->dirty[c->dirty_count++] = *mine;
        if (c->dirty_count >= SPARES_WAKE12)
            pthread_cond_signal(&c->work);
    }
    pthread_mutex_unlock(&c->lock);
    if (rc) {
        close_pool12(g->device, &next);
        return rc;
    }
    if (!next.pool)
        return reset_pool12(g->driver12, g->device, mine->pool);
    *mine = next;
    return VK_SUCCESS;
}

// The device has finished with the slot, so another way can start here.
static void forget_secondaries12(Gpu *g);
static VkResult change_pool12(Gpu *g, unsigned way) {
    Commands12 next;
    VkResult rc = open_pool12(g, way, &next);
    if (rc) {
        close_pool12(g->device, &next);
        return rc;
    }
    close_pool12(g->device, &g->commands12);
    g->commands12 = next;
    memset(g->splits11.after, 0, sizeof(g->splits11.after));
    memset(g->splits11.seeds, 0, sizeof(g->splits11.seeds));
    g->spare_cmd11 = VK_NULL_HANDLE;
    forget_secondaries12(g);
    return VK_SUCCESS;
}

// Leaves in g->cmd a buffer that can begin. With shared pools it stays the one that
// the last batch chose among them.
static VkResult renew_commands12(Gpu *g) {
    Commands12 *c = &g->commands12;
    const unsigned way = pool_way12();
    if (c->way != way) {
        CHECK(change_pool12(g, way));
    } else if (way == POOL_BUFFER12) {
        return VK_SUCCESS; // vkBeginCommandBuffer resets each buffer that it finds used.
    } else if (way == POOL_APART12 && !c->shared) {
        CHECK(trade_pool12(g));
    } else if (way == POOL_GATHER12 && !c->shared && c->used + 1 < GATHER12) {
        if (!c->cmds[++c->used])
            CHECK(pool_buffer12(g->device, c->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, &c->cmds[c->used]));
    } else {
        CHECK(reset_pool12(g->driver12, g->device, c->pool));
        if (c->shared)
            return VK_SUCCESS;
        c->used = 0;
    }
    g->cmd = c->cmds[c->used];
    return VK_SUCCESS;
}
