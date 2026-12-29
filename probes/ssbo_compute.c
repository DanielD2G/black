#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

#include "ssbo_words.h"

#define CHECK(cmd) do { VkResult r_ = (cmd); if (r_ != VK_SUCCESS) { \
    fprintf(stderr, "%s failed (%d)\n", #cmd, r_); goto done; } } while (0)

enum { THREADS = 256, RECORDS = 190, CHUNK = 8192 };
#ifdef BLACK_MAXIMAL
enum { CONSTANTS = 3 };
static const uint32_t ranges[] = {5, THREADS*4, RECORDS*24, THREADS*2, 1, 4, 4, 4};
static const uint32_t bindings[] = {160, 161, 162, 163, 171, 145, 146, 152};
#define API VK_API_VERSION_1_1
#else
enum { CONSTANTS = 0 };
static const uint32_t ranges[] = {5, THREADS*4+2, RECORDS*24, THREADS*2, 1};
static const uint32_t bindings[] = {160, 161, 162, 163, 171};
#define API VK_API_VERSION_1_0
#endif
enum { SLOTS = 5 + CONSTANTS, SIZE = SLOTS * CHUNK * 4 };
_Static_assert(sizeof ranges == SLOTS * sizeof(uint32_t), "descriptor sizes");
_Static_assert(sizeof bindings == SLOTS * sizeof(uint32_t), "descriptor numbers");
static const uint32_t fill = 0xdeadbeef, seed = 1000;

static uint32_t bits(float f) {
    uint32_t u;
    memcpy(&u, &f, sizeof u);
    return u;
}

#ifdef BLACK_MAXIMAL
#include "maximal_ssbo.h"
#else
static int verify(const uint32_t *p) {
    const uint32_t *data = p + CHUNK, *table = p + 2*CHUNK, *events = p + 3*CHUNK;
    unsigned tickets[THREADS] = {0}, seen[THREADS] = {0};
    if (p[0] != THREADS || p[1] != seed || p[2] != (0x81000000u | (THREADS-1)) ||
        p[3] != bits(1.0f) || p[4] != seed-1 || p[4*CHUNK] != THREADS) {
        fprintf(stderr, "stats %u %u %x %x %u counter %u\n", p[0], p[1], p[2], p[3], p[4], p[4*CHUNK]);
        return 0;
    }
    for (unsigned i = 0; i < THREADS; ++i) {
        const uint32_t *d = data + 4*i;
        uint32_t j = events[2*i];
        if (d[0] != i || d[1] >= THREADS || tickets[d[1]]++ || d[2] != seed || d[3] != (seed ^ i) ||
            j >= THREADS || seen[j]++ || events[2*i+1] != data[4*j+1]) {
            fprintf(stderr, "ticket mismatch at %u\n", i);
            return 0;
        }
    }
    if (data[THREADS*4] != 23 || data[THREADS*4+1] != 24) {
        fprintf(stderr, "partial raw store mismatch\n");
        return 0;
    }
    for (unsigned i = 0; i < RECORDS; ++i) {
        const uint32_t *row = table + 24*i;
        if (row[0] != bits(i + 0.25f) || (row[1] != bits(-(float)i) && (i || row[1])) ||
            row[2] != bits(2.0f) || row[3] != (i ^ seed)) {
            fprintf(stderr, "structured mismatch at %u\n", i);
            return 0;
        }
        for (unsigned j = 4; j < 24; ++j)
            if (row[j] != fill) {
                fprintf(stderr, "padding changed at %u,%u\n", i, j);
                return 0;
            }
    }
    for (unsigned i = 0; i < SLOTS; ++i)
        for (unsigned j = ranges[i]; j < CHUNK; ++j)
            if (p[i*CHUNK+j] != fill) {
                fprintf(stderr, "canary changed at %u,%u\n", i, j);
                return 0;
            }
    return 1;
}

#endif

int main(void) {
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
                                   .pApplicationName = "Black DXIL check", .apiVersion = API};
    const VkInstanceCreateInfo init = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app};
    CHECK(vkCreateInstance(&init, NULL, &instance));
    uint32_t count = 1;
    VkPhysicalDevice physical;
    VkResult found = vkEnumeratePhysicalDevices(instance, &count, &physical);
    if ((found != VK_SUCCESS && found != VK_INCOMPLETE) || !count)
        goto done;
    VkPhysicalDeviceProperties props;
    vkGetPhysicalDeviceProperties(physical, &props);
    if (props.apiVersion < API || props.limits.maxPerStageDescriptorStorageBuffers < 5 ||
        props.limits.maxDescriptorSetStorageBuffers < 5 || (CHUNK*4) % props.limits.minUniformBufferOffsetAlignment ||
        (CHUNK*4) % props.limits.minStorageBufferOffsetAlignment)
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
        .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi};
