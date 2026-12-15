#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef BLACK_DISPLAY
#define VK_USE_PLATFORM_ANDROID_KHR
#include <android/hardware_buffer.h>
#include <unistd.h>
#include "presenter.h"
#endif
#include <vulkan/vulkan.h>
#include "dxgi.h"

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    void *mapped;
    size_t size;
} HostBuffer;

typedef struct {
    VkImage image;
    VkImageLayout layout;
    uint32_t levels;
    VkDeviceMemory texture;
    VkImageView view, srgb_view;
    VkFramebuffer fb, srgb_fb;
#ifdef BLACK_DISPLAY
    AHardwareBuffer *frame;
    int release_fd;
#endif
} Target;

typedef struct Surface12 {
    struct Surface12 *next, **prev;
    Target target;
    VkExtent3D extent;
    VkFormat format;
    VkImageType type;
    VkSampleCountFlagBits samples;
    uint32_t missing_mips, layers;
    VkImageView alternate;
    uint32_t format12, usage, srv[2];
    uint64_t batch;
    // Arrays only use UNDEFINED and the two TRANSFER layouts, per D3D12 subresource.
    uint8_t layouts[];
} Surface12;

enum { MAX_COLORS11 = 4, MAX_COLORS12 = 8 };
typedef struct {
    uint32_t count, program;
    Surface12 *targets[MAX_COLORS12];
} Colors12;
typedef struct {
    uint32_t count, ids[MAX_COLORS11];
    VkFormat formats[MAX_COLORS11];
} Colors11;

typedef struct Gpu {
#ifdef BLACK_DISPLAY
    BlackPresenter *presenter;
    int previous, waiting, buffered;
    struct {
        int frames;
        int64_t first, last, end, record, submit, send, feedback, gpu;
    } timing;
    struct {
        uint32_t submitted, previous;
        int64_t submit, send, feedback, gpu;
    } sample12;
    VkSemaphore exported, imported;
    PFN_vkGetSemaphoreFdKHR export_fd;
    PFN_vkImportSemaphoreFdKHR import_fd;
    uint32_t family;
#endif
    Catalog *catalog;
    const Adapter *adapter;
    VkPhysicalDevice physical;
    VkDevice device;
    VkQueue queue;
    VkCommandPool pool;
    VkCommandBuffer cmd;
    VkFence ready;
    Target targets[3], *current;
    uint32_t target_count;
    uint32_t target_id11;
    uint32_t depth_id11, depth_face11;
    struct DepthPair *depth_pairs;
    VkFormat format11;
    Colors11 colors11;
    Colors12 colors12;
    Target *rendering11[MAX_COLORS11];
    int mutable_swap;
#ifdef __APPLE__
    int lab_pad;
#endif
    HostBuffer readback;
    struct Heap12 *heaps12;
    Surface12 *surfaces12, *retired_surfaces12, *draw_surface, *draw_depth12, *resolve_bgra12;
    int retired12, host_write12, depth_read12;
    struct Draw *draw;
    struct Compute11 *compute11;
    struct Geometry *geometry;
    struct Material *material;
    uint64_t vertex_checked, vertex_supported;
    uint8_t sample_support[100];
    uint8_t samples_checked12;
    uint16_t sample_formats12;
    uint8_t volumes_checked12;
    uint32_t volume_formats12;
    VkImageFormatProperties volume_limits12[18];
    VkImageFormatProperties color_limits12[EXTRA_COLORS12][4];
    struct QueryPage *queries, *writing;
    struct Query12 *retired_queries12;
    uint64_t tick_mask, tick_hz;
    uint64_t batch;
    int rendering, layer_output, maximal;
    uint32_t max_divisor, zero_divisor;
    VkExtent3D extent;
    VkFormat target_format;
    size_t offset, pitch;
    int recording, copied, pending, readable;
    VkImageFormatProperties mip_limits12[100];
} Gpu;

#define CHECK(expr)                                                                                    \
    do {                                                                                               \
        VkResult result = (expr);                                                                      \
        if (result != VK_SUCCESS)                                                                      \
            return result;                                                                             \
    } while (0)

static void free_host_buffer(VkDevice device, HostBuffer *buffer) {
    if (buffer->mapped)
        vkUnmapMemory(device, buffer->memory);
    vkDestroyBuffer(device, buffer->buffer, NULL);
    vkFreeMemory(device, buffer->memory, NULL);
}

static void collect_heaps12(Gpu *g, int all);
static void collect_surfaces12(Gpu *g, int all);
static void collect_queries12(Gpu *g);
static void free_queries(Gpu *g);
static void reset_queries(Gpu *g);
static int collect_queries(Gpu *g);
static void free_draw(Gpu *g);
static void free_compute11(Gpu *g);
static void free_geometry(Gpu *g);
static void free_material(Gpu *g);

