#define BLACK_QUERY_WSI 1
#define VK_USE_PLATFORM_ANDROID_KHR 1
#include <dlfcn.h>
#include <media/NdkImageReader.h>
#include <string.h>
#include "../native/dxgi.h"

static int has(const VkExtensionProperties *ext, uint32_t count, const char *name) {
    for (uint32_t i = 0; i < count; ++i)
        if (!strcmp(name, ext[i].extensionName)) return 1;
    return 0;
}

static void presentation(VkInstance instance, VkPhysicalDevice gpu) {
    // API 28 probe. Presence of these entry points permits compositor scaling,
    // but does not tell us whether a particular frame will use a display plane.
    printf("Android SurfaceControl=%d setBuffer=%d setScale=%d setPosition=%d\n",
           !!dlsym(RTLD_DEFAULT, "ASurfaceControl_createFromWindow"),
           !!dlsym(RTLD_DEFAULT, "ASurfaceTransaction_setBuffer"),
           !!dlsym(RTLD_DEFAULT, "ASurfaceTransaction_setScale"),
           !!dlsym(RTLD_DEFAULT, "ASurfaceTransaction_setPosition"));
    AImageReader *reader = NULL;
    ANativeWindow *window = NULL;
    VkSurfaceKHR surface = VK_NULL_HANDLE;
    VkPresentModeKHR modes[32];
    uint32_t count = 32;
    if (AImageReader_newWithUsage(64, 64, AIMAGE_FORMAT_RGBA_8888,
            AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE, 3, &reader) == AMEDIA_OK &&
        AImageReader_getWindow(reader, &window) == AMEDIA_OK) {
        VkAndroidSurfaceCreateInfoKHR info = {
            .sType = VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR, .window = window};
        if (vkCreateAndroidSurfaceKHR(instance, &info, NULL, &surface) != VK_SUCCESS)
            surface = VK_NULL_HANDLE;
    }
    printf("Android WSI present modes");
    if (surface && vkGetPhysicalDeviceSurfacePresentModesKHR(gpu, surface, &count, modes) == VK_SUCCESS) {
        for (uint32_t i = 0; i < count; ++i) {
            switch (modes[i]) {
            case VK_PRESENT_MODE_FIFO_KHR: printf(" FIFO"); break;
            case VK_PRESENT_MODE_MAILBOX_KHR: printf(" MAILBOX"); break;
            case VK_PRESENT_MODE_FIFO_RELAXED_KHR: printf(" FIFO_RELAXED"); break;
            case VK_PRESENT_MODE_IMMEDIATE_KHR: printf(" IMMEDIATE"); break;
            default: printf(" %d", modes[i]); break;
            }
        }
        puts("");
    } else puts(" unavailable");
    if (surface) vkDestroySurfaceKHR(instance, surface, NULL);
    if (reader) AImageReader_delete(reader);
}

static void profile_formats(VkPhysicalDevice gpu) {
    static const VkFormat extra[] = {
        VK_FORMAT_R10X6_UNORM_PACK16, VK_FORMAT_R10X6G10X6_UNORM_2PACK16,
        VK_FORMAT_A4R4G4B4_UNORM_PACK16, VK_FORMAT_A4B4G4R4_UNORM_PACK16};
    for (unsigned i = 1; i < FORMAT_COUNT12 + sizeof(extra) / sizeof(*extra); ++i) {
        VkFormat format = i < FORMAT_COUNT12 ? dxgi_format12(i) : extra[i - FORMAT_COUNT12];
        if (!format)
            continue;
        unsigned j;
        for (j = 1; j < i && j < FORMAT_COUNT12 && dxgi_format12(j) != format; ++j) {}
        if (j < i && j < FORMAT_COUNT12)
            continue;
        VkFormatProperties props;
        vkGetPhysicalDeviceFormatProperties(gpu, format, &props);
        printf("VkFormat=%d optimal=0x%x buffer=0x%x linear=0x%x\n", format,
               props.optimalTilingFeatures, props.bufferFeatures, props.linearTilingFeatures);
    }
}

