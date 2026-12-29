#pragma once

enum { QUERY_PAGE_SIZE = 64 };

typedef struct {
    uint64_t ticks[2];
    uint32_t refs;
} QueryClock;

typedef struct QueryPage {
    VkQueryPool pool;
    uint32_t count, dirty;
    struct QueryPage *next;
    struct {
        QueryClock *clock;
        uint32_t part;
    } writes[QUERY_PAGE_SIZE];
} QueryPage;

static int query_page(Gpu *g, QueryPage **dest) {
    QueryPage *page = calloc(1, sizeof(*page));
    if (!page)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
                                  .queryType = VK_QUERY_TYPE_TIMESTAMP,
                                  .queryCount = QUERY_PAGE_SIZE};
    VkResult rc = vkCreateQueryPool(g->device, &info, NULL, &page->pool);
    if (rc != VK_SUCCESS) {
        free(page);
        return rc;
    }
    page->dirty = QUERY_PAGE_SIZE;
    *dest = page;
    return VK_SUCCESS;
}

int black_gpu_clock11(Gpu *g, QueryClock **out) {
    if (!g->tick_hz)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (!out)
        return VK_SUCCESS;
    if (!g->queries)
        CHECK(query_page(g, &g->queries));
    *out = calloc(1, sizeof(**out));
    if (!*out)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    (*out)->refs = 1;
    return VK_SUCCESS;
}

void black_gpu_clock_release11(QueryClock *clock) {
    if (clock && --clock->refs == 0)
        free(clock);
}

static void free_queries(Gpu *g) {
    while (g->queries) {
        QueryPage *p = g->queries;
        g->queries = p->next;
        for (uint32_t i = 0; i < p->count; ++i)
            black_gpu_clock_release11(p->writes[i].clock);
        vkDestroyQueryPool(g->device, p->pool, NULL);
        free(p);
    }
}

static void reset_queries(Gpu *g) {
    // Pool resets must be outside render passes. Reset reused pages before the first draw.
    g->writing = g->queries;
    for (QueryPage *p = g->queries; p && p->dirty; p = p->next) {
        vkCmdResetQueryPool(g->cmd, p->pool, 0, p->dirty);
        p->dirty = 0;
    }
}

int black_gpu_mark11(Gpu *g, QueryClock *clock, uint32_t part, uint64_t *batch) {
    // An event that follows a submission belongs to it.
    if (!clock && (g->pending || (!g->recording && is_held12(g, g->batch)))) {
        *batch = g->batch;
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    *batch = g->batch;
    if (!clock)
        return VK_SUCCESS;
    flush_tiles(g);
    QueryPage *p = g->writing;
    if (!p) {
        if (!g->queries)
            CHECK(query_page(g, &g->queries));
        end_draw(g);
        reset_queries(g);
        p = g->writing;
    } else if (p->count == QUERY_PAGE_SIZE) {
        if (!p->next) {
            CHECK(query_page(g, &p->next));
            end_draw(g);
            vkCmdResetQueryPool(g->cmd, p->next->pool, 0, QUERY_PAGE_SIZE);
            p->next->dirty = 0;
        }
        g->writing = p = p->next;
    }
    uint32_t i = p->count++;
    ++clock->refs;
    p->writes[i].clock = clock;
    p->writes[i].part = part;
    write_stamp11(g, p->pool, i);
    return VK_SUCCESS;
}

static int collect_queries(Gpu *g) {
    uint64_t ticks[QUERY_PAGE_SIZE];
    for (QueryPage *p = g->queries; p; p = p->next) {
        if (!p->count)
            continue;
        CHECK(vkGetQueryPoolResults(g->device, p->pool, 0, p->count, sizeof(ticks), ticks,
                                    sizeof(*ticks), VK_QUERY_RESULT_64_BIT));
        for (uint32_t i = 0; i < p->count; ++i) {
            QueryClock *clock = p->writes[i].clock;
            clock->ticks[p->writes[i].part] = ticks[i] & g->tick_mask;
            black_gpu_clock_release11(clock);
        }
        p->dirty = p->count;
        p->count = 0;
    }
    return VK_SUCCESS;
}

int black_gpu_poll11(Gpu *g, const QueryClock *clock, uint64_t batch, int flush, int *submitted,
                     uint64_t out[2]) {
    if (is_held12(g, batch)) {
        while (is_held12(g, batch))
            CHECK(black_gpu_prior12(g, 0));
    } else if (batch == g->batch) {
        if (g->recording) {
            if (!flush)
                return VK_NOT_READY;
            CHECK(flush_batch11(g));
            *submitted = 1;
        }
        CHECK(black_gpu_complete(g, 0));
    }
    out[0] = clock ? clock->ticks[0] : 1;
    out[1] = clock ? clock->ticks[1] : 0;
    return VK_SUCCESS;
}

// BLACK_GPU_TIME=PERCENT tells the program that the GPU took that part of its real
// time. Some games stop lowering their resolution when a frame takes too long, which
// is when it matters most, and with less than 100 they go on.
static uint64_t shown_hz11(uint64_t hz) {
    static uint64_t percent = 0;
    if (!percent) {
        const char *flag = getenv("BLACK_GPU_TIME");
        const long asked = flag ? strtol(flag, NULL, 10) : 100;
        percent = asked >= 10 && asked <= 1000 ? (uint64_t)asked : 100;
    }
    return hz * 100 / percent;
}

uint64_t black_gpu_tick_hz11(const Gpu *g) {
    return shown_hz11(g->tick_hz);
}
