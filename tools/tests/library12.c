// Exercise the real library path without a device or a compiler thread.
// Consume the successful link synchronously to check both references.
#define vkCreateGraphicsPipelines fake_create
#define vkDestroyPipeline fake_destroy
#include "../../native/vulkan.c"
#undef vkCreateGraphicsPipelines
#undef vkDestroyPipeline
#include <assert.h>

enum Part { INPUT, STAGES, LINK, FULL, PARTS };
enum Route { FIXED, SHARED, BYPASS };
static struct {
    VkResult result;
    unsigned calls, live;
} parts[PARTS];

static enum Part part(const VkGraphicsPipelineCreateInfo *info) {
    if (info->flags & VK_PIPELINE_CREATE_LIBRARY_BIT_KHR) {
        const VkGraphicsPipelineLibraryCreateInfoEXT *lib = info->pNext;
        assert(lib && lib->sType == VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_LIBRARY_CREATE_INFO_EXT);
        if (lib->flags == VK_GRAPHICS_PIPELINE_LIBRARY_VERTEX_INPUT_INTERFACE_BIT_EXT)
            return INPUT;
        assert(lib->flags == (VK_GRAPHICS_PIPELINE_LIBRARY_PRE_RASTERIZATION_SHADERS_BIT_EXT |
                              VK_GRAPHICS_PIPELINE_LIBRARY_FRAGMENT_SHADER_BIT_EXT |
                              VK_GRAPHICS_PIPELINE_LIBRARY_FRAGMENT_OUTPUT_INTERFACE_BIT_EXT));
        return STAGES;
    }
    if (info->pNext) {
        const VkPipelineLibraryCreateInfoKHR *link = info->pNext;
        assert(link->sType == VK_STRUCTURE_TYPE_PIPELINE_LIBRARY_CREATE_INFO_KHR);
        assert(link->libraryCount == 2 && parts[INPUT].live && parts[STAGES].live);
        return LINK;
    }
    return FULL;
}

VKAPI_ATTR VkResult VKAPI_CALL fake_create(VkDevice device, VkPipelineCache cache, uint32_t count,
        const VkGraphicsPipelineCreateInfo *info, const VkAllocationCallbacks *allocator, VkPipeline *out) {
    (void)device;
    (void)cache;
    assert(count == 1 && !allocator);
    enum Part p = part(info);
    assert(!parts[p].calls);
    ++parts[p].calls;
    *out = VK_NULL_HANDLE;
    if (parts[p].result == VK_SUCCESS) {
        parts[p].live = 1;
        *out = (VkPipeline)(uintptr_t)(p + 1);
    }
    return parts[p].result;
}

VKAPI_ATTR void VKAPI_CALL fake_destroy(VkDevice device, VkPipeline pipeline, const VkAllocationCallbacks *allocator) {
    (void)device;
    assert(!allocator);
    if (pipeline) {
        uintptr_t p = (uintptr_t)pipeline - 1;
        assert(p < PARTS && parts[p].live);
        parts[p].live = 0;
    }
}

// Count attempts and releases instead of inspecting the compiler's failure history.
static void attempt(Gpu *g, enum Route route, enum Part failure, VkResult error, VkResult full) {
    memset(parts, 0, sizeof(parts));
    parts[failure].result = error;
    parts[FULL].result = full;
    Variant v = {0};
    VkGraphicsPipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    _Atomic(VkPipeline) shared = VK_NULL_HANDLE;
    VkResult rc = graphics_executable12(g, &v, &info, route == SHARED ? &shared : NULL);
    int lost = route != BYPASS && error == VK_ERROR_DEVICE_LOST;
    assert(rc == (lost ? VK_ERROR_DEVICE_LOST : full));
    assert(parts[INPUT].calls == (route != BYPASS));
    assert(parts[STAGES].calls == (route != BYPASS && failure >= STAGES));
    assert(parts[LINK].calls == (route != BYPASS && failure == LINK));
    assert(parts[FULL].calls == !lost);
    if (rc == VK_SUCCESS) {
        assert(v.pipeline == (VkPipeline)(uintptr_t)(FULL + 1));
        free_variant_pipeline12(g, &v);
    }
    if (atomic_load(&shared))
        fake_destroy(g->device, atomic_load(&shared), NULL);
    for (int i = 0; i < PARTS; ++i)
        assert(!parts[i].live);
}

static void failures(Gpu *g, unsigned count) {
    for (unsigned i = 0; i < count; ++i)
        attempt(g, FIXED, STAGES, VK_ERROR_UNKNOWN, VK_SUCCESS);
}