// The aggregate Vulkan 1.2 features cover atomic int64, float16/int8 and
// layout support. Query them separately from the individual indexing chain.
static void shader_model(VkPhysicalDevice gpu, const VkPhysicalDeviceProperties *p,
                         const VkExtensionProperties *ext, uint32_t count) {
    if (p->apiVersion < VK_API_VERSION_1_2) {
        puts("SM6.6 Vulkan 1.2 core features unavailable");
        return;
    }
    int size_control = p->apiVersion >= VK_API_VERSION_1_3 ||
                       has(ext, count, "VK_EXT_subgroup_size_control");
    int khr = has(ext, count, "VK_KHR_compute_shader_derivatives");
    int nv = has(ext, count, "VK_NV_compute_shader_derivatives");
    VkPhysicalDeviceSubgroupSizeControlProperties sizes = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_PROPERTIES};
    VkPhysicalDeviceFloatControlsProperties fp = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FLOAT_CONTROLS_PROPERTIES,
        .pNext = size_control ? &sizes : NULL};
    VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                         .pNext = &fp};
    vkGetPhysicalDeviceProperties2(gpu, &props);
    // NDK r27 names the KHR structure by its equivalent NV alias.
    VkPhysicalDeviceComputeShaderDerivativesFeaturesNV derivatives = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_COMPUTE_SHADER_DERIVATIVES_FEATURES_NV};
    VkPhysicalDeviceSubgroupSizeControlFeatures control = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES};
    VkPhysicalDeviceVulkan12Features v = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES};
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                          .pNext = &v};
    if (khr || nv) {
        derivatives.pNext = features.pNext;
        features.pNext = &derivatives;
    }
    if (size_control) {
        control.pNext = features.pNext;
        features.pNext = &control;
    }
    vkGetPhysicalDeviceFeatures2(gpu, &features);
    printf("SM6.6 shaderBufferInt64Atomics=%u shaderSharedInt64Atomics=%u shaderInt8=%u "
           "shaderInt16=%u shaderInt64=%u shaderFloat16=%u minStorageBufferOffsetAlignment=%" PRIu64 "\n",
           v.shaderBufferInt64Atomics, v.shaderSharedInt64Atomics, v.shaderInt8, features.features.shaderInt16,
           features.features.shaderInt64, v.shaderFloat16, p->limits.minStorageBufferOffsetAlignment);
    printf("SM6.6 denormBehaviorIndependence=%u shaderDenormFlushToZeroFloat32=%u "
           "shaderDenormPreserveFloat32=%u scalarBlockLayout=%u uniformBufferStandardLayout=%u\n",
           fp.denormBehaviorIndependence, fp.shaderDenormFlushToZeroFloat32, fp.shaderDenormPreserveFloat32,
           v.scalarBlockLayout, v.uniformBufferStandardLayout);
    printf("SM6.6 subgroupSizeControl=%u computeFullSubgroups=%u minSubgroupSize=%u maxSubgroupSize=%u "
           "maxComputeWorkgroupSubgroups=%u requiredSubgroupSizeStages=0x%x shaderSubgroupExtendedTypes=%u\n",
           control.subgroupSizeControl, control.computeFullSubgroups, sizes.minSubgroupSize, sizes.maxSubgroupSize,
           sizes.maxComputeWorkgroupSubgroups, sizes.requiredSubgroupSizeStages, v.shaderSubgroupExtendedTypes);
    printf("SM6.6 VK_KHR_compute_shader_derivatives=%d VK_NV_compute_shader_derivatives=%d "
           "computeDerivativeGroupLinear=%u computeDerivativeGroupQuads=%u VK_EXT_shader_image_atomic_int64=%d\n",
           khr, nv, derivatives.computeDerivativeGroupLinear, derivatives.computeDerivativeGroupQuads,
           has(ext, count, "VK_EXT_shader_image_atomic_int64"));
    printf("VK_EXT_pageable_device_local_memory=%d VK_EXT_memory_priority=%d\n",
           has(ext, count, "VK_EXT_pageable_device_local_memory"), has(ext, count, "VK_EXT_memory_priority"));
}