void black_gpu_destroy(Gpu *g) {
    if (!g)
        return;
    if (g->device) {
        vkDeviceWaitIdle(g->device);
#ifdef BLACK_DISPLAY
        black_present_close(g->presenter);
        vkDestroySemaphore(g->device, g->exported, NULL);
        vkDestroySemaphore(g->device, g->imported, NULL);
#endif
        vkDestroyFence(g->device, g->ready, NULL);
        vkDestroyCommandPool(g->device, g->pool, NULL);
        free_queries(g);
        collect_queries12(g);
        collect_surfaces12(g, 1);
        free_draw(g);
        free_compute11(g);
        free_geometry(g);
        free_material(g);
        collect_heaps12(g, 1);
        free_host_buffer(g->device, &g->readback);
        for (uint32_t i = 0; i < g->target_count; ++i) {
            Target *target = &g->targets[i];
            vkDestroyImage(g->device, target->image, NULL);
            vkFreeMemory(g->device, target->texture, NULL);
#ifdef BLACK_DISPLAY
            if (target->frame)
                AHardwareBuffer_release(target->frame);
            if (target->release_fd >= 0)
                close(target->release_fd);
#endif
        }
        vkDestroyDevice(g->device, NULL);
    }
    black_catalog_release(g->catalog);
    free(g);
}

#ifndef VK_KHR_shader_maximal_reconvergence
#define VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME "VK_KHR_shader_maximal_reconvergence"
#define VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_MAXIMAL_RECONVERGENCE_FEATURES_KHR ((VkStructureType)1000434000)
typedef struct {
    VkStructureType sType;
    void *pNext;
    VkBool32 shaderMaximalReconvergence;
} VkPhysicalDeviceShaderMaximalReconvergenceFeaturesKHR;
#endif

static const char *input_features(Gpu *g) {
    VkPhysicalDevice physical = g->physical;
    uint32_t count = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) || !count)
        return NULL;
    VkExtensionProperties *props = calloc(count, sizeof(*props));
    if (!props)
        return NULL;
    int divisor = 0, khr = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, props) == VK_SUCCESS) {
        for (uint32_t i = 0; i < count; ++i) {
#ifdef BLACK_SSBO_DXIL
            if (!strcmp(props[i].extensionName, VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME))
                g->maximal = 1;
#endif
            if (!strcmp(props[i].extensionName, VK_EXT_SHADER_VIEWPORT_INDEX_LAYER_EXTENSION_NAME))
                g->layer_output = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME))
                divisor = props[i].specVersion >= 3;
            if (!strcmp(props[i].extensionName, VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME))
                khr = 1;
        }
    }
    free(props);
    if ((!divisor && !khr) || !g->catalog->api11)
        return NULL;
    VkPhysicalDeviceProperties basic;
    vkGetPhysicalDeviceProperties(physical, &basic);
    if (basic.apiVersion < VK_API_VERSION_1_1)
        return NULL;
    VkPhysicalDeviceVertexAttributeDivisorFeaturesEXT support = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_EXT};
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                          .pNext = &support};
    vkGetPhysicalDeviceFeatures2(physical, &features);
    if (!support.vertexAttributeInstanceRateDivisor)
        return NULL;
    VkPhysicalDeviceVertexAttributeDivisorPropertiesEXT limits = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_PROPERTIES_EXT};
    VkPhysicalDeviceVertexAttributeDivisorPropertiesKHR promoted = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_PROPERTIES_KHR};
    VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = khr ? (void *)&promoted : (void *)&limits};
    vkGetPhysicalDeviceProperties2(physical, &properties);
    g->max_divisor = khr ? promoted.maxVertexAttribDivisor : limits.maxVertexAttribDivisor;
    g->zero_divisor = support.vertexAttributeInstanceRateZeroDivisor;
    return khr ? VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME : VK_EXT_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME;
}

int black_gpu_input_rate(const Gpu *g, uint32_t rate) {
    return rate <= 1 || (g && (rate == UINT32_MAX ? g->zero_divisor : rate <= g->max_divisor));
}

int black_gpu_layer_output(const Gpu *g) { return g && g->layer_output; }

