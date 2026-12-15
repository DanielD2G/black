#include <inttypes.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

#include "reference_dxil_bytes.h"

#define CHECK(cmd) do { VkResult r_ = (cmd); if (r_ != VK_SUCCESS) { \
    fprintf(stderr, "%s failed (%d)\n", #cmd, r_); goto done; } } while (0)

static void describe_resources(VkPhysicalDevice physical, const VkPhysicalDeviceProperties *props) {
    VkPhysicalDeviceVulkan12Features vk12 = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES};
    VkPhysicalDeviceFeatures2 core = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &vk12};
    vkGetPhysicalDeviceFeatures2(physical, &core);
    printf("runtime_array=%u non_uniform_sample=%u non_uniform_store=%u partial=%u "
           "untyped_storage_read=%u untyped_storage_write=%u max_sets=%u per_stage_sampled=%u "
           "per_stage_storage=%u max_allocations=%u\n",
           vk12.runtimeDescriptorArray, vk12.shaderSampledImageArrayNonUniformIndexing,
           vk12.shaderStorageImageArrayNonUniformIndexing, vk12.descriptorBindingPartiallyBound,
           core.features.shaderStorageImageReadWithoutFormat, core.features.shaderStorageImageWriteWithoutFormat,
           props->limits.maxBoundDescriptorSets, props->limits.maxPerStageDescriptorSampledImages,
           props->limits.maxPerStageDescriptorStorageImages, props->limits.maxMemoryAllocationCount);
    uint32_t count = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) != VK_SUCCESS || !count)
        return;
    VkExtensionProperties *list = calloc(count, sizeof(*list));
    if (!list)
        return;
    VkResult status = vkEnumerateDeviceExtensionProperties(physical, NULL, &count, list);
    int supported = 0;
    if (status == VK_SUCCESS)
        for (uint32_t i = 0; i < count; ++i)
            supported |= !strcmp(list[i].extensionName, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME);
    free(list);
    if (status != VK_SUCCESS)
        return;
    VkPhysicalDeviceMemoryBudgetPropertiesEXT budget = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT};
    VkPhysicalDeviceMemoryProperties2 memory = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2, .pNext = supported ? &budget : NULL};
    vkGetPhysicalDeviceMemoryProperties2(physical, &memory);
    printf("memory_budget_ext=%d heaps=%u\n", supported, memory.memoryProperties.memoryHeapCount);
    for (uint32_t i = 0; i < memory.memoryProperties.memoryHeapCount; ++i) {
        VkMemoryHeap heap = memory.memoryProperties.memoryHeaps[i];
        printf("heap=%u local=%u bytes=%" PRIu64 " usage=%" PRIu64 " budget=%" PRIu64 "\n",
               i, heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT, heap.size, budget.heapUsage[i], budget.heapBudget[i]);
    }
}