static void cutoff(Gpu *g) {
    failures(g, 4);
    attempt(g, BYPASS, STAGES, VK_ERROR_UNKNOWN, VK_SUCCESS);
    attempt(g, SHARED, STAGES, VK_ERROR_UNKNOWN, VK_SUCCESS);
    attempt(g, BYPASS, STAGES, VK_ERROR_UNKNOWN, VK_ERROR_DEVICE_LOST);
}

static void recovery(Gpu *g) {
    failures(g, 4);
    memset(parts, 0, sizeof(parts));
    parts[FULL].result = VK_ERROR_UNKNOWN;
    Variant v = {0};
    VkGraphicsPipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    assert(graphics_executable12(g, &v, &info, NULL) == VK_SUCCESS);
    Compiler12 *c = g->compiler12;
    assert(c->fixed_cutoff_seen && !c->fixed_skipped);
    Link12 *job = c->first;
    assert(job && job == c->last && job == v.link && !job->next);
    assert(v.pipeline == (VkPipeline)(uintptr_t)(LINK + 1));
    for (int i = 0; i < PARTS; ++i)
        assert(parts[i].calls == 1);
    c->first = c->last = NULL;
    free_variant_pipeline12(g, &v);
    assert(parts[LINK].live);
    release_link12(g, job);
    for (int i = 0; i < PARTS; ++i)
        assert(!parts[i].live);
    failures(g, 6);
}

static void both_fail(Gpu *g) {
    failures(g, 4);
    attempt(g, FIXED, STAGES, VK_ERROR_UNKNOWN, VK_ERROR_OUT_OF_HOST_MEMORY);
    cutoff(g);
}

static void independent(Gpu *g) {
    // Neither failures nor successful stage creation in the shared path
    // should change the decision made by the fixed-register caller.
    for (unsigned i = 0; i < 5; ++i)
        attempt(g, SHARED, STAGES, VK_ERROR_UNKNOWN, VK_SUCCESS);
    failures(g, 3);
    attempt(g, SHARED, LINK, VK_ERROR_UNKNOWN, VK_SUCCESS);
    failures(g, 1);
    attempt(g, BYPASS, STAGES, VK_ERROR_UNKNOWN, VK_SUCCESS);
}

static void working_stages(Gpu *g) {
    failures(g, 3);
    // The stage library worked, even though the link failed with the same error.
    attempt(g, FIXED, LINK, VK_ERROR_UNKNOWN, VK_SUCCESS);
    failures(g, 6);
}

static void interrupted(Gpu *g) {
    failures(g, 3);
    attempt(g, FIXED, INPUT, VK_ERROR_UNKNOWN, VK_SUCCESS);
    failures(g, 3);
    attempt(g, FIXED, STAGES, VK_ERROR_OUT_OF_HOST_MEMORY, VK_SUCCESS);
    failures(g, 3);
    attempt(g, FIXED, STAGES, VK_ERROR_OUT_OF_DEVICE_MEMORY, VK_SUCCESS);
    failures(g, 3);
    attempt(g, FIXED, STAGES, VK_ERROR_UNKNOWN, VK_ERROR_UNKNOWN);
    failures(g, 3);
    attempt(g, FIXED, STAGES, VK_ERROR_UNKNOWN, VK_ERROR_OUT_OF_DEVICE_MEMORY);
    cutoff(g);
}

static void lost(Gpu *g) {
    attempt(g, FIXED, INPUT, VK_ERROR_DEVICE_LOST, VK_SUCCESS);
    attempt(g, FIXED, STAGES, VK_ERROR_DEVICE_LOST, VK_SUCCESS);
    attempt(g, FIXED, STAGES, VK_ERROR_UNKNOWN, VK_ERROR_DEVICE_LOST);
    attempt(g, FIXED, LINK, VK_ERROR_DEVICE_LOST, VK_SUCCESS);
}

static void isolated(void (*run)(Gpu *)) {
    Compiler12 compiler = {.lock = PTHREAD_MUTEX_INITIALIZER, .work = PTHREAD_COND_INITIALIZER, .count = 1};
    Gpu gpu = {.graphics_library12 = 1, .compiler12 = &compiler};
    run(&gpu);
    pthread_cond_destroy(&compiler.work);
    pthread_mutex_destroy(&compiler.lock);
}

int main(void) {
    isolated(cutoff);
    isolated(recovery);
    isolated(both_fail);
    isolated(independent);
    isolated(working_stages);
    isolated(interrupted);
    isolated(lost);
    return 0;
}