int black_gpu_create(Gpu **out, Catalog *catalog, uint32_t index, int capabilities_only) {
    if (!catalog || index >= catalog->count)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    Gpu *g = *out = calloc(1, sizeof(Gpu));
    if (!g)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    g->current = g->targets;
    g->target_count = 1;
    g->target_id11 = UINT32_MAX;
    g->depth_id11 = UINT32_MAX;
#ifdef BLACK_DISPLAY
    for (size_t i = 0; i < sizeof(g->targets) / sizeof(Target); ++i)
        g->targets[i].release_fd = -1;
#endif
    g->catalog = catalog;
    ++catalog->refs;
    const Adapter *adapter = &catalog->items[index];
    g->physical = adapter->physical;
    g->adapter = adapter;
    const char *divisor_extension = input_features(g);
    if (adapter->timestamp_bits && adapter->timestamp_bits <= 64 && adapter->timestamp_ns > 0.0f) {
        g->tick_mask = UINT64_MAX >> (64 - adapter->timestamp_bits);
        g->tick_hz = (uint64_t)(1e9 / adapter->timestamp_ns + 0.5);
    }
    if (capabilities_only)
        return VK_SUCCESS;
    uint32_t family = adapter->family;
    float priority = 1.0f;
    VkDeviceQueueCreateInfo q = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                                 .queueFamilyIndex = family,
                                 .queueCount = 1,
                                 .pQueuePriorities = &priority};
    VkPhysicalDeviceFeatures enabled = {.textureCompressionBC = adapter->bc,
                                        .tessellationShader = adapter->tessellation,
                                        .imageCubeArray = adapter->cube_array,
                                        .fragmentStoresAndAtomics = adapter->pixel_store11,
                                        .independentBlend = !!(adapter->d3d12 & INDEPENDENT_BLEND12),
                                        .depthClamp = !!(adapter->d3d12 & DEPTH_CLAMP12),
                                        .samplerAnisotropy = adapter->max_anisotropy > 0};
    VkDeviceCreateInfo device = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                                 .pEnabledFeatures = &enabled,
                                 .queueCreateInfoCount = 1,
                                 .pQueueCreateInfos = &q};
    const char *extensions[6];
#ifdef BLACK_DISPLAY
    extensions[device.enabledExtensionCount++] = VK_ANDROID_EXTERNAL_MEMORY_ANDROID_HARDWARE_BUFFER_EXTENSION_NAME;
    extensions[device.enabledExtensionCount++] = VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME;
    extensions[device.enabledExtensionCount++] = VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME;
    g->family = family;
#endif
    if (g->layer_output)
        extensions[device.enabledExtensionCount++] = VK_EXT_SHADER_VIEWPORT_INDEX_LAYER_EXTENSION_NAME;
    VkPhysicalDeviceVertexAttributeDivisorFeaturesEXT divisor = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_EXT,
        .vertexAttributeInstanceRateDivisor = VK_TRUE,
        .vertexAttributeInstanceRateZeroDivisor = g->zero_divisor};
    if (divisor_extension) {
        extensions[device.enabledExtensionCount++] = divisor_extension;
        device.pNext = &divisor;
    }
    VkPhysicalDeviceShaderMaximalReconvergenceFeaturesKHR maximal = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_MAXIMAL_RECONVERGENCE_FEATURES_KHR};
    if (g->maximal && g->catalog->api11) {
        VkPhysicalDeviceProperties props;
        vkGetPhysicalDeviceProperties(g->physical, &props);
        if (props.apiVersion >= VK_API_VERSION_1_1) {
            VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                                  .pNext = &maximal};
            vkGetPhysicalDeviceFeatures2(g->physical, &features);
            if (maximal.shaderMaximalReconvergence) {
                extensions[device.enabledExtensionCount++] = VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME;
                maximal.pNext = (void *)device.pNext;
                device.pNext = &maximal;
            }
        }
    }
    g->maximal = maximal.shaderMaximalReconvergence;
    device.ppEnabledExtensionNames = extensions;
    CHECK(vkCreateDevice(g->physical, &device, NULL, &g->device));
    vkGetDeviceQueue(g->device, family, 0, &g->queue);
    VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                                    .queueFamilyIndex = family,
                                    .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
    CHECK(vkCreateCommandPool(g->device, &pool, NULL, &g->pool));
    VkCommandBufferAllocateInfo cmd = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                                       .commandPool = g->pool,
                                       .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                                       .commandBufferCount = 1};
    CHECK(vkAllocateCommandBuffers(g->device, &cmd, &g->cmd));
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    CHECK(vkCreateFence(g->device, &fence, NULL, &g->ready));
    fprintf(stderr, "Vulkan GPU: %s\n", adapter->info.name);
    return VK_SUCCESS;
}

static int allocate_on_heap(Gpu *g, VkMemoryRequirements req, VkMemoryPropertyFlags flags,
                            VkDeviceMemory *out, uint32_t *heap) {
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    for (uint32_t i = 0; i < props.memoryTypeCount; i++) {
        if ((req.memoryTypeBits & (1u << i)) && (props.memoryTypes[i].propertyFlags & flags) == flags) {
            VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                         .allocationSize = req.size,
                                         .memoryTypeIndex = i};
            if (heap)
                *heap = props.memoryTypes[i].heapIndex;
            return vkAllocateMemory(g->device, &info, NULL, out);
        }
    }
    return VK_ERROR_FEATURE_NOT_PRESENT;
}

static int allocate(Gpu *g, VkMemoryRequirements req, VkMemoryPropertyFlags flags,
                    VkDeviceMemory *out) {
    return allocate_on_heap(g, req, flags, out, NULL);
}

