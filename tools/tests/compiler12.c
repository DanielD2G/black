// The real compiler and cold store, with a controllable Vulkan driver.
#define vkCreateComputePipelines create_compute
#define vkDestroyPipeline destroy_pipeline
#define vkCreateShaderModule create_shader
#define vkDestroyShaderModule destroy_shader
#define vkCreatePipelineCache create_cache
#define vkDestroyPipelineCache destroy_cache
#include "../../native/vulkan.c"
#include <assert.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static unsigned created, destroyed, live;
static int compiling, discarding, restoring;
static VkPipelineCache restored;
static unsigned uncached, cached, freed;

VKAPI_ATTR VkResult VKAPI_CALL create_compute(VkDevice device, VkPipelineCache cache, uint32_t count,
        const VkComputePipelineCreateInfo *info, const VkAllocationCallbacks *allocator, VkPipeline *out) {
    assert(!device && (!cache || cache == restored) && count == 1 && info->stage.module && !allocator);
    pthread_mutex_lock(&lock);
    unsigned id = ++created;
    if (restored) {
        assert(!freed);
        if (cache)
            ++cached;
        else
            ++uncached;
    } else if (id == 1) {
        compiling = 1;
        pthread_cond_signal(&changed);
        while (compiling)
            pthread_cond_wait(&changed, &lock);
    }
    live |= 1u << id;
    *out = (VkPipeline)(uintptr_t)id;
    pthread_mutex_unlock(&lock);
    return VK_SUCCESS;
}

VKAPI_ATTR void VKAPI_CALL destroy_pipeline(VkDevice device, VkPipeline pipeline, const VkAllocationCallbacks *allocator) {
    assert(!device && !allocator);
    if (!pipeline)
        return;
    unsigned id = (uintptr_t)pipeline;
    pthread_mutex_lock(&lock);
    if (id == 3) {
        discarding = 1;
        pthread_cond_signal(&changed);
        while (discarding)
            pthread_cond_wait(&changed, &lock);
    }
    assert(live & (1u << id));
    live &= ~(1u << id);
    ++destroyed;
    pthread_mutex_unlock(&lock);
}

VKAPI_ATTR VkResult VKAPI_CALL create_shader(VkDevice device, const VkShaderModuleCreateInfo *info,
        const VkAllocationCallbacks *allocator, VkShaderModule *out) {
    assert(!device && info->codeSize && !allocator);
    *out = (VkShaderModule)(uintptr_t)1;
    return VK_SUCCESS;
}

VKAPI_ATTR void VKAPI_CALL destroy_shader(VkDevice device, VkShaderModule shader, const VkAllocationCallbacks *allocator) {
    assert(!device && shader && !allocator);
}

VKAPI_ATTR VkResult VKAPI_CALL create_cache(VkDevice device, const VkPipelineCacheCreateInfo *info,
        const VkAllocationCallbacks *allocator, VkPipelineCache *out) {
    assert(!device && info && !allocator && out);
    if (!restored)
        return VK_ERROR_OUT_OF_HOST_MEMORY; // Compiling without a cache is supported.
    pthread_mutex_lock(&lock);
    restoring = 1;
    pthread_cond_signal(&changed);
    while (restoring)
        pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
    *out = restored;
    return VK_SUCCESS;
}

VKAPI_ATTR void VKAPI_CALL destroy_cache(VkDevice device, VkPipelineCache cache, const VkAllocationCallbacks *allocator) {
    assert(!device && !allocator);
    if (cache) {
        assert(cache == restored && cached == 1 && !freed);
        ++freed;
    }
}

