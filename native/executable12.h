#pragma once
// BLACK_SHADER_STATS12=1 prints what the compiler of the driver says of each
// Direct3D 12 pipeline: one line for each shader with its instructions,
// registers and whatever else it counts. It makes the pipeline once more for
// that, without caches or libraries, and nothing draws with it. If shaders are
// also dumped, it leaves next to them DIR/<digest>.cache with what the driver made.
static int executable_stats12(void) {
    static int known = -1;
    if (known < 0) {
        const char *text = getenv("BLACK_SHADER_STATS12");
        known = text && !strcmp(text, "1");
    }
    return known;
}

// Asks the device for its statistics. `features` lives until it exists.
static void executable_features12(Gpu *g, VkPhysicalDevicePipelineExecutablePropertiesFeaturesKHR *features,
                                  VkDeviceCreateInfo *device, const char **extensions) {
    *features = (VkPhysicalDevicePipelineExecutablePropertiesFeaturesKHR){
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_EXECUTABLE_PROPERTIES_FEATURES_KHR};
    if (!executable_stats12())
        return;
    uint32_t count = 0;
    int found = 0;
    vkEnumerateDeviceExtensionProperties(g->physical, NULL, &count, NULL);
    VkExtensionProperties *props = calloc(count + 1, sizeof(*props));
    if (props && vkEnumerateDeviceExtensionProperties(g->physical, NULL, &count, props) == VK_SUCCESS)
        for (uint32_t i = 0; i < count; ++i)
            found |= !strcmp(props[i].extensionName, VK_KHR_PIPELINE_EXECUTABLE_PROPERTIES_EXTENSION_NAME);
    free(props);
    if (found) {
        VkPhysicalDeviceFeatures2 all = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = features};
        vkGetPhysicalDeviceFeatures2(g->physical, &all);
    }
    if (!features->pipelineExecutableInfo) {
        fprintf(stderr, "compat shader12 statistics unavailable\n");
        return;
    }
    extensions[device->enabledExtensionCount++] = VK_KHR_PIPELINE_EXECUTABLE_PROPERTIES_EXTENSION_NAME;
    features->pNext = (void *)device->pNext;
    device->pNext = features;
}

static void write_executable12(const char *path, const void *data, size_t bytes) {
    FILE *f = fopen(path, "wb");
    if (!f)
        return;
    fwrite(data, 1, bytes, f);
    fclose(f);
}

static unsigned executable_stage12(VkShaderStageFlags stages) {
    return stages & VK_SHADER_STAGE_COMPUTE_BIT ? 5 : stages & VK_SHADER_STAGE_FRAGMENT_BIT ? 0 :
           stages & VK_SHADER_STAGE_VERTEX_BIT ? 1 : stages & VK_SHADER_STAGE_GEOMETRY_BIT ? 2 :
           stages & VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT ? 3 : 4;
}

static void executable_line12(Gpu *g, VkPipeline pipeline, uint32_t index, const char *name,
                              const VkPipelineExecutablePropertiesKHR *part) {
    PFN_vkGetPipelineExecutableStatisticsKHR read = (PFN_vkGetPipelineExecutableStatisticsKHR)
        vkGetDeviceProcAddr(g->device, "vkGetPipelineExecutableStatisticsKHR");
    const VkPipelineExecutableInfoKHR which = {.sType = VK_STRUCTURE_TYPE_PIPELINE_EXECUTABLE_INFO_KHR,
                                               .pipeline = pipeline, .executableIndex = index};
    VkPipelineExecutableStatisticKHR stats[64];
    uint32_t count = sizeof(stats) / sizeof(*stats);
    for (uint32_t i = 0; i < count; ++i)
        stats[i] = (VkPipelineExecutableStatisticKHR){.sType = VK_STRUCTURE_TYPE_PIPELINE_EXECUTABLE_STATISTIC_KHR};
    if (!read || read(g->device, &which, &count, stats) < 0)
        return;
    char line[4096];
    size_t n = (size_t)snprintf(line, sizeof(line), "compat shader12 pso=%s stage=%u subgroup=%u", name,
                                executable_stage12(part->stages), part->subgroupSize);
    for (uint32_t i = 0; i < count && n + 320 < sizeof(line); ++i) {
        const VkPipelineExecutableStatisticKHR *s = &stats[i];
        for (char *c = stats[i].name; *c; ++c)
            if (*c == ' ' || *c == '=')
                *c = '_';
        n += (size_t)(s->format == VK_PIPELINE_EXECUTABLE_STATISTIC_FORMAT_FLOAT64_KHR ?
            snprintf(line + n, sizeof(line) - n, " %s=%g", s->name, s->value.f64) :
            snprintf(line + n, sizeof(line) - n, " %s=%lld", s->name, (long long)s->value.i64));
    }
    fprintf(stderr, "%s\n", line);
}