#ifdef BLACK_DISPLAY
#include "../android/texture.h"

static int mutable_frame(Gpu *g, const VkImageCreateInfo *image) {
    VkPhysicalDeviceExternalImageFormatInfo external = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
        .handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID};
    VkPhysicalDeviceImageFormatInfo2 info = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
        .pNext = &external,
        .format = image->format,
        .type = image->imageType,
        .tiling = image->tiling,
        .usage = image->usage,
        .flags = VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT};
    VkExternalImageFormatProperties memory = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES};
    VkImageFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2,
                                      .pNext = &memory};
    return vkGetPhysicalDeviceImageFormatProperties2(g->physical, &info, &props) == VK_SUCCESS &&
           (memory.externalMemoryProperties.externalMemoryFeatures &
            VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT);
}
#endif

int black_gpu_target11(Gpu *g, uint32_t width, uint32_t height, uint32_t format) {
    if (g->current->image || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (format != 28 && format != 87)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
#ifdef BLACK_DISPLAY
    if (format != 28)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
#endif
    g->target_format = format == 87 ? VK_FORMAT_B8G8R8A8_UNORM : VK_FORMAT_R8G8B8A8_UNORM;
    g->extent = (VkExtent3D){width, height, 1};
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                               .imageType = VK_IMAGE_TYPE_2D,
                               .format = g->target_format,
                               .extent = g->extent,
                               .mipLevels = 1,
                               .arrayLayers = 1,
                               .samples = VK_SAMPLE_COUNT_1_BIT,
                               .tiling = VK_IMAGE_TILING_OPTIMAL,
                               .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT |
                                        VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                                        VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT};
#ifdef BLACK_DISPLAY
    VkExternalMemoryImageCreateInfo external = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
        .handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID};
    image.pNext = &external;
    image.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
#endif
    if (g->current == g->targets) {
        g->mutable_swap = format == 28 && g->adapter->color11[1];
#ifdef BLACK_DISPLAY
        g->mutable_swap = g->mutable_swap && mutable_frame(g, &image);
#endif
    }
    if (g->mutable_swap)
        image.flags = VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    CHECK(vkCreateImage(g->device, &image, NULL, &g->current->image));
#ifdef BLACK_DISPLAY
    return bind_framebuffer(g);
#else
    VkMemoryRequirements req;
    vkGetImageMemoryRequirements(g->device, g->current->image, &req);
    CHECK(allocate(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &g->current->texture));
    return vkBindImageMemory(g->device, g->current->image, g->current->texture, 0);
#endif
}

int black_gpu_target(Gpu *g, uint32_t width, uint32_t height) {
    return black_gpu_target11(g, width, height, 28);
}