static void wait_for(int *flag) {
    pthread_mutex_lock(&lock);
    while (!*flag)
        pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

static void resume(int *flag) {
    pthread_mutex_lock(&lock);
    *flag = 0;
    pthread_cond_signal(&changed);
    pthread_mutex_unlock(&lock);
}

static void *request(void *pipeline) {
    Pipeline12 *p = pipeline;
    black_warm_pipeline12(p);
    black_warm_pipeline12(p->next);
    return NULL;
}

static void *close_pipelines(void *arg) {
    free_pipelines12(arg);
    return NULL;
}

static void preload_and_close(void) {
    Gpu *g = calloc(1, sizeof(*g));
    assert(g);
    atomic_init(&g->cache12, VK_NULL_HANDLE);
    Adapter adapter = {0};
    Layout12 layout = {0};
    g->adapter = &adapter;
    restored = (VkPipelineCache)(uintptr_t)1;
    start_compiler12(g);
    Compiler12 *c = g->compiler12;
    assert(c && c->count == 1);
    wait_for(&restoring);

    // First use takes a queued job while the worker is still in the driver.
    Job12 early = {0}, late = {0};
    Pipeline12 p = {.gpu = g, .layout = &layout, .modules = {(VkShaderModule)(uintptr_t)1},
                    .stage_count = 1, .stages = {5}};
    assert(!submit_variant12(&p, &early.variant));
    assert(!wait_variant12(&early.variant));
    assert(uncached == 1 && !cached && !atomic_load(&g->cache12));
    assert(!submit_variant12(&p, &late.variant));

    // Shutdown has signaled stop, but must join the worker before destroying
    // the restored cache. Non-cold work still in the queue uses that cache.
    pthread_t closer;
    assert(!pthread_create(&closer, NULL, close_pipelines, g));
    pthread_mutex_lock(&c->lock);
    while (!c->stop)
        pthread_cond_wait(&c->work, &c->lock);
    assert(c->head == &late && !freed);
    pthread_mutex_unlock(&c->lock);
    resume(&restoring);
    assert(!pthread_join(closer, NULL));
    assert(!g->compiler12 && !atomic_load(&late.result));
    assert(uncached == 1 && cached == 1 && freed == 1);
    free_variant_pipeline12(g, &early.variant);
    free_variant_pipeline12(g, &late.variant);
    assert(!live && destroyed == created);
    free(g);
}

int main(void) {
    setenv("BLACK_PIPELINE_THREADS", "1", 1);
    setenv("BLACK_SHADER_STATS12", "0", 1);
    Gpu *g = calloc(1, sizeof(*g));
    assert(g);
    Adapter adapter = {0};
    Layout12 layout = {0};
    Job12 a = {0}, b = {0}, queued = {0};
    Pipeline12 p = {.gpu = g, .layout = &layout, .first = &a, .variants = &a.variant, .stage_count = 1, .stages = {5}};
    Pipeline12 q = {.gpu = g, .layout = &layout, .first = &b, .variants = &b.variant, .stage_count = 1, .stages = {5}};
    Pipeline12 r = {.gpu = g, .layout = &layout, .first = &queued, .variants = &queued.variant,
                    .stage_count = 1, .stages = {5}};
    const uint32_t words[] = {0x07230203, 0x10000, 0, 1, 0};
    g->adapter = &adapter;
    g->preserve32 = 1;
    g->idle_batches12 = 2;
    p.stored[0] = q.stored[0] = r.stored[0] = store_module12(g, pack_module12(words, sizeof(words)));
    assert(p.stored[0]);
    q.digest[0] = 1;
    r.digest[0] = 2;
    p.next = &r;
    assert(!submit_variant12(&p, p.variants));
    wait_for(&compiling);
    Compiler12 *c = g->compiler12;
    assert(c->count == 1 && c->compiling == 1 && a.place == NOT_QUEUED12);
    assert(!submit_variant12(&r, r.variants));
    // Ask for both a queued and an already dequeued job while the recorder advances.
    pthread_t thread;
    assert(!pthread_create(&thread, NULL, request, &p));
    for (unsigned i = 0; i < 1000; ++i) {
        ++g->batch;
        atomic_store_explicit(&g->warm_batch12, g->batch, memory_order_relaxed);
    }
    assert(!pthread_join(thread, NULL));
    assert(c->head == &queued && c->tail == &queued && queued.place == URGENT12);
    // A first dispatch selects the variant before begin() advances the batch.
    assert(!wait_variant12(r.variants) && queued.batch == g->batch + 1);
    ++g->batch;
    g->recording = 1;
    atomic_store(&g->warm_batch12, g->batch);
    resume(&compiling);
    pthread_mutex_lock(&c->lock);
    while (atomic_load(&a.result) == VK_NOT_READY)
        pthread_cond_wait(&c->done, &c->lock);
    pthread_mutex_unlock(&c->lock);
    assert(!atomic_load(&a.result) && created == 2 && !destroyed);
    assert(!wait_variant12(p.variants) && a.batch == g->batch && a.variant.pipeline);
    // An unrequested job is discarded. Its replacement may be
    // requested before the driver returns from destroying the old handle.
    assert(!submit_variant12(&q, q.variants));
    wait_for(&discarding);
    assert(atomic_load(&b.result) == COLD12 && !b.variant.pipeline);
    assert(!pthread_mutex_trylock(&c->lock));
    pthread_mutex_unlock(&c->lock);
    black_warm_pipeline12(&q);
    assert(c->head == &b && c->tail == &b && b.place == URGENT12);
    resume(&discarding);
    assert(!wait_variant12(q.variants));
    stop_compiler12(g);
    assert(created == 4 && destroyed == 1 && atomic_load(&g->built12) == 3);
    assert((uintptr_t)a.variant.pipeline == 1 && (uintptr_t)b.variant.pipeline == 4);
    free_variant_pipeline12(g, p.variants);
    free_variant_pipeline12(g, q.variants);
    free_variant_pipeline12(g, r.variants);
    assert(!live && destroyed == created);
    free_store12(g);
    free(g);
    preload_and_close();
    puts("compiler ok");
}