static void graphics(VkPhysicalDevice gpu, const VkPhysicalDeviceProperties *p,
                     const VkExtensionProperties *ext, uint32_t count, int api11) {
    const VkPhysicalDeviceLimits *l = &p->limits;
    printf("driverVersion=0x%08x vendor=0x%x device=0x%x Vulkan=%u.%u.%u\n",
           p->driverVersion, p->vendorID, p->deviceID, VK_VERSION_MAJOR(p->apiVersion),
           VK_VERSION_MINOR(p->apiVersion), VK_VERSION_PATCH(p->apiVersion));
    printf("descriptors per stage samplers=%u sampled=%u storageImages=%u ssbo=%u ubo=%u total=%u\n",
        l->maxPerStageDescriptorSamplers, l->maxPerStageDescriptorSampledImages,
        l->maxPerStageDescriptorStorageImages, l->maxPerStageDescriptorStorageBuffers,
        l->maxPerStageDescriptorUniformBuffers, l->maxPerStageResources);
    printf("descriptors per set samplers=%u sampled=%u storageImages=%u ssbo=%u ubo=%u boundSets=%u\n",
        l->maxDescriptorSetSamplers, l->maxDescriptorSetSampledImages,
        l->maxDescriptorSetStorageImages, l->maxDescriptorSetStorageBuffers,
        l->maxDescriptorSetUniformBuffers, l->maxBoundDescriptorSets);
    printf("compute size=%u,%u,%u count=%u,%u,%u shared=%u invocations=%u\n",
           l->maxComputeWorkGroupSize[0], l->maxComputeWorkGroupSize[1], l->maxComputeWorkGroupSize[2],
           l->maxComputeWorkGroupCount[0], l->maxComputeWorkGroupCount[1], l->maxComputeWorkGroupCount[2],
           l->maxComputeSharedMemorySize, l->maxComputeWorkGroupInvocations);
    printf("tessellation generation=%u patch=%u controlIn=%u controlOut=%u patchOut=%u totalOut=%u "
           "evaluationIn=%u evaluationOut=%u\n",
           l->maxTessellationGenerationLevel, l->maxTessellationPatchSize,
           l->maxTessellationControlPerVertexInputComponents, l->maxTessellationControlPerVertexOutputComponents,
           l->maxTessellationControlPerPatchOutputComponents, l->maxTessellationControlTotalOutputComponents,
           l->maxTessellationEvaluationInputComponents, l->maxTessellationEvaluationOutputComponents);
    printf("buffers texels=%u uniform=%u storage=%u push=%u texelAlign=%" PRIu64
           " uniformAlign=%" PRIu64 " storageAlign=%" PRIu64 " samplers=%u\n",
           l->maxTexelBufferElements, l->maxUniformBufferRange, l->maxStorageBufferRange, l->maxPushConstantsSize,
           l->minTexelBufferOffsetAlignment, l->minUniformBufferOffsetAlignment, l->minStorageBufferOffsetAlignment,
           l->maxSamplerAllocationCount);
    printf("images 1D=%u 2D=%u 3D=%u cube=%u layers=%u framebuffer=%u,%u,%u samples=0x%x,0x%x,0x%x,0x%x\n",
           l->maxImageDimension1D, l->maxImageDimension2D, l->maxImageDimension3D, l->maxImageDimensionCube,
           l->maxImageArrayLayers, l->maxFramebufferWidth, l->maxFramebufferHeight, l->maxFramebufferLayers,
           l->framebufferColorSampleCounts, l->framebufferDepthSampleCounts, l->framebufferStencilSampleCounts,
           l->storageImageSampleCounts);
    printf("vertex attributes=%u bindings=%u offset=%u stride=%u output=%u fragmentInput=%u "
           "fragmentOutput=%u combined=%u indirect=%u viewports=%u anisotropy=%g\n",
           l->maxVertexInputAttributes, l->maxVertexInputBindings, l->maxVertexInputAttributeOffset,
           l->maxVertexInputBindingStride, l->maxVertexOutputComponents, l->maxFragmentInputComponents,
           l->maxFragmentOutputAttachments, l->maxFragmentCombinedOutputResources,
           l->maxDrawIndirectCount, l->maxViewports, l->maxSamplerAnisotropy);
    profile_formats(gpu);
    static const struct { const char *name; VkFormat format; } formats[] = {
        {"BC1", VK_FORMAT_BC1_RGBA_UNORM_BLOCK}, {"BC2", VK_FORMAT_BC2_UNORM_BLOCK},
        {"BC3", VK_FORMAT_BC3_UNORM_BLOCK}, {"BC4", VK_FORMAT_BC4_UNORM_BLOCK},
        {"BC5", VK_FORMAT_BC5_UNORM_BLOCK}, {"BC6H", VK_FORMAT_BC6H_UFLOAT_BLOCK},
        {"BC7", VK_FORMAT_BC7_UNORM_BLOCK}, {"ASTC4x4", VK_FORMAT_ASTC_4x4_UNORM_BLOCK},
        {"ASTC6x6", VK_FORMAT_ASTC_6x6_UNORM_BLOCK}, {"ASTC8x8", VK_FORMAT_ASTC_8x8_UNORM_BLOCK},
        {"ASTC12x12", VK_FORMAT_ASTC_12x12_UNORM_BLOCK},
        {"P010", VK_FORMAT_G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16},
        {"R10X6", VK_FORMAT_R10X6_UNORM_PACK16}, {"RG10X6", VK_FORMAT_R10X6G10X6_UNORM_2PACK16}};
    printf("optimal sampled");
    for (unsigned i = 0; i < sizeof(formats) / sizeof(*formats); ++i) {
        VkFormatProperties props;
        vkGetPhysicalDeviceFormatProperties(gpu, formats[i].format, &props);
        printf(" %s=%d", formats[i].name, !!(props.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT));
    }
    puts("");
#define HAS(name) has(ext, count, #name)
    printf("extensions portability_subset=%d 4444_formats=%d demote_to_helper=%d\n",
        HAS(VK_KHR_portability_subset), HAS(VK_EXT_4444_formats), HAS(VK_EXT_shader_demote_to_helper_invocation));
    if (!api11 || p->apiVersion < VK_API_VERSION_1_1) {
        puts("sync_fd unavailable");
        return;
    }
    shader_model(gpu, p, ext, count);
    int qcom = HAS(VK_QCOM_image_processing);
    VkPhysicalDeviceImageProcessingFeaturesQCOM processing = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_PROCESSING_FEATURES_QCOM};
    VkPhysicalDeviceImageProcessingPropertiesQCOM limits = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_PROCESSING_PROPERTIES_QCOM};
    if (qcom) {
        VkPhysicalDeviceFeatures2 f = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                        .pNext = &processing};
        VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = &limits};
        vkGetPhysicalDeviceFeatures2(gpu, &f);
        vkGetPhysicalDeviceProperties2(gpu, &props);
    }
    printf("VK_QCOM_image_processing=%d textureSampleWeighted=%u textureBoxFilter=%u "
           "textureBlockMatch=%u maxWeightFilterPhases=%u maxWeightFilterDimension=%ux%u\n",
           qcom, processing.textureSampleWeighted, processing.textureBoxFilter, processing.textureBlockMatch,
           limits.maxWeightFilterPhases, limits.maxWeightFilterDimension.width, limits.maxWeightFilterDimension.height);
    if (qcom) {
        VkFormatProperties3 rgba = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3};
        VkFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2, .pNext = &rgba};
        vkGetPhysicalDeviceFormatProperties2(gpu, VK_FORMAT_R8G8B8A8_UNORM, &props);
        printf("RGBA8 weighted=%d boxFilter=%d cubic=%d VK_EXT_filter_cubic=%d "
               "VK_KHR_format_feature_flags2=%d\n",
               !!(rgba.optimalTilingFeatures & VK_FORMAT_FEATURE_2_WEIGHT_SAMPLED_IMAGE_BIT_QCOM),
               !!(rgba.optimalTilingFeatures & VK_FORMAT_FEATURE_2_BOX_FILTER_SAMPLED_BIT_QCOM),
               !!(rgba.optimalTilingFeatures & VK_FORMAT_FEATURE_2_SAMPLED_IMAGE_FILTER_CUBIC_BIT_EXT),
               HAS(VK_EXT_filter_cubic), HAS(VK_KHR_format_feature_flags2));
    }
    int has_gpl = HAS(VK_EXT_graphics_pipeline_library);
    VkPhysicalDeviceGraphicsPipelineLibraryFeaturesEXT gpl = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_GRAPHICS_PIPELINE_LIBRARY_FEATURES_EXT};
    VkPhysicalDeviceGraphicsPipelineLibraryPropertiesEXT gpl_props = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_GRAPHICS_PIPELINE_LIBRARY_PROPERTIES_EXT};
    VkPhysicalDeviceSubgroupProperties subgroup = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES,
        .pNext = has_gpl ? &gpl_props : NULL};
    VkPhysicalDeviceMaintenance3Properties maintenance = {
        .pNext = &subgroup,
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES};
    VkPhysicalDeviceProperties2 properties = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &maintenance};
    vkGetPhysicalDeviceProperties2(gpu, &properties);
    printf("subgroup size=%u stages=0x%x operations=0x%x quadAll=%u maxPerSetDescriptors=%u\n",
           subgroup.subgroupSize, subgroup.supportedStages, subgroup.supportedOperations,
           subgroup.quadOperationsInAllStages, maintenance.maxPerSetDescriptors);
    int has_budget = HAS(VK_EXT_memory_budget);
    VkPhysicalDeviceMemoryBudgetPropertiesEXT budget = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT};
    VkPhysicalDeviceMemoryProperties2 memory = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2,
        .pNext = has_budget ? &budget : NULL};
    vkGetPhysicalDeviceMemoryProperties2(gpu, &memory);
    printf("maxMemoryAllocationSize=%" PRIu64 " maxMemoryAllocationCount=%u VK_EXT_memory_budget=%d\n",
           maintenance.maxMemoryAllocationSize, l->maxMemoryAllocationCount, has_budget);
    for (uint32_t i = 0; i < memory.memoryProperties.memoryHeapCount; ++i) {
        const VkMemoryHeap *heap = &memory.memoryProperties.memoryHeaps[i];
        printf("heap=%u size=%" PRIu64 " flags=0x%x budget=%" PRIu64 " usage=%" PRIu64 "\n",
               i, heap->size, heap->flags, budget.heapBudget[i], budget.heapUsage[i]);
    }
    for (uint32_t i = 0; i < memory.memoryProperties.memoryTypeCount; ++i) {
        const VkMemoryType *type = &memory.memoryProperties.memoryTypes[i];
        printf("memoryType=%u heap=%u flags=0x%x\n", i, type->heapIndex, type->propertyFlags);
    }
    if (p->apiVersion >= VK_API_VERSION_1_2 || HAS(VK_KHR_driver_properties)) {
        VkPhysicalDeviceDriverProperties driver = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES};
        VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &driver};
        vkGetPhysicalDeviceProperties2(gpu, &props);
        printf("driver %s %s\n", driver.driverName, driver.driverInfo);
    }
    VkPhysicalDeviceShaderDrawParametersFeatures draw = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_DRAW_PARAMETERS_FEATURES};
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &draw};
    VkPhysicalDeviceDynamicRenderingFeatures rendering = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES};
    VkPhysicalDeviceExtendedDynamicStateFeaturesEXT state = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_FEATURES_EXT};
    if (HAS(VK_KHR_dynamic_rendering)) {
        rendering.pNext = features.pNext;
        features.pNext = &rendering;
    }
    if (HAS(VK_EXT_extended_dynamic_state)) {
        state.pNext = features.pNext;
        features.pNext = &state;
    }
    if (has_gpl) {
        gpl.pNext = features.pNext;
        features.pNext = &gpl;
    }
    vkGetPhysicalDeviceFeatures2(gpu, &features);
    printf("VK_EXT_graphics_pipeline_library=%d VK_KHR_pipeline_library=%d graphicsPipelineLibrary=%u "
           "graphicsPipelineLibraryFastLinking=%u graphicsPipelineLibraryIndependentInterpolationDecoration=%u\n",
           has_gpl, HAS(VK_KHR_pipeline_library), gpl.graphicsPipelineLibrary,
           gpl_props.graphicsPipelineLibraryFastLinking, gpl_props.graphicsPipelineLibraryIndependentInterpolationDecoration);
    printf("drawIndirectCount=%d divisorEXT=%d divisorKHR=%d nonResidentStrict=%u\n",
           HAS(VK_KHR_draw_indirect_count), HAS(VK_EXT_vertex_attribute_divisor),
           HAS(VK_KHR_vertex_attribute_divisor), p->sparseProperties.residencyNonResidentStrict);
    puts("disabled Vulkan features");