static int host_buffer(Gpu *g, HostBuffer *b, size_t size, VkBufferUsageFlags usage) {
    if (b->buffer || !size || size > (64u << 20))
        return VK_ERROR_INITIALIZATION_FAILED;
    b->size = size;
    VkBufferCreateInfo buffer = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = usage};
    CHECK(vkCreateBuffer(g->device, &buffer, NULL, &b->buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(g->device, b->buffer, &req);
    CHECK(allocate(g, req, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                   &b->memory));
    CHECK(vkBindBufferMemory(g->device, b->buffer, b->memory, 0));
    return vkMapMemory(g->device, b->memory, 0, VK_WHOLE_SIZE, 0, &b->mapped);
}

int black_gpu_staging_bytes(Gpu *g, size_t size) {
    return host_buffer(g, &g->readback, size, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
}

int black_gpu_staging(Gpu *g) {
    return black_gpu_staging_bytes(g, g->extent.width * g->extent.height * 4);
}

static const VkImageSubresourceRange rgba = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
static int begin(Gpu *g) {
    if (g->pending)
        return VK_NOT_READY;
    if (!g->recording) {
        CHECK(vkResetCommandPool(g->device, g->pool, 0));
        VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                          .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
        CHECK(vkBeginCommandBuffer(g->cmd, &begin));
        ++g->batch;
        if (g->queries)
            reset_queries(g);
        g->recording = 1;
    }
    return VK_SUCCESS;
}

static VkAccessFlags image_access(VkImageLayout layout) {
    switch (layout) {
    case VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL:
        return VK_ACCESS_TRANSFER_READ_BIT;
    case VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL:
        return VK_ACCESS_TRANSFER_WRITE_BIT;
    case VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL:
        return VK_ACCESS_SHADER_READ_BIT;
    case VK_IMAGE_LAYOUT_GENERAL:
        return VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
    case VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:
        return VK_ACCESS_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
    default:
        return 0;
    }
}

static VkPipelineStageFlags image_stage(const Gpu *g, VkImageLayout layout) {
    if (layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL)
        return g->adapter->shader_stages;
    if (layout == VK_IMAGE_LAYOUT_GENERAL)
        return VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    return layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL
               ? VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT
               : VK_PIPELINE_STAGE_TRANSFER_BIT;
}

static VkImageMemoryBarrier image_transition(Target *target, VkImageLayout layout) {
    VkImageSubresourceRange range = rgba;
    if (target->levels > 1)
        range.levelCount = target->levels;
    return (VkImageMemoryBarrier){
        .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .oldLayout = target->layout,
        .newLayout = layout,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .srcAccessMask = image_access(target->layout),
        .dstAccessMask = image_access(layout),
        .image = target->image,
        .subresourceRange = range};
}

static void end_draw(Gpu *g) {
    if (!g->rendering)
        return;
    vkCmdEndRenderPass(g->cmd);
    g->rendering = 0;
    if (g->rendering11[0]) {
        // Material uploads, copies and descriptors share shader-read layout between operations.
        VkImageMemoryBarrier barriers[MAX_COLORS11];
        unsigned n = 0;
        while (n < MAX_COLORS11 && g->rendering11[n]) {
            Target *target = g->rendering11[n];
            barriers[n] = image_transition(target, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            target->layout = barriers[n].newLayout;
            g->rendering11[n++] = NULL;
        }
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
                             g->adapter->shader_stages, 0, 0, NULL, 0, NULL, n, barriers);
    }
}

static int prepare_image_range(Gpu *g, Target *target, VkImageLayout layout, int disjoint,
                               uint32_t layer, uint32_t mip) {
#ifdef BLACK_DISPLAY
    if (g->exported && !g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
#endif
    CHECK(begin(g));
    end_draw(g);
    if (disjoint && target->layout == layout)
        return VK_SUCCESS;
    VkImageMemoryBarrier barrier = image_transition(target, layout);
    barrier.subresourceRange.baseArrayLayer = layer;
    barrier.subresourceRange.baseMipLevel = mip;
    VkPipelineStageFlags src_stage = image_stage(g, target->layout);
#ifdef BLACK_DISPLAY
    if (target->frame && target->layout == VK_IMAGE_LAYOUT_GENERAL) {
        src_stage = VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT;
        barrier.srcAccessMask = 0;
        barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT;
        barrier.dstQueueFamilyIndex = g->family;
    }
#endif
    vkCmdPipelineBarrier(g->cmd, src_stage, image_stage(g, layout), 0, 0,
                         NULL, 0, NULL, 1, &barrier);
    target->layout = layout;
    return VK_SUCCESS;
}

static int prepare_image_access(Gpu *g, Target *target, VkImageLayout layout, int disjoint) {
    return prepare_image_range(g, target, layout, disjoint, 0, 0);
}

static int prepare_image(Gpu *g, Target *target, VkImageLayout layout) {
    return prepare_image_access(g, target, layout, 0);
}

static int prepare(Gpu *g, VkImageLayout layout) {
    return prepare_image(g, g->current, layout);
}

static int selected_color12(const Gpu *g, const Surface12 *s) {
    for (unsigned i = 1; i < g->colors12.count; ++i)
        if (s == g->colors12.targets[i])
            return 1;
    return s == g->draw_surface;
}

static void select_surface(Gpu *g, Surface12 *surface, Surface12 *depth) {
    if (g->draw_surface != surface || g->draw_depth12 != depth || g->format11 || g->colors12.count) {
        end_draw(g);
        g->colors12.count = 0;
        g->draw_surface = surface;
        g->draw_depth12 = depth;
        g->target_id11 = UINT32_MAX;
        g->colors11.count = 0;
        g->format11 = VK_FORMAT_UNDEFINED;
    }
}

static const VkImageSubresourceRange depth_range12 = {VK_IMAGE_ASPECT_DEPTH_BIT, 0, 1, 0, 1};
static VkImageSubresourceRange dsv_range12(const Surface12 *s) {
    VkImageSubresourceRange range = depth_range12;
    if (s->format == VK_FORMAT_D32_SFLOAT_S8_UINT)
        range.aspectMask |= VK_IMAGE_ASPECT_STENCIL_BIT;
    return range;
}

int black_surface_clear_depth12(Gpu *g, Surface12 *s, float depth);
#include "depth.h"
#include "material.h"
#include "attachment11.h"
#include "depth11.h"
#include "geometry.h"
#include "draw.h"
#include "compute11.h"

static void clear_rendering(Gpu *g, VkClearValue value) {
    VkClearAttachment attachment = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT, .clearValue = value};
    VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
    vkCmdClearAttachments(g->cmd, 1, &attachment, 1, &rect);
}

static int clear_target(Gpu *g, Surface12 *surface, const float *color) {
    Target *target = surface ? &surface->target : g->current;
    select_surface(g, surface, g->rendering && g->draw_surface == surface ? g->draw_depth12 : NULL);
    if (!target->image)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkClearValue value;
    memcpy(value.color.float32, color, sizeof(value.color.float32));
    if (g->rendering) {
        clear_rendering(g, value);
        return VK_SUCCESS;
    }
    VkFormat format = surface ? surface->format : g->target_format;
    if (g->draw && (!surface || target->view) &&
        (format == VK_FORMAT_R8G8B8A8_UNORM || format == VK_FORMAT_B8G8R8A8_UNORM ||
         format == VK_FORMAT_R16G16B16A16_SFLOAT || extra_color12(format) != EXTRA_COLORS12) &&
        g->draw->clear[pass_index(g, format)])
        return begin_draw(g, &value);
    CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    vkCmdClearColorImage(g->cmd, target->image, target->layout, &value.color, 1, &rgba);
    return VK_SUCCESS;
}

static int clear_selected11(Gpu *g, const float *color) {
    if (!g->format11)
        return clear_target(g, NULL, color);
    VkClearValue value;
    memcpy(value.color.float32, color, sizeof(value.color.float32));
    if (g->rendering) {
        clear_rendering(g, value);
        return VK_SUCCESS;
    }
    if (!g->draw)
        g->draw = calloc(1, sizeof(struct Draw));
    if (!g->draw)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    CHECK(render_pass(g, g->draw, g->format11));
    return begin_draw(g, &value);
}

int black_gpu_clear_target11(Gpu *g, uint32_t id, uint32_t format, const float *color) {
    if (!g || !color || format == UINT32_MAX || (id == UINT32_MAX && !g->current->image))
        return VK_ERROR_INITIALIZATION_FAILED;
    Colors11 colors = g->colors11;
    Colors12 colors12 = g->colors12;
    uint32_t previous = g->target_id11;
    uint32_t depth = g->depth_id11;
    VkFormat view = g->format11;
    Surface12 *surface = g->draw_surface, *depth12 = g->draw_depth12;
    CHECK(black_gpu_set_target11(g, id, format));
    int temporary = colors.count || previous != id || view != g->format11 || surface || depth12;
    if (!temporary && !g->rendering && depth != UINT32_MAX) {
        // A standalone DSV may be bound while a different-sized color view is cleared.
        const Resource *dsv = &g->material->objects[depth];
        const Resource *rtv = id == UINT32_MAX ? NULL : &g->material->objects[id];
        temporary = dsv->width != (rtv ? rtv->width : g->extent.width) ||
                    dsv->height != (rtv ? rtv->height : g->extent.height);
    }
    if (temporary)
        g->depth_id11 = UINT32_MAX;
    int rc = clear_selected11(g, color);
    if (temporary) {
        end_draw(g);
        g->colors11 = colors;
        g->colors12 = colors12;
        g->target_id11 = previous;
        g->depth_id11 = depth;
        g->format11 = view;
        g->draw_surface = surface;
        g->draw_depth12 = depth12;
    }
    return rc;
}

int black_gpu_clear(Gpu *g, const float *color) {
    if (g->format11 || (g->depth_id11 != UINT32_MAX && !g->rendering))
        return black_gpu_clear_target11(g, UINT32_MAX, 0, color);
    return clear_target(g, NULL, color);
}

static int placed(const HostBuffer *b, uint64_t offset, uint32_t pitch, VkExtent3D extent,
                  TexelBlock block, VkBufferImageCopy *copy) {
    size_t row = blocks(extent.width, block.dim) * block.bytes;
    size_t rows = (size_t)blocks(extent.height, block.dim) * extent.depth;
    uint32_t alignment = block.bytes < 4 ? 4 : block.bytes;
    if (!b->mapped || !rows || offset > b->size || offset % alignment || pitch < row || pitch > INT32_MAX ||
        pitch % block.bytes || (size_t)pitch * (rows - 1) + row > b->size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    // Vulkan row length is measured in texels even for a buffer of compressed blocks.
    *copy = (VkBufferImageCopy){.bufferOffset = offset,
                                .bufferRowLength = pitch / block.bytes * block.dim,
                                .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                                .imageExtent = extent};
    return VK_SUCCESS;
}

static void copy_rows(void *out, const void *in, size_t offset, size_t pitch, VkExtent3D extent,
                      TexelBlock block) {
    // Skip undefined Vulkan padding between rows and past the final texel.
    size_t row = blocks(extent.width, block.dim) * block.bytes;
    size_t rows = (size_t)blocks(extent.height, block.dim) * extent.depth;
    uint8_t *dst = (uint8_t *)out + offset;
    const uint8_t *src = (const uint8_t *)in + offset;
    if (pitch == row)
        memcpy(dst, src, row * rows);
    else
        for (size_t y = 0; y < rows; ++y)
            memcpy(dst + y * pitch, src + y * pitch, row);
}

#include "memory12.h"
#include "query12.h"
static void free_id12(struct Material *m, uint32_t id);
#include "surfaces12.h"
#include "bind12.h"
#include "lab12.h"
#include "compute12.h"

int black_gpu_copy_placed(Gpu *g, uint64_t offset, uint32_t pitch) {
    if (!g->current->image || g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED || g->copied)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkBufferImageCopy copy;
    CHECK(placed(&g->readback, offset, pitch, g->extent, (TexelBlock){4, 1}, &copy));
    CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
    vkCmdCopyImageToBuffer(g->cmd, g->current->image, g->current->layout, g->readback.buffer, 1, &copy);
    g->offset = offset;
    g->pitch = pitch;
    g->copied = 1;
    return VK_SUCCESS;
}

int black_gpu_copy(Gpu *g) { return black_gpu_copy_placed(g, 0, g->extent.width * 4); }

int black_gpu_submit12(Gpu *g, int target) {
#ifndef BLACK_DISPLAY
    (void)target;
#endif
    if (!g->recording || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    end_draw(g);
    g->colors12.count = 0;
    g->draw_surface = NULL;
    g->draw_depth12 = NULL;
    if (g->copied || g->host_write12) {
        g->host_write12 = 0;
        VkMemoryBarrier ready = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                                 .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                 .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1,
                             &ready, 0, NULL, 0, NULL);
    }
    CHECK(vkEndCommandBuffer(g->cmd));
    g->recording = 0;
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &g->cmd};
#ifdef BLACK_DISPLAY
    VkPipelineStageFlags wait_at = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    if (target && g->current->release_fd >= 0) {
        VkImportSemaphoreFdInfoKHR info = {
            .sType = VK_STRUCTURE_TYPE_IMPORT_SEMAPHORE_FD_INFO_KHR,
            .semaphore = g->imported,
            .flags = VK_SEMAPHORE_IMPORT_TEMPORARY_BIT,
            .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT,
            .fd = g->current->release_fd};
        CHECK(g->import_fd(g->device, &info));
        g->current->release_fd = -1;
        submit.waitSemaphoreCount = 1;
        submit.pWaitSemaphores = &g->imported;
        submit.pWaitDstStageMask = &wait_at;
    }
    if (target && g->current->layout == VK_IMAGE_LAYOUT_GENERAL && g->exported) {
        submit.signalSemaphoreCount = 1;
        submit.pSignalSemaphores = &g->exported;
    }
#endif
    CHECK(vkQueueSubmit(g->queue, 1, &submit, g->ready));
    g->pending = 1;
    return VK_SUCCESS;
}

int black_gpu_submit(Gpu *g) { return black_gpu_submit12(g, 1); }

int black_gpu_device_status(Gpu *g) {
    return vkGetFenceStatus(g->device, g->ready);
}

int black_gpu_complete(Gpu *g, int wait) {
    if (!g->pending)
        return VK_SUCCESS;
    if (wait) {
        CHECK(vkWaitForFences(g->device, 1, &g->ready, VK_TRUE, 5000000000ULL));
    } else {
        CHECK(vkGetFenceStatus(g->device, g->ready));
    }
    if (g->queries)
        CHECK(collect_queries(g));
    CHECK(vkResetFences(g->device, 1, &g->ready));
    g->pending = 0;
    if (g->material && g->material->retired_count)
        collect_material(g);
    if (g->draw && g->draw->retired)
        discard_variants(g, &g->draw->retired);
    if (g->compute11 && g->compute11->retired)
        discard_compute11(g, &g->compute11->retired);
    if (g->retired12)
        collect_heaps12(g, 0);
    if (g->retired_surfaces12)
        collect_surfaces12(g, 0);
    if (g->retired_queries12)
        collect_queries12(g);
    g->readable |= g->copied;
    g->copied = 0;
    return VK_SUCCESS;
}

#include "query11.h"

int black_gpu_readback(Gpu *g, void *out, size_t length) {
    if (!g->readable || g->pending || g->copied || length != g->readback.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    copy_rows(out, g->readback.mapped, g->offset, g->pitch, g->extent, (TexelBlock){4, 1});
    return VK_SUCCESS;
}

int black_gpu_flush11(Gpu *g, int *pending) {
    if (g->recording)
        CHECK(black_gpu_submit(g));
    *pending = g->pending;
    return VK_SUCCESS;
}

int black_gpu_resume11(Gpu *g, int present) {
    CHECK(black_gpu_complete(g, 1));
    return present ? begin(g) : VK_SUCCESS;
}

int black_gpu_read(Gpu *g, void *out, size_t length) {
    if (length != g->extent.width * g->extent.height * 4)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->copied && !g->pending)
        CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    return black_gpu_readback(g, out, length);
}

#ifdef BLACK_DISPLAY
static int export_semaphore(Gpu *g) {
    g->export_fd = (PFN_vkGetSemaphoreFdKHR)vkGetDeviceProcAddr(g->device, "vkGetSemaphoreFdKHR");
    if (!g->export_fd)
        return VK_ERROR_EXTENSION_NOT_PRESENT;
    VkExportSemaphoreCreateInfo sync = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_SEMAPHORE_CREATE_INFO,
        .handleTypes = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT};
    VkSemaphoreCreateInfo sem = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, .pNext = &sync};
    return vkCreateSemaphore(g->device, &sem, NULL, &g->exported);
}

