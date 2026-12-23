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

// For tests: the two decisions above.
uint32_t black_test_wave12(const char *flag, const uint32_t sizes[3]) {
    return constant_wave12(flag, sizes[0], sizes[1], sizes[2]);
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