static int run_shader(const dxil_spv_compiled_spirv *code) {
    enum { WIDTH = 64, PIXELS = WIDTH * WIDTH, SIZE = PIXELS * 4 };
    VkInstance instance = VK_NULL_HANDLE;
    VkDevice device = VK_NULL_HANDLE;
    VkBuffer buffer = VK_NULL_HANDLE;
    VkDeviceMemory memory = VK_NULL_HANDLE;
    VkShaderModule module = VK_NULL_HANDLE;
    VkDescriptorSetLayout set_layout = VK_NULL_HANDLE;
    VkDescriptorPool pool = VK_NULL_HANDLE;
    VkCommandPool commands = VK_NULL_HANDLE;
    VkPipelineLayout layout = VK_NULL_HANDLE;
    VkPipeline pipeline = VK_NULL_HANDLE;
    void *mapped = NULL;
    int result = 1;
    const VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
                                   .pApplicationName = "Black DXIL check", .apiVersion = VK_API_VERSION_1_3};
    const VkInstanceCreateInfo init = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app};
    CHECK(vkCreateInstance(&init, NULL, &instance));
    uint32_t count = 1;
    VkPhysicalDevice physical;
    VkResult found = vkEnumeratePhysicalDevices(instance, &count, &physical);
    if ((found != VK_SUCCESS && found != VK_INCOMPLETE) || !count)
        goto done;
    VkPhysicalDeviceProperties props;
    vkGetPhysicalDeviceProperties(physical, &props);
    if (props.apiVersion < VK_API_VERSION_1_3 || props.limits.maxBoundDescriptorSets < 6)
        goto done;
    describe_resources(physical, &props);
    VkPhysicalDeviceVulkanMemoryModelFeatures model = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_MEMORY_MODEL_FEATURES};
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &model};
    vkGetPhysicalDeviceFeatures2(physical, &features);
    if (!model.vulkanMemoryModel)
        goto done;
    VkQueueFamilyProperties families[32];
    count = 32;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &count, families);
    uint32_t family = 0;
    while (family < count && !(families[family].queueFlags & VK_QUEUE_COMPUTE_BIT))
        ++family;
    if (family == count)
        goto done;
    const float priority = 1.0f;
    VkDeviceQueueCreateInfo qi = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
        .queueFamilyIndex = family, .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo di = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        .pNext = &model, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi};
    CHECK(vkCreateDevice(physical, &di, NULL, &device));
    VkQueue queue;
    vkGetDeviceQueue(device, family, 0, &queue);
    VkBufferCreateInfo bi = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = SIZE,
                             .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT};
    CHECK(vkCreateBuffer(device, &bi, NULL, &buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(device, buffer, &req);
    VkPhysicalDeviceMemoryProperties mem;
    vkGetPhysicalDeviceMemoryProperties(physical, &mem);
    uint32_t type = 0;
    VkMemoryPropertyFlags flags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    while (type < mem.memoryTypeCount && (!(req.memoryTypeBits & (1u << type)) ||
           (mem.memoryTypes[type].propertyFlags & flags) != flags))
        ++type;
    if (type == mem.memoryTypeCount)
        goto done;
    VkMemoryAllocateInfo ai = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                               .allocationSize = req.size, .memoryTypeIndex = type};
    CHECK(vkAllocateMemory(device, &ai, NULL, &memory));
    CHECK(vkBindBufferMemory(device, buffer, memory, 0));
    CHECK(vkMapMemory(device, memory, 0, SIZE, 0, &mapped));
    memset(mapped, 0, SIZE);

    VkDescriptorSetLayoutBinding slot = {.descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                                        .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT};
    VkDescriptorSetLayoutCreateInfo si = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                                          .bindingCount = 1, .pBindings = &slot};
    CHECK(vkCreateDescriptorSetLayout(device, &si, NULL, &set_layout));
    VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
    VkDescriptorPoolCreateInfo pi = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                                     .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size};
    CHECK(vkCreateDescriptorPool(device, &pi, NULL, &pool));
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                                        .descriptorPool = pool, .descriptorSetCount = 1, .pSetLayouts = &set_layout};
    VkDescriptorSet set;
    CHECK(vkAllocateDescriptorSets(device, &alloc, &set));
    VkDescriptorBufferInfo data = {buffer, 0, SIZE};
    VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
        .dstSet = set, .descriptorCount = 1, .descriptorType = slot.descriptorType, .pBufferInfo = &data};
    vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    VkDescriptorSetLayout sets[6];
    for (uint32_t i = 0; i < 6; ++i)
        sets[i] = set_layout;
    VkPipelineLayoutCreateInfo li = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                                     .setLayoutCount = 6, .pSetLayouts = sets};
    CHECK(vkCreatePipelineLayout(device, &li, NULL, &layout));
    VkShaderModuleCreateInfo sm = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                   .codeSize = code->size, .pCode = code->data};
    CHECK(vkCreateShaderModule(device, &sm, NULL, &module));
    VkComputePipelineCreateInfo ci = {.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .module = module,
                  .stage = VK_SHADER_STAGE_COMPUTE_BIT, .pName = "main"}, .layout = layout};
    CHECK(vkCreateComputePipelines(device, VK_NULL_HANDLE, 1, &ci, NULL, &pipeline));

    VkCommandPoolCreateInfo cp = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .queueFamilyIndex = family};
    CHECK(vkCreateCommandPool(device, &cp, NULL, &commands));
    VkCommandBufferAllocateInfo ca = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                                      .commandPool = commands, .commandBufferCount = 1};
    VkCommandBuffer cmd;
    CHECK(vkAllocateCommandBuffers(device, &ca, &cmd));
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                      .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    CHECK(vkBeginCommandBuffer(cmd, &begin));
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 5, 1, &set, 0, NULL);
    vkCmdDispatch(cmd, 8, 8, 1);
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_HOST_BIT,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    CHECK(vkEndCommandBuffer(cmd));
    VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd};
    CHECK(vkQueueSubmit(queue, 1, &submit, VK_NULL_HANDLE));
    CHECK(vkQueueWaitIdle(queue));
    for (uint32_t i = 0; i < PIXELS; ++i) {
        uint32_t x = i % WIDTH, y = i / WIDTH;
        const uint8_t *pixel = (const uint8_t *)mapped + i * 4;
        if (pixel[0] != (uint8_t)(5*x + y) || pixel[1] != (uint8_t)(7*y + x) ||
            pixel[2] != 3*(x ^ y) || pixel[3] != 255) {
            fprintf(stderr, "Mismatch at %u,%u\n", x, y);
            goto done;
        }
    }
    printf("device=%s spirv_bytes=%zu verified_pixels=%u\n", props.deviceName, code->size, PIXELS);
    result = 0;
done:
    if (device) {
        if (mapped)
            vkUnmapMemory(device, memory);
        vkDestroyCommandPool(device, commands, NULL);
        vkDestroyPipeline(device, pipeline, NULL);
        vkDestroyShaderModule(device, module, NULL);
        vkDestroyPipelineLayout(device, layout, NULL);
        vkDestroyDescriptorPool(device, pool, NULL);
        vkDestroyDescriptorSetLayout(device, set_layout, NULL);
        vkDestroyBuffer(device, buffer, NULL);
        vkFreeMemory(device, memory, NULL);
        vkDestroyDevice(device, NULL);
    }
    vkDestroyInstance(instance, NULL);
    return result;
}