int black_gpu_export(Gpu *g, AHardwareBuffer **buffer, int *fence) {
    if (!g || !g->current->frame || g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED ||
        g->current->layout == VK_IMAGE_LAYOUT_GENERAL)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(black_gpu_complete(g, 1));
    if (!g->exported)
        CHECK(export_semaphore(g));
    CHECK(begin(g));
    end_draw(g);
    VkImageMemoryBarrier release = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                                    .srcAccessMask = image_access(g->current->layout),
                                    .oldLayout = g->current->layout,
                                    .newLayout = VK_IMAGE_LAYOUT_GENERAL,
                                    .srcQueueFamilyIndex = g->family,
                                    .dstQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT,
                                    .image = g->current->image,
                                    .subresourceRange = rgba};
    vkCmdPipelineBarrier(g->cmd, image_stage(g, g->current->layout),
                         VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, 0, 0, NULL, 0, NULL, 1, &release);
    g->current->layout = VK_IMAGE_LAYOUT_GENERAL;
    CHECK(black_gpu_submit(g));
    VkSemaphoreGetFdInfoKHR info = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR,
                                    .semaphore = g->exported,
                                    .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT};
    CHECK(g->export_fd(g->device, &info, fence));
    *buffer = g->current->frame;
    return VK_SUCCESS;
}

