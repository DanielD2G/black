// Gralloc compresses a buffer only when asked with a vendor bit that the driver
// reports. On Adreno 840 a full-screen copy into an uncompressed frame takes
// 2.7 times as long as into a compressed one.
static uint64_t driver_usage(Gpu *g, int storage) {
    const char *enabled = getenv("BLACK_FRAME_USAGE");
    if (enabled && !strcmp(enabled, "0"))
        return 0;
    VkPhysicalDeviceExternalImageFormatInfo external = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
        .handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID};
    VkPhysicalDeviceImageFormatInfo2 info = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
        .pNext = &external,
        .format = VK_FORMAT_R8G8B8A8_UNORM,
        .type = VK_IMAGE_TYPE_2D,
        .tiling = VK_IMAGE_TILING_OPTIMAL,
        .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                 VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT |
                 (storage ? VK_IMAGE_USAGE_STORAGE_BIT : 0),
        .flags = g->mutable_swap ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0};
    VkAndroidHardwareBufferUsageANDROID optimal = {
        .sType = VK_STRUCTURE_TYPE_ANDROID_HARDWARE_BUFFER_USAGE_ANDROID};
    VkImageFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2,
                                      .pNext = &optimal};
    return vkGetPhysicalDeviceImageFormatProperties2(g->physical, &info, &props)
        ? 0 : optimal.androidHardwareBufferUsage;
}

static int allocate_framebuffer(Gpu *g, VkExtent3D extent, int storage) {
    AHardwareBuffer_Desc desc = {
        .width = extent.width,
        .height = extent.height,
        .layers = 1,
        .format = AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
        .usage = AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE |
                 AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY};
    if (storage)
        desc.usage |= AHARDWAREBUFFER_USAGE_GPU_DATA_BUFFER;
    uint64_t base = desc.usage;
    desc.usage |= driver_usage(g, storage);
    if (AHardwareBuffer_allocate(&desc, &g->current->frame)) {
        desc.usage = base;
        if (AHardwareBuffer_allocate(&desc, &g->current->frame))
            return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    }
    if (g->current == g->targets) {
        AHardwareBuffer_describe(g->current->frame, &desc);
        fprintf(stderr, "compat display_buffer width=%u height=%u stride=%u usage=0x%llx\n",
                desc.width, desc.height, desc.stride, (unsigned long long)desc.usage);
    }
    return VK_SUCCESS;
}

static int bind_framebuffer(Gpu *g, int storage) {
    if (!g->current->frame)
        CHECK(allocate_framebuffer(g, g->extent, storage));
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
    CHECK(allocate_device_memory(g, &allocation, &g->current->texture));
    return vkBindImageMemory(g->device, g->current->image, g->current->texture, 0);
}
