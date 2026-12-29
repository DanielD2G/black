// Who keeps a constant buffer read inside the buffer. D3D11 wants a zero past the end, so the
// shader compares every dynamic index it cannot prove, and robustBufferAccess, which promises less,
// compares it again. BLACK_UNIFORM_CHECK chooses who does it:
//   gpu     robustBufferAccess2 returns the zero, in steps no larger than a D3D11 vector.
//           This is the default. A device without it keeps both.
//   shader  robustBufferAccess is off, where the driver still checks the vertex inputs by itself.
//   both    the shader and robustBufferAccess.
// The first two also change what storage and vertex reads past the end return.
static _Atomic uint32_t uniform_zero;

uint32_t black_uniform_zero(void) { return atomic_load(&uniform_zero); }

// `robust` is already part of `device` when it brings null descriptors for D3D12.
static void robust_features(VkPhysicalDevice physical, VkBool32 api11, uint32_t version,
                            VkPhysicalDeviceRobustness2FeaturesEXT *robust, VkPhysicalDeviceFeatures *enabled,
                            VkDeviceCreateInfo *device, const char **extensions) {
    atomic_store(&uniform_zero, 0);
    const char *mode = getenv("BLACK_UNIFORM_CHECK");
    int gpu = !mode || !strcmp(mode, "gpu"), shader = mode && !strcmp(mode, "shader");
    const char *image = getenv("BLACK_IMAGE_CHECK");
    int images = !image || !strcmp(image, "gpu");
    if ((!gpu && !shader && !images) || !api11 || version < VK_API_VERSION_1_1)
        return;

    uint32_t count = 0;
    int robust2 = 0, pipeline = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL))
        return;
    VkExtensionProperties *props = calloc(count ? count : 1, sizeof(*props));
    if (props && vkEnumerateDeviceExtensionProperties(physical, NULL, &count, props) == VK_SUCCESS)
        for (uint32_t i = 0; i < count; ++i) {
            robust2 |= !strcmp(props[i].extensionName, VK_EXT_ROBUSTNESS_2_EXTENSION_NAME);
            pipeline |= !strcmp(props[i].extensionName, VK_EXT_PIPELINE_ROBUSTNESS_EXTENSION_NAME);
        }
    free(props);
    int found = 0;
    if (robust2 && (gpu || images)) {
        VkPhysicalDeviceRobustness2FeaturesEXT offered = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT};
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &offered};
        vkGetPhysicalDeviceFeatures2(physical, &features);
        VkPhysicalDeviceRobustness2PropertiesEXT limits = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_PROPERTIES_EXT};
        VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                                  .pNext = &limits};
        vkGetPhysicalDeviceProperties2(physical, &properties);
        robust->robustImageAccess2 = images && offered.robustImageAccess2;
        found = gpu && offered.robustBufferAccess2 && enabled->robustBufferAccess &&
                limits.robustUniformBufferAccessSizeAlignment <= 16;
        if (found) {
            robust->robustBufferAccess2 = VK_TRUE;
            atomic_store(&uniform_zero, 1);
        }
        if ((found || robust->robustImageAccess2) && !robust->nullDescriptor) {
            extensions[device->enabledExtensionCount++] = VK_EXT_ROBUSTNESS_2_EXTENSION_NAME;
            robust->pNext = (void *)device->pNext;
            device->pNext = robust;
        }
    }
    if (shader && pipeline && !robust->robustBufferAccess2) {
        VkPhysicalDevicePipelineRobustnessPropertiesEXT usual = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_ROBUSTNESS_PROPERTIES_EXT};
        VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                                  .pNext = &usual};
        vkGetPhysicalDeviceProperties2(physical, &properties);
        found = usual.defaultRobustnessVertexInputs >= VK_PIPELINE_ROBUSTNESS_BUFFER_BEHAVIOR_ROBUST_BUFFER_ACCESS_EXT;
        if (found)
            enabled->robustBufferAccess = VK_FALSE;
    }
    if (mode)
        fprintf(stderr, "Constant buffer checks: %s%s\n", mode, found ? "" : " not supported, both kept");
}