// One of the two has what the pipeline is made of.
static void report_executable12(Gpu *g, const uint8_t digest[32], const VkComputePipelineCreateInfo *compute,
                                const VkGraphicsPipelineCreateInfo *graphics) {
    if (!executable_stats12())
        return;
    PFN_vkGetPipelineExecutablePropertiesKHR read = (PFN_vkGetPipelineExecutablePropertiesKHR)
        vkGetDeviceProcAddr(g->device, "vkGetPipelineExecutablePropertiesKHR");
    if (!read)
        return;
    const char *dir = getenv("BLACK_SHADER_DUMP_DIR");
    char name[9], path[540];
    snprintf(name, sizeof(name), "%02x%02x%02x%02x", digest[0], digest[1], digest[2], digest[3]);
    snprintf(path, sizeof(path), "%s/%s.cache", dir ? dir : "", name);
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    pthread_mutex_lock(&lock);
    VkPipelineCache cache = VK_NULL_HANDLE;
    const VkPipelineCacheCreateInfo empty = {.sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
    const int code = dir && *dir && vkCreatePipelineCache(g->device, &empty, NULL, &cache) == VK_SUCCESS;
    const uint32_t stages = compute ? 1 : graphics->stageCount;
    // The second turn is only for the code, because a pipeline with statistics does not enter a cache.
    for (int turn = 0; turn <= code; ++turn) {
        const VkPipelineCreateFlags flags = turn ? 0 : VK_PIPELINE_CREATE_CAPTURE_STATISTICS_BIT_KHR;
        VkPipeline pipeline = VK_NULL_HANDLE;
        VkResult rc;
        if (compute) {
            VkComputePipelineCreateInfo info = *compute;
            info.flags |= flags;
            rc = vkCreateComputePipelines(g->device, turn ? cache : VK_NULL_HANDLE, 1, &info, NULL, &pipeline);
        } else {
            VkGraphicsPipelineCreateInfo info = *graphics;
            info.flags |= flags;
            rc = vkCreateGraphicsPipelines(g->device, turn ? cache : VK_NULL_HANDLE, 1, &info, NULL, &pipeline);
        }
        VkPipelineExecutablePropertiesKHR parts[5];
        const VkPipelineInfoKHR which = {.sType = VK_STRUCTURE_TYPE_PIPELINE_INFO_KHR, .pipeline = pipeline};
        uint32_t count = 0;
        if (!turn && rc == VK_SUCCESS && read(g->device, &which, &count, NULL) < 0)
            count = 0;
        // Adreno says that a graphics pipeline has one more, and does not know it when asked.
        if (count > stages)
            count = stages;
        for (uint32_t i = 0; i < count; ++i)
            parts[i] = (VkPipelineExecutablePropertiesKHR){
                .sType = VK_STRUCTURE_TYPE_PIPELINE_EXECUTABLE_PROPERTIES_KHR};
        if (count && read(g->device, &which, &count, parts) >= 0)
            for (uint32_t i = 0; i < count; ++i)
                executable_line12(g, pipeline, i, name, &parts[i]);
        size_t bytes = 0;
        if (turn && rc == VK_SUCCESS && vkGetPipelineCacheData(g->device, cache, &bytes, NULL) == VK_SUCCESS && bytes) {
            void *data = malloc(bytes);
            if (data && vkGetPipelineCacheData(g->device, cache, &bytes, data) == VK_SUCCESS)
                write_executable12(path, data, bytes);
            free(data);
        }
        vkDestroyPipeline(g->device, pipeline, NULL);
    }
    vkDestroyPipelineCache(g->device, cache, NULL);
    pthread_mutex_unlock(&lock);
}