#define DISABLED(field) if (!features.features.field) puts("disabled " #field)
    DISABLED(robustBufferAccess);
    DISABLED(fullDrawIndexUint32);
    DISABLED(imageCubeArray);
    DISABLED(independentBlend);
    DISABLED(geometryShader);
    DISABLED(tessellationShader);
    DISABLED(sampleRateShading);
    DISABLED(dualSrcBlend);
    DISABLED(logicOp);
    DISABLED(multiDrawIndirect);
    DISABLED(drawIndirectFirstInstance);
    DISABLED(depthClamp);
    DISABLED(depthBiasClamp);
    DISABLED(fillModeNonSolid);
    DISABLED(depthBounds);
    DISABLED(wideLines);
    DISABLED(largePoints);
    DISABLED(multiViewport);
    DISABLED(samplerAnisotropy);
    DISABLED(textureCompressionBC);
    DISABLED(occlusionQueryPrecise);
    DISABLED(pipelineStatisticsQuery);
    DISABLED(vertexPipelineStoresAndAtomics);
    DISABLED(fragmentStoresAndAtomics);
    DISABLED(shaderStorageImageExtendedFormats);
    DISABLED(shaderStorageImageMultisample);
    DISABLED(shaderStorageImageReadWithoutFormat);
    DISABLED(shaderStorageImageWriteWithoutFormat);
    DISABLED(shaderUniformBufferArrayDynamicIndexing);
    DISABLED(shaderSampledImageArrayDynamicIndexing);
    DISABLED(shaderStorageBufferArrayDynamicIndexing);
    DISABLED(shaderStorageImageArrayDynamicIndexing);
    DISABLED(shaderClipDistance);
    DISABLED(shaderCullDistance);
    DISABLED(shaderFloat64);
    DISABLED(shaderInt64);
    DISABLED(shaderInt16);
    DISABLED(sparseBinding);
    DISABLED(sparseResidencyBuffer);
    DISABLED(sparseResidencyImage2D);
    DISABLED(sparseResidencyImage3D);
