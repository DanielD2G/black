static int bind_framebuffer(Gpu *g) {
    AHardwareBuffer_Desc desc = {
        .width = g->extent.width,
        .height = g->extent.height,
        .layers = 1,
        .format = AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
        .usage = AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE |
                 AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY};
    if (AHardwareBuffer_allocate(&desc, &g->current->frame))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    PFN_vkGetAndroidHardwareBufferPropertiesANDROID properties =
        (PFN_vkGetAndroidHardwareBufferPropertiesANDROID)vkGetDeviceProcAddr(
            g->device, "vkGetAndroidHardwareBufferPropertiesANDROID");
    if (!properties)
        return VK_ERROR_EXTENSION_NOT_PRESENT;
    VkAndroidHardwareBufferPropertiesANDROID props = {
        .sType = VK_STRUCTURE_TYPE_ANDROID_HARDWARE_BUFFER_PROPERTIES_ANDROID};
    CHECK(properties(g->device, g->current->frame, &props));
    if (!props.memoryTypeBits)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkMemoryDedicatedAllocateInfo dedicated = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .image = g->current->image};
    VkImportAndroidHardwareBufferInfoANDROID import = {
        .sType = VK_STRUCTURE_TYPE_IMPORT_ANDROID_HARDWARE_BUFFER_INFO_ANDROID,
        .pNext = &dedicated,
        .buffer = g->current->frame};
    VkMemoryAllocateInfo allocation = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                       .pNext = &import,
                                       .allocationSize = props.allocationSize,
                                       .memoryTypeIndex = __builtin_ctz(props.memoryTypeBits)};
    CHECK(vkAllocateMemory(g->device, &allocation, NULL, &g->current->texture));
    return vkBindImageMemory(g->device, g->current->image, g->current->texture, 0);
}
