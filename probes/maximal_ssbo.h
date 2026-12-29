#ifndef VK_KHR_shader_maximal_reconvergence
#define VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME "VK_KHR_shader_maximal_reconvergence"
#define VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_MAXIMAL_RECONVERGENCE_FEATURES_KHR ((VkStructureType)1000434000)
typedef struct {
    VkStructureType sType;
    void *pNext;
    VkBool32 shaderMaximalReconvergence;
} VkPhysicalDeviceShaderMaximalReconvergenceFeaturesKHR;
#endif

static int maximal_supported(VkPhysicalDevice physical, VkPhysicalDeviceShaderMaximalReconvergenceFeaturesKHR *m) {
    uint32_t count;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) || !count || count > 16384)
        return 0;
    VkExtensionProperties *list = calloc(count, sizeof *list);
    if (!list)
        return 0;
    int found = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, list) == VK_SUCCESS)
        for (unsigned i = 0; i < count; ++i)
            found |= !strcmp(list[i].extensionName, VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME);
    free(list);
    if (!found)
        return 0;
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                          .pNext = m};
    vkGetPhysicalDeviceFeatures2(physical, &features);
    VkPhysicalDeviceSubgroupProperties sg = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES};
    VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &sg};
    vkGetPhysicalDeviceProperties2(physical, &props);
    uint32_t ops = VK_SUBGROUP_FEATURE_BASIC_BIT | VK_SUBGROUP_FEATURE_BALLOT_BIT |
                   VK_SUBGROUP_FEATURE_ARITHMETIC_BIT;
    printf("maximal=%u subgroup=%u ops=0x%x\n", m->shaderMaximalReconvergence, sg.subgroupSize, sg.supportedOperations);
    return m->shaderMaximalReconvergence && (sg.supportedOperations & ops) == ops &&
           (sg.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT);
}

enum { LIMIT = 243, SKIP = 7, SELECT = 3 };
static int active(unsigned i) { return i < LIMIT && (i & SKIP); }
static int kept(unsigned i) { return active(i) && (i & SELECT) != 1; }

static int verify(const uint32_t *p) {
    const uint32_t *data = p + CHUNK, *table = p + 2*CHUNK, *events = p + 3*CHUNK;
    unsigned tickets[THREADS] = {0}, seen[THREADS] = {0};
    unsigned count = 0, low = UINT32_MAX, high = 0, first = 0;
    for (unsigned i = 0; i < THREADS; ++i) {
        if (kept(i)) {
            ++count;
            if (i < low) low = i;
            high = i;
        }
    }
    if (p[0] != count || p[1] != low || p[2] != high || p[3] != bits(1.0f) ||
        p[4] != seed-1 || p[4*CHUNK] != count)
        return 0;
    for (unsigned i = 0; i < THREADS; ++i) {
        const uint32_t *d = data + 4*i;
        if (kept(i)) {
            if (d[0] >= count || tickets[d[0]]++ || !active(d[1]) || d[1]/64 != i/64 ||
                d[2] >= 128 || d[3] != ((seed-1) ^ i))
                return 0;
            unsigned rank = 0, base = count;
            for (unsigned j = 0; j < THREADS; ++j) {
                const uint32_t *t = data + 4*j;
                if (kept(j) && t[1] == d[1]) {
                    if (j != i && t[2] == d[2])
                        return 0;
                    rank += t[2] < d[2];
                    if (t[0] < base) base = t[0];
                }
            }
            if (base+rank != d[0])
                return 0;
            first += rank == 0;
        } else if (d[0] != fill || d[1] != fill || d[2] != fill || d[3] != fill)
            return 0;
        if (i < RECORDS)
            for (unsigned j = 0; j < 24; ++j)
                if (table[24*i+j] != (kept(i) && j == 3 ? d[0] : fill))
                    return 0;
        if (i < count) {
            unsigned j = events[i*2];
            if (!kept(j) || seen[j]++ || events[i*2+1] != data[j*4])
                return 0;
        } else if (events[i*2] != fill || events[i*2+1] != fill)
            return 0;
    }
    if (p[5*CHUNK] != LIMIT || p[6*CHUNK] != SKIP || p[7*CHUNK] != SELECT)
        return 0;
    for (unsigned i = 0; i < SLOTS; ++i)
        for (unsigned j = i < 5 ? ranges[i] : 1; j < CHUNK; ++j)
            if (p[i*CHUNK+j] != fill)
                return 0;
    printf("selected=%u min=%u max=%u reservations=%u\n", count, low, high, first);
    return 1;
}