#undef DISABLED
    printf("shaderDrawParameters=%u dynamicRendering=%u extendedDynamicState=%u\n",
           draw.shaderDrawParameters, rendering.dynamicRendering, state.extendedDynamicState);
    VkPhysicalDeviceExternalFenceInfo fi = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_FENCE_INFO,
        .handleType = VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT};
    VkPhysicalDeviceExternalSemaphoreInfo si = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO,
        .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT};
    VkExternalFenceProperties fp = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_FENCE_PROPERTIES};
    VkExternalSemaphoreProperties sp = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_SEMAPHORE_PROPERTIES};
    if (HAS(VK_KHR_external_fence_fd)) vkGetPhysicalDeviceExternalFenceProperties(gpu, &fi, &fp);
    if (HAS(VK_KHR_external_semaphore_fd)) vkGetPhysicalDeviceExternalSemaphoreProperties(gpu, &si, &sp);
    printf("sync_fd fence import=%d export=%d semaphore import=%d export=%d\n",
        !!(fp.externalFenceFeatures & VK_EXTERNAL_FENCE_FEATURE_IMPORTABLE_BIT),
        !!(fp.externalFenceFeatures & VK_EXTERNAL_FENCE_FEATURE_EXPORTABLE_BIT),
        !!(sp.externalSemaphoreFeatures & VK_EXTERNAL_SEMAPHORE_FEATURE_IMPORTABLE_BIT),
        !!(sp.externalSemaphoreFeatures & VK_EXTERNAL_SEMAPHORE_FEATURE_EXPORTABLE_BIT));