#ifdef BLACK_MAXIMAL
    const char *extension = VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME;
    VkPhysicalDeviceShaderMaximalReconvergenceFeaturesKHR m = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_MAXIMAL_RECONVERGENCE_FEATURES_KHR};
    if (!maximal_supported(physical, &m)) {
        fprintf(stderr, "Missing subgroup or maximal reconvergence support\n");
        goto done;
    }
    di.pNext = &m;
    di.enabledExtensionCount = 1;
    di.ppEnabledExtensionNames = &extension;
#endif
    CHECK(vkCreateDevice(physical, &di, NULL, &device));
    VkQueue queue;
    vkGetDeviceQueue(device, family, 0, &queue);
    VkBufferCreateInfo bi = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = SIZE,
                             .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT};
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
    uint32_t *p = mapped;
    for (unsigned i = 0; i < SLOTS*CHUNK; ++i)
        p[i] = fill;
    p[0] = p[2] = p[4*CHUNK] = 0;
    p[1] = UINT32_MAX;
    p[3] = bits(1.0f);
    p[4] = seed-1;
#ifdef BLACK_MAXIMAL
    p[5*CHUNK] = LIMIT;
    p[6*CHUNK] = SKIP;
    p[7*CHUNK] = SELECT;
#endif
    VkDescriptorSetLayoutBinding slots[SLOTS];
    for (unsigned i = 0; i < SLOTS; ++i)
        slots[i] = (VkDescriptorSetLayoutBinding){.binding = bindings[i],
            .descriptorType = i < 5 ? VK_DESCRIPTOR_TYPE_STORAGE_BUFFER : VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, .descriptorCount = 1,
            .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT};
    VkDescriptorSetLayoutCreateInfo si = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                                          .bindingCount = SLOTS, .pBindings = slots};
    CHECK(vkCreateDescriptorSetLayout(device, &si, NULL, &set_layout));
    VkDescriptorPoolSize size[] = {{VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 5}, {VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, 3}};
    VkDescriptorPoolCreateInfo pi = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                                     .maxSets = 1, .poolSizeCount = CONSTANTS ? 2 : 1, .pPoolSizes = size};
    CHECK(vkCreateDescriptorPool(device, &pi, NULL, &pool));
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                                        .descriptorPool = pool, .descriptorSetCount = 1, .pSetLayouts = &set_layout};
    VkDescriptorSet set;
    CHECK(vkAllocateDescriptorSets(device, &alloc, &set));
    for (unsigned i = 0; i < SLOTS; ++i) {
        VkDescriptorBufferInfo data = {buffer, i*CHUNK*4, ranges[i]*4};
        VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set,
            .dstBinding = slots[i].binding, .descriptorCount = 1, .descriptorType = slots[i].descriptorType,
            .pBufferInfo = &data};
        vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    }
    VkPipelineLayoutCreateInfo li = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                                     .setLayoutCount = 1, .pSetLayouts = &set_layout};
    CHECK(vkCreatePipelineLayout(device, &li, NULL, &layout));
    VkShaderModuleCreateInfo sm = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                                   .codeSize = sizeof(shader), .pCode = shader};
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
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 1, &set, 0, NULL);
    vkCmdDispatch(cmd, THREADS / 64, 1, 1);
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_HOST_BIT,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    CHECK(vkEndCommandBuffer(cmd));
    VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd};
    CHECK(vkQueueSubmit(queue, 1, &submit, VK_NULL_HANDLE));
    CHECK(vkQueueWaitIdle(queue));
    if (!verify(p)) {
        fprintf(stderr, "SSBO verification failed\n");
        goto done;
    }
    printf("device=%s spirv_bytes=%zu ssbo_threads=%u records=%u verified_bytes=%u\n",
           props.deviceName, sizeof(shader), THREADS, RECORDS, SIZE);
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
