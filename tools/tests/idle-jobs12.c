// Publish successes concurrently with the recorder selecting victims.
// No driver or real pipeline handles are needed for this test.
#define vkDestroyPipeline fake_destroy
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

enum { JOBS = 4096, THREADS = 3 };
static Gpu gpu;
static Job12 jobs[JOBS];
static unsigned drops[JOBS];
static atomic_uint finished;

void fake_destroy(VkDevice device, VkPipeline p, const VkAllocationCallbacks *alloc) {
    (void)device;
    (void)alloc;
    const uintptr_t i = (uintptr_t)p - 1;
    assert(i < JOBS);
    ++drops[i];
}

static void publish(unsigned i, uint64_t batch) {
    Job12 *job = jobs + i;
    atomic_store(&job->result, VK_NOT_READY);
    job->batch = batch;
    job->variant.pipeline = (VkPipeline)(uintptr_t)(i + 1);
    resident_job12(&gpu, job);
    if (!(i % 7))
        sched_yield();
    atomic_store_explicit(&job->result, VK_SUCCESS, memory_order_release);
}

static void *worker(void *arg) {
    for (unsigned i = 0; i < JOBS; i++)
        if (i % THREADS == (uintptr_t)arg)
            publish(i, i + 1);
    atomic_fetch_add(&finished, 1);
    return NULL;
}

int main(void) {
    pthread_t threads[THREADS];
    gpu.batch = JOBS + 100;
    gpu.idle_batches12 = 100;
    for (unsigned i = 0; i < THREADS; ++i)
        assert(!pthread_create(threads+i, NULL, worker, (void *)(uintptr_t)i));
    while (atomic_load(&finished) != THREADS) {
        drop_idle12(&gpu, 16);
        sched_yield();
    }
    for (unsigned i = 0; i < THREADS; ++i)
        assert(!pthread_join(threads[i], NULL));
    drop_idle12(&gpu, 16);
    assert(atomic_load(&gpu.built12) == 16);
    for (unsigned i = 0; i < JOBS; ++i) {
        assert(drops[i] == (i < JOBS - 16));
        if (drops[i])
            assert(atomic_load(&jobs[i].result) == COLD12);
    }
    // Republish a dropped job, then make the oldest active and newest too recent.
    publish(0, gpu.batch);
    gpu.draw = calloc(1, sizeof(*gpu.draw));
    assert(gpu.draw);
    gpu.draw->active = &jobs[JOBS - 16].variant;
    drop_idle12(&gpu, 16);
    assert(!drops[JOBS - 16] && drops[JOBS - 15]);
    drop_idle12(&gpu, 0);
    assert(atomic_load(&gpu.built12) == 2);
    gpu.draw->active = NULL;
    gpu.batch += 100;
    drop_idle12(&gpu, 0);
    assert(atomic_load(&gpu.built12) == 0);
    assert(!gpu.resident_jobs12 && !atomic_load(&gpu.ready_jobs12));
    for (unsigned i = 0; i < JOBS; ++i)
        assert(drops[i] == 1 + (i == 0));
    // At submit, even a zero-age policy must keep every job of this batch.
    gpu.idle_batches12 = 0;
    gpu.pending = 1;
    publish(1, gpu.batch);
    publish(2, gpu.batch);
    drop_idle12(&gpu, 0);
    assert(atomic_load(&gpu.built12) == 2);
    gpu.pending = 0;
    drop_idle12(&gpu, 0);
    assert(atomic_load(&gpu.built12) == 0);
    assert(drops[1] == 2 && drops[2] == 2);
    free(gpu.draw);
    return 0;
}