#undef HAS
}

// Use the same adapter enumeration, format tables and physical device gate as Black.
static int report(const Adapter *a, int api11) {
    VkPhysicalDevice gpu = a->physical;
    VkPhysicalDeviceProperties p;
    VkPhysicalDeviceFeatures f;
    vkGetPhysicalDeviceProperties(gpu, &p);
    vkGetPhysicalDeviceFeatures(gpu, &f);
    printf("%s  Black D3D12 physical prerequisites %s\n", p.deviceName, a->d3d12 & 4 ? "OK" : "missing");
    printf("graphics queue timestampValidBits=%u timestampPeriod=%g occlusionQueryPrecise=%u\n",
           a->timestamp_bits, a->timestamp_ns, f.occlusionQueryPrecise);
#define LIMIT(name, min) if (p.limits.name < min) printf("missing " #name "=%u need=%u\n", p.limits.name, min)
#define NEED(expr, name) if (!(expr)) puts("missing " name)
    NEED(p.apiVersion >= VK_API_VERSION_1_1, "Vulkan 1.1");
    NEED(a->queue_flags & VK_QUEUE_COMPUTE_BIT, "graphics queue with compute");
    NEED(a->d3d12 & 1, "RGBA8 color attachment and transfers");
    VkFormatProperties rgba;
    vkGetPhysicalDeviceFormatProperties(gpu, VK_FORMAT_R8G8B8A8_UNORM, &rgba);
    NEED(rgba.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT, "RGBA8 sampled image");
    LIMIT(maxImageDimension2D, 16384);
    LIMIT(maxImageArrayLayers, 2048);
    LIMIT(maxColorAttachments, 8);
    LIMIT(maxComputeWorkGroupInvocations, 1024);
    LIMIT(maxPerStageDescriptorSamplers, 16);
    LIMIT(maxPerStageDescriptorSampledImages, 128);
    LIMIT(maxPerStageDescriptorStorageBuffers, 8);
    LIMIT(maxPerStageDescriptorStorageImages, 8);
    NEED(f.independentBlend, "independentBlend");
    NEED(f.fragmentStoresAndAtomics, "fragmentStoresAndAtomics");
    NEED(f.geometryShader, "geometryShader");
    NEED(f.tessellationShader, "tessellationShader");
    uint32_t count = 0;
    if (vkEnumerateDeviceExtensionProperties(gpu, NULL, &count, NULL))
        return 1;
    VkExtensionProperties *ext = calloc(count, sizeof(*ext));
    if (!ext || vkEnumerateDeviceExtensionProperties(gpu, NULL, &count, ext)) {
        free(ext);
        return 1;
    }
    graphics(gpu, &p, ext, count, api11);
    int indexing = p.apiVersion >= VK_API_VERSION_1_2;
    for (uint32_t j = 0; j < count; ++j)
        indexing |= !strcmp(VK_EXT_DESCRIPTOR_INDEXING_EXTENSION_NAME, ext[j].extensionName);
    if (indexing && api11 && p.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceDescriptorIndexingFeatures features = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_FEATURES};
        VkPhysicalDeviceFeatures2 info = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                         .pNext = &features};
        vkGetPhysicalDeviceFeatures2(gpu, &info);
        NEED(features.runtimeDescriptorArray, "runtimeDescriptorArray");
        NEED(features.descriptorBindingPartiallyBound, "descriptorBindingPartiallyBound");
        NEED(features.shaderSampledImageArrayNonUniformIndexing, "sampled image nonuniform indexing");
        NEED(features.shaderStorageImageArrayNonUniformIndexing, "storage image nonuniform indexing");
        NEED(features.shaderStorageBufferArrayNonUniformIndexing, "storage buffer nonuniform indexing");
        NEED(features.shaderUniformBufferArrayNonUniformIndexing, "uniform buffer nonuniform indexing");
        VkPhysicalDeviceDescriptorIndexingProperties limits = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_PROPERTIES};
        VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                             .pNext = &limits};
        vkGetPhysicalDeviceProperties2(gpu, &props);
        printf("indexed set samplers=%u sampled=%u storageImages=%u ssbo=%u ubo=%u\n",
               limits.maxDescriptorSetUpdateAfterBindSamplers, limits.maxDescriptorSetUpdateAfterBindSampledImages,
               limits.maxDescriptorSetUpdateAfterBindStorageImages, limits.maxDescriptorSetUpdateAfterBindStorageBuffers,
               limits.maxDescriptorSetUpdateAfterBindUniformBuffers);
        printf("indexed stage capacities (sparse heap) sampled=%u storageImages=%u ssbo=%u ubo=%u "
               "samplers=%u total=%u pool=%u\n",
               limits.maxPerStageDescriptorUpdateAfterBindSampledImages,
               limits.maxPerStageDescriptorUpdateAfterBindStorageImages,
               limits.maxPerStageDescriptorUpdateAfterBindStorageBuffers,
               limits.maxPerStageDescriptorUpdateAfterBindUniformBuffers,
               limits.maxPerStageDescriptorUpdateAfterBindSamplers,
               limits.maxPerStageUpdateAfterBindResources,
               limits.maxUpdateAfterBindDescriptorsInAllPools);
    } else {
        puts("missing descriptor indexing for dynamic SM 6.6 heaps");
    }
    const char *names[] = {"VK_ANDROID_external_memory_android_hardware_buffer",
        "VK_EXT_queue_family_foreign", "VK_KHR_external_semaphore_fd",
        "VK_EXT_image_sliced_view_of_3d", "VK_EXT_shader_viewport_index_layer",
        "VK_KHR_shader_maximal_reconvergence"};
    for (unsigned i = 0; i < sizeof(names) / sizeof(*names); i++) {
        int found = 0;
        for (uint32_t j = 0; j < count; j++)
            found |= !strcmp(names[i], ext[j].extensionName);
        if (i == 3 && found) {
            VkPhysicalDeviceImageSlicedViewOf3DFeaturesEXT sliced = {
                .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_SLICED_VIEW_OF_3D_FEATURES_EXT};
            VkPhysicalDeviceFeatures2 info = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &sliced};
            if (api11 && p.apiVersion >= VK_API_VERSION_1_1)
                vkGetPhysicalDeviceFeatures2(gpu, &info);
            found = sliced.imageSlicedViewOf3D;
        }
        if (!found)
            printf("%s %s\n", i < 2 ? "display missing" : i == 3 ? "fallback compact volumes" : "optional missing", names[i]);
    }
    free(ext);
    if (a->d24_format12 == VK_FORMAT_D32_SFLOAT_S8_UINT)
        puts("fallback D24S8 via D32S8");
    else if (!a->d24_format12)
        puts("missing D24S8 and D32S8 attachments");
    if (!f.textureCompressionBC)
        puts("optional missing textureCompressionBC");
    if (!f.sparseBinding)
        puts("fallback dense reserved resources");
    if (!a->timestamp_bits)
        puts("optional missing timestamp queries");
    for (unsigned i = 0; i < MSAA_FORMATS; ++i)
        if (!(a->d3d12 & msaa_formats12[i].bit))
            printf("optional missing MSAA 4x VkFormat=%d\n", msaa_formats12[i].format);
    for (unsigned i = 0; i < ARRAY_STORAGE_FORMATS12; ++i)
        if (!(a->d3d12 & ARRAY_STORAGE12(i)))
            printf("optional missing array storage VkFormat=%d\n", array_storage_formats12[i]);
    const unsigned volumes[] = {61, 26, 34, 54, 10, 41, 16, 2, 28};
    for (unsigned i = 0; i < sizeof(volumes) / sizeof(*volumes); i++) {
        VkImageFormatProperties props;
        if (vkGetPhysicalDeviceImageFormatProperties(gpu, dxgi_format12(volumes[i]), VK_IMAGE_TYPE_3D,
            VK_IMAGE_TILING_OPTIMAL, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_STORAGE_BIT |
            VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT, 0, &props))
            printf("optional missing 3D UAV DXGI=%u\n", volumes[i]);
    }
    return 0;
}

int main(void) {
    Catalog *catalog;
    uint32_t count;
    int rc = black_catalog_open(&catalog, &count);
    if (rc || !count) {
        fprintf(stderr, "No Vulkan graphics adapter, status=%d\n", rc);
        return 1;
    }
    for (uint32_t i = 0; i < count; ++i) {
        presentation(catalog->instance, catalog->items[i].physical);
        rc |= report(&catalog->items[i], catalog->api11);
    }
    black_catalog_release(catalog);
    // The WSI probe loads Android media and graphics workers. Avoid running
    // DSO finalizers against those threads after all owned objects are gone.
    if (fflush(stdout))
        rc = 1;
    _Exit(rc);
}
