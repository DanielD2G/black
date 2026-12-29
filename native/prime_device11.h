#pragma once

// What a driver must offer so that one pipeline can draw the depth and then the
// color. The rule that uses it is in prime11.h. BLACK_DEPTH_PRIME11 selects:
//   0  never. Shaders and pipelines stay as they are.
//   1  when it looks worthwhile. The default.
//   2  whenever it is exact.
//   3  the shaders of 2 in the original order, to weigh the shaders alone.
static int prime_mode11(void) {
    static int mode = -1;
    if (mode < 0) {
        const char *flag = getenv("BLACK_DEPTH_PRIME11");
        mode = flag && *flag >= '0' && *flag <= '3' && !flag[1] ? *flag - '0' : 1;
    }
    return mode;
}

// BLACK_DEPTH_FIRST11=0 draws both passes with one pipeline.
static int prime_apart11(void) {
    static int apart = -1;
    if (apart < 0) {
        const char *flag = getenv("BLACK_DEPTH_FIRST11");
        apart = !flag || strcmp(flag, "0");
    }
    return apart;
}

// Color written by the first pass is always replaced later, see prime11.h.
// Turning it off saves bandwidth and is the only optional part.
typedef enum { COLOR_WRITTEN11, COLOR_ENABLE11, COLOR_MASK11 } PrimeColor11;

typedef struct {
    VkPhysicalDeviceColorWriteEnableFeaturesEXT enable;
    VkPhysicalDeviceExtendedDynamicState3FeaturesEXT state3;
    int has_enable, has_state3, active;
    int sticky, sticky_stencil; // Which pipelines have no static depth state, see prime_commands11.
    PrimeColor11 color;
    PFN_vkCmdSetDepthTestEnableEXT depth_test;
    PFN_vkCmdSetDepthWriteEnableEXT depth_write;
    PFN_vkCmdSetDepthCompareOpEXT depth_compare;
    PFN_vkCmdSetStencilTestEnableEXT stencil_test;
    PFN_vkCmdSetStencilOpEXT stencil_op;
    PFN_vkCmdSetColorWriteEnableEXT color_enable;
    PFN_vkCmdSetColorWriteMaskEXT color_mask;
} PrimeDevice11;

static int prime_report11(void) {
    const char *stats = getenv("BLACK_GPU_STATS");
    return stats && !strcmp(stats, "1");
}

// Only enables what it is going to use. The first dynamic state extension
// already belongs to tiles.h.
static void prime_features11(PrimeDevice11 *p, VkPhysicalDevice physical, int state,
                             VkDeviceCreateInfo *device, const char **extensions) {
    uint32_t count = 0;
    if ((!prime_mode11() && !prime_report11()) || !state ||
        vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) || !count)
        return;
    VkExtensionProperties *props = calloc(count, sizeof(*props));
    if (!props)
        return;
    if (!vkEnumerateDeviceExtensionProperties(physical, NULL, &count, props)) {
        for (uint32_t i = 0; i < count; ++i) {
            p->has_enable |= !strcmp(props[i].extensionName, VK_EXT_COLOR_WRITE_ENABLE_EXTENSION_NAME);
            p->has_state3 |= !strcmp(props[i].extensionName, VK_EXT_EXTENDED_DYNAMIC_STATE_3_EXTENSION_NAME);
        }
    }
    free(props);
    p->enable.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_COLOR_WRITE_ENABLE_FEATURES_EXT;
    p->state3.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_3_FEATURES_EXT;
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2};
    if (p->has_enable)
        features.pNext = &p->enable;
    if (p->has_state3) {
        p->state3.pNext = features.pNext;
        features.pNext = &p->state3;
    }
    vkGetPhysicalDeviceFeatures2(physical, &features);
    p->enable.pNext = p->state3.pNext = NULL;
    if (!prime_mode11())
        return;
    if (p->enable.colorWriteEnable) {
        p->color = COLOR_ENABLE11;
        extensions[device->enabledExtensionCount++] = VK_EXT_COLOR_WRITE_ENABLE_EXTENSION_NAME;
        p->enable.pNext = (void *)device->pNext;
        device->pNext = &p->enable;
    } else if (p->state3.extendedDynamicState3ColorWriteMask) {
        p->color = COLOR_MASK11;
        p->state3 = (VkPhysicalDeviceExtendedDynamicState3FeaturesEXT){
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_3_FEATURES_EXT,
            .pNext = (void *)device->pNext,
            .extendedDynamicState3ColorWriteMask = VK_TRUE};
        extensions[device->enabledExtensionCount++] = VK_EXT_EXTENDED_DYNAMIC_STATE_3_EXTENSION_NAME;
        device->pNext = &p->state3;
    }
}

static void prime_commands11(PrimeDevice11 *p, VkDevice device, int state, int portability, int adreno) {
    if (state) {
        p->depth_test = (PFN_vkCmdSetDepthTestEnableEXT)vkGetDeviceProcAddr(device, "vkCmdSetDepthTestEnableEXT");
        p->depth_write = (PFN_vkCmdSetDepthWriteEnableEXT)vkGetDeviceProcAddr(device, "vkCmdSetDepthWriteEnableEXT");
        p->depth_compare = (PFN_vkCmdSetDepthCompareOpEXT)vkGetDeviceProcAddr(device, "vkCmdSetDepthCompareOpEXT");
        p->stencil_test = (PFN_vkCmdSetStencilTestEnableEXT)vkGetDeviceProcAddr(device, "vkCmdSetStencilTestEnableEXT");
        p->stencil_op = (PFN_vkCmdSetStencilOpEXT)vkGetDeviceProcAddr(device, "vkCmdSetStencilOpEXT");
    }
    const int ready = p->depth_test && p->depth_write && p->depth_compare && p->stencil_test && p->stencil_op;
    // Adreno's driver loses part of what a pipeline with static state does to the stencil, above
    // all when that one writes no color or when others have dynamic state. It is right when every
    // pipeline with a stencil takes its depth and stencil state from the commands.
    p->sticky_stencil = adreno && !portability && ready;
    if (prime_mode11() && state) {
        // MoltenVK takes the static depth state of a pipeline for unchanged when it
        // equals the last static one, even if a dynamic one came between. There,
        // no pipeline that uses depth has any of it static.
        p->sticky = portability;
        if (p->color == COLOR_ENABLE11)
            p->color_enable = (PFN_vkCmdSetColorWriteEnableEXT)vkGetDeviceProcAddr(device, "vkCmdSetColorWriteEnableEXT");
        if (p->color == COLOR_MASK11)
            p->color_mask = (PFN_vkCmdSetColorWriteMaskEXT)vkGetDeviceProcAddr(device, "vkCmdSetColorWriteMaskEXT");
        if (!p->color_enable && !p->color_mask)
            p->color = COLOR_WRITTEN11;
        p->active = ready;
    }
    if (prime_report11()) {
        static const char *const colors[] = {"written", "color_write_enable", "extended_dynamic_state3"};
        fprintf(stderr, "compat gpu_prime_setup mode=%d active=%d reason=%s extended_dynamic_state=%d "
                "color_write_enable=%d/%d extended_dynamic_state3=%d/%d first_color=%s\n",
                prime_mode11(), p->active,
                !prime_mode11() ? "off" : !state ? "no_dynamic_depth" : !p->active ? "no_commands" : "ready",
                state, p->has_enable, p->enable.colorWriteEnable != 0, p->has_state3,
                p->state3.extendedDynamicState3ColorWriteMask != 0, colors[p->color]);
    }
}