#include "../android/swap.h"
#else
// Offscreen D3D12 can expose a logical BGRA swap chain backed by an RGBA image.
const uint8_t *black_gpu_frame12(Gpu *g, uint32_t w, uint32_t h, int *bgra) {
    if (!g->readable || g->pending || g->copied || g->offset || g->pitch != (size_t)w * 4 ||
        w != g->extent.width || h != g->extent.height || g->readback.size != (size_t)w * h * 4 ||
        (g->target_format != VK_FORMAT_R8G8B8A8_UNORM && g->target_format != VK_FORMAT_B8G8R8A8_UNORM))
        return NULL;
    *bgra = g->target_format == VK_FORMAT_B8G8R8A8_UNORM;
    return g->readback.mapped;
}

static int offscreen_chain(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    if (count < 2 || count > 3 || g->current->image)
        return VK_ERROR_INITIALIZATION_FAILED;
#ifdef __APPLE__
    const char *test = getenv("BLACK_LAB_PAD");
    g->lab_pad = test && !strcmp(test, "1");
#endif
    g->target_count = count;
    for (uint32_t i = 0; i < count; ++i) {
        g->current = &g->targets[i];
        CHECK(black_gpu_target(g, width, height));
    }
    g->current = g->targets;
    return VK_SUCCESS;
}

