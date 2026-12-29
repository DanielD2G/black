#pragma once
// D3D12 only tells a shader the size of a wave at run time, and shaders divide
// by it to walk its lanes. A device with a single size makes it a constant,
// so spirv/waves.rs replaces it and the driver drops those divisions.
typedef struct {
    // Lanes of every wave, or zero when the device can choose. This is the
    // size that the game was told.
    uint32_t lanes;
    // Compute shaders with wave operations ask for that size by name.
    uint32_t groups;
    VkPipelineShaderStageRequiredSubgroupSizeCreateInfo size;
} Waves12;

static uint32_t constant_wave12(const char *flag, uint32_t lanes, uint32_t min, uint32_t max) {
    return (!flag || strcmp(flag, "0")) && lanes == min && lanes == max && lanes >= 4 && lanes <= 128 &&
           !(lanes & (lanes - 1)) ? lanes : 0;
}

// A shader without wave operations can run in waves of any size, even larger
// than the only one reported, so it never asks for one.
static int names_wave12(uint32_t lanes, uint32_t groups, const uint32_t *words, size_t count) {
    int waves = 0;
    if (!groups)
        return 0;
    for (size_t i = 5; i < count && words[i] >> 16; i += words[i] >> 16) {
        const uint32_t *w = words + i;
        const uint32_t op = w[0] & 65535, length = w[0] >> 16;
        if (length > count - i)
            return 0;
        if (op == 17 && length == 2) // OpCapability GroupNonUniform to GroupNonUniformQuad
            waves |= w[1] >= 61 && w[1] <= 68;
        if (op == 16 && length == 6 && w[2] == 17) // OpExecutionMode LocalSize
            return waves && (uint64_t)w[3] * w[4] * w[5] <= (uint64_t)lanes * groups;
    }
    return 0;
}

// The wave operations in a module that a lane without neighbours can answer.
static VkSubgroupFeatureFlags lane_operations12(const uint32_t *w, size_t n) {
    VkSubgroupFeatureFlags used = 0;
    for (size_t i = 5; i + 1 < n && w[i] == (2u << 16 | 17); i += 2) // OpCapability
        used |= w[i + 1] == 62 ? VK_SUBGROUP_FEATURE_VOTE_BIT :
                w[i + 1] == 63 ? VK_SUBGROUP_FEATURE_ARITHMETIC_BIT : 0;
    return used;
}

// Writes the module for waves of one lane, where All, Any, a reduction and an
// inclusive scan are their operand. Returns its size, or zero if it has others.
static size_t lone_lane12(const uint32_t *w, size_t n, uint32_t *code) {
    enum { Capability = 17, CopyObject = 83, Elect = 333, All = 334, Any = 335, IAdd = 349, LogicalXor = 364,
           QuadSwap = 366, InclusiveScan = 1 };
    size_t used = 5;
    memcpy(code, w, used * sizeof(*w));
    for (size_t i = 5, words; i < n; i += words) {
        const uint32_t op = w[i] & 65535;
        words = w[i] >> 16;
        if (!words || words > n - i)
            return 0;
        if (op == Capability && words == 2 && (w[i + 1] == 62 || w[i + 1] == 63))
            continue;
        const int vote = (op == All || op == Any) && words == 5;
        const int folds = op >= IAdd && op <= LogicalXor && words == 6 && w[i + 4] <= InclusiveScan;
        if (vote || folds) {
            code[used++] = 4u << 16 | CopyObject;
            code[used++] = w[i + 1];
            code[used++] = w[i + 2];
            code[used++] = w[i + words - 1];
        } else if (op >= Elect && op <= QuadSwap) {
            return 0;
        } else {
            memcpy(code + used, w + i, words * sizeof(*w));
            used += words;
        }
    }
    return used;
}

// Adreno never splits a group that fits in one wave, whatever its shape. That
// was read on an 840 with all 796 shapes of up to 64 members. Vulkan itself only
// promises it for some. BLACK_LONE_GROUPS12=0 keeps every barrier, to compare.
static uint32_t group_wave12(const Waves12 *v, int adreno) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *flag = getenv("BLACK_LONE_GROUPS12");
        enabled = !flag || strcmp(flag, "0");
    }
    return enabled && adreno ? v->lanes : 0;
}

// For tests: the decisions above.
uint32_t black_test_wave12(const char *flag, const uint32_t sizes[3]) {
    return constant_wave12(flag, sizes[0], sizes[1], sizes[2]);
}

size_t black_test_lone_lane12(const uint32_t *words, size_t count, uint32_t *code) {
    return lane_operations12(words, count) ? lone_lane12(words, count, code) : count;
}

int black_test_named_wave12(uint32_t lanes, uint32_t groups, const uint32_t *words, size_t count) {
    return names_wave12(lanes, groups, words, count);
}

static void wave_features12(Waves12 *v, VkPhysicalDevice physical, int available,
                            VkPhysicalDeviceSubgroupSizeControlFeatures *control, VkDeviceCreateInfo *device,
                            const char **extensions) {
    if (!available)
        return;
    VkPhysicalDeviceSubgroupSizeControlProperties range = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_PROPERTIES};
    VkPhysicalDeviceSubgroupProperties subgroup = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES, .pNext = &range};
    VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = &subgroup};
    vkGetPhysicalDeviceProperties2(physical, &properties);
    v->lanes = constant_wave12(getenv("BLACK_WAVE_CONSTANT12"), subgroup.subgroupSize, range.minSubgroupSize,
                               range.maxSubgroupSize);
    // BLACK_WAVE_REQUIRED12=1, to compare. With one size it should change nothing.
    const char *required = getenv("BLACK_WAVE_REQUIRED12");
    if (!required || strcmp(required, "1") || !(range.requiredSubgroupSizeStages & VK_SHADER_STAGE_COMPUTE_BIT) ||
        subgroup.subgroupSize < range.minSubgroupSize || subgroup.subgroupSize > range.maxSubgroupSize)
        return;
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = control};
    vkGetPhysicalDeviceFeatures2(physical, &features);
    control->computeFullSubgroups = VK_FALSE;
    if (!control->subgroupSizeControl)
        return;
    extensions[device->enabledExtensionCount++] = VK_EXT_SUBGROUP_SIZE_CONTROL_EXTENSION_NAME;
    control->pNext = (void *)device->pNext;
    device->pNext = control;
    v->groups = range.maxComputeWorkgroupSubgroups;
    v->size = (VkPipelineShaderStageRequiredSubgroupSizeCreateInfo){
        .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_REQUIRED_SUBGROUP_SIZE_CREATE_INFO,
        .requiredSubgroupSize = subgroup.subgroupSize};
}