static int offscreen_submit(Gpu *g, int *fd) {
    *fd = -1;
    return black_gpu_submit(g);
}

static int offscreen_advance(Gpu *g, int fd, void *pad, int *connected) {
    (void)pad;
    if (g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED || fd != -1)
        return VK_ERROR_INITIALIZATION_FAILED;
    *connected = 0;
#ifdef __APPLE__
    if (g->lab_pad && pad) {
        // BlackPad with A pressed and the left stick tilted right.
        const int16_t state[6] = {0x1000, 16384};
        memcpy(pad, state, sizeof(state));
        *connected = 1;
    }
#endif
    g->current = &g->targets[(g->current - g->targets + 1) % g->target_count];
    return VK_SUCCESS;
}

static int offscreen_wait(Gpu *g) { return black_gpu_complete(g, 1); }

static int offscreen_drain(Gpu *g, double *fps, int *queued) {
    *fps = 0;
    *queued = 0;
    return offscreen_wait(g);
}

static int offscreen_flip11(Gpu *g, void *pad, int *connected) {
    if (g->recording)
        CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    return offscreen_advance(g, -1, pad, connected);
}

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*flip)(Gpu *, void *, int *);
    int (*drain)(Gpu *, double *, int *);
} offscreen_ops11 = {offscreen_chain, offscreen_flip11, offscreen_drain};

const void *const black_swap = &offscreen_ops11;

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*submit)(Gpu *, int *);
    int (*publish)(Gpu *, int, void *, int *);
    int (*wait)(Gpu *);
    int (*drain)(Gpu *, double *, int *);
} offscreen_ops = {offscreen_chain, offscreen_submit, offscreen_advance, offscreen_wait, offscreen_drain};

const void *const black_swap12 = &offscreen_ops;
#endif
