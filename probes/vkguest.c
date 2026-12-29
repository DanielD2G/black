#define WIN32_LEAN_AND_MEAN
#define VK_NO_PROTOTYPES
#include <windows.h>
#include <vulkan/vulkan_core.h>

_Static_assert(sizeof(VkPhysicalDeviceProperties) == 824, "Win64 physical device properties");
_Static_assert(sizeof(VkPhysicalDeviceFeatures) == 220, "Win64 physical device features");
_Static_assert(sizeof(VkPhysicalDeviceMemoryProperties) == 520, "Win64 heap properties");
_Static_assert(sizeof(VkDeviceCreateInfo) == 72 && sizeof(VkSubmitInfo) == 72, "Win64 device and submit");

#define LOOKUP(name, ptr) PFN_##name name = (PFN_##name)(void *)(ptr); if (!name) return __LINE__
#define GLOBAL(name) LOOKUP(name, vkGetInstanceProcAddr(NULL, #name))
#define INSTANCE(name) LOOKUP(name, vkGetInstanceProcAddr(instance, #name))
#define DEVICE(name) LOOKUP(name, vkGetDeviceProcAddr(device, #name))
#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)
#define OK(call) CHECK((call) == VK_SUCCESS)

static VkPhysicalDeviceProperties properties;
static VkPhysicalDeviceMemoryProperties memory;
static VkPhysicalDeviceFeatures features;
enum { WORDS = 1024 };

static uint32_t pattern(uint32_t i, uint32_t pass) {
    return 0xb1ac0000u ^ (i * 0x1020305u) ^ pass;
}

uint64_t entry(void) {
    HMODULE module = LoadLibraryA("vulkan-1.dll");
    CHECK(module && !GetProcAddress(module, "vkUnknownKHR"));
    LOOKUP(vkCreateSwapchainKHR, GetProcAddress(module, "vkCreateSwapchainKHR"));
    CHECK(vkCreateSwapchainKHR(NULL, NULL, NULL, NULL) == VK_ERROR_EXTENSION_NOT_PRESENT);
    LOOKUP(vkCmdDraw, GetProcAddress(module, "vkCmdDraw"));
    LOOKUP(vkGetInstanceProcAddr, GetProcAddress(module, "vkGetInstanceProcAddr"));
    CHECK(!vkGetInstanceProcAddr(NULL, "vkEnumeratePhysicalDevices"));
    GLOBAL(vkEnumerateInstanceVersion);
    GLOBAL(vkEnumerateInstanceLayerProperties);
    GLOBAL(vkEnumerateInstanceExtensionProperties);
    GLOBAL(vkCreateInstance);
    uint32_t n = 99;
    OK(vkEnumerateInstanceVersion(&n));
    CHECK(n == VK_API_VERSION_1_0);
    OK(vkEnumerateInstanceLayerProperties(&n, NULL));
    CHECK(!n);
    n = 99;
    OK(vkEnumerateInstanceExtensionProperties(NULL, &n, NULL));
    CHECK(!n);
    VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
        .pApplicationName = "Black transfer", .apiVersion = VK_API_VERSION_1_0};
    VkInstanceCreateInfo init = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app};
    VkInstance instance = NULL;
    const char *extension = "VK_KHR_surface";
    init.enabledExtensionCount = 1;
    init.ppEnabledExtensionNames = &extension;
    CHECK(vkCreateInstance(&init, NULL, &instance) == VK_ERROR_EXTENSION_NOT_PRESENT && !instance);
    init.enabledExtensionCount = 0;
    OK(vkCreateInstance(&init, NULL, &instance));
    CHECK(instance && !vkGetInstanceProcAddr(instance, "vkCreateWin32SurfaceKHR"));
    INSTANCE(vkDestroyInstance);
    INSTANCE(vkEnumeratePhysicalDevices);
    INSTANCE(vkGetPhysicalDeviceProperties);
    INSTANCE(vkGetPhysicalDeviceFeatures);
    INSTANCE(vkGetPhysicalDeviceQueueFamilyProperties);
    INSTANCE(vkGetPhysicalDeviceMemoryProperties);
    INSTANCE(vkEnumerateDeviceExtensionProperties);
    INSTANCE(vkEnumerateDeviceLayerProperties);
    INSTANCE(vkCreateDevice);
    INSTANCE(vkGetDeviceProcAddr);
    OK(vkEnumeratePhysicalDevices(instance, &n, NULL));
    CHECK(n > 0);
    VkPhysicalDevice physical = NULL;
    n = 0;
    CHECK(vkEnumeratePhysicalDevices(instance, &n, &physical) == VK_INCOMPLETE && !physical && !n);
    n = 1;
    VkResult rc = vkEnumeratePhysicalDevices(instance, &n, &physical);
    CHECK((rc == VK_SUCCESS || rc == VK_INCOMPLETE) && n == 1 && physical && (void *)physical != instance);
    vkGetPhysicalDeviceProperties(physical, &properties);
    CHECK(properties.apiVersion == VK_API_VERSION_1_0 && properties.deviceName[0] &&
          properties.vendorID && properties.limits.maxMemoryAllocationCount >= 2);
    features.geometryShader = 1;
    vkGetPhysicalDeviceFeatures(physical, &features);
    CHECK(!features.geometryShader && !features.sparseBinding && !features.samplerAnisotropy);
    OK(vkEnumerateDeviceExtensionProperties(physical, NULL, &n, NULL));
    CHECK(!n);
    OK(vkEnumerateDeviceLayerProperties(physical, &n, NULL));
    CHECK(!n);
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &n, NULL);
    CHECK(n == 1);
    VkQueueFamilyProperties family;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &n, &family);
    CHECK(n == 1 && family.queueFlags == VK_QUEUE_TRANSFER_BIT && family.queueCount == 1);
    vkGetPhysicalDeviceMemoryProperties(physical, &memory);
    const uint32_t required = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    CHECK(memory.memoryTypeCount == 1 && memory.memoryHeapCount == 1 &&
          (memory.memoryTypes[0].propertyFlags & required) == required &&
          memory.memoryTypes[0].heapIndex == 0 && memory.memoryHeaps[0].size >= 2 * WORDS * 4);

    float priority = 1;
    VkDeviceQueueCreateInfo q = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
        .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo di = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        .queueCreateInfoCount = 1, .pQueueCreateInfos = &q, .pEnabledFeatures = &features};
    VkDevice device = NULL;
    features.shaderInt64 = 1;
    CHECK(vkCreateDevice(physical, &di, NULL, &device) == VK_ERROR_FEATURE_NOT_PRESENT && !device);
    features.shaderInt64 = 0;
    OK(vkCreateDevice(physical, &di, NULL, &device));
    CHECK(device && !vkGetDeviceProcAddr(device, "vkCreateDevice") &&
          !vkGetDeviceProcAddr(device, "vkCmdDraw") &&
          !vkGetDeviceProcAddr((VkDevice)instance, "vkQueueSubmit"));
    DEVICE(vkGetDeviceQueue);
    DEVICE(vkQueueWaitIdle);
    DEVICE(vkDeviceWaitIdle);
    DEVICE(vkDestroyDevice);
    DEVICE(vkCreateBuffer);
    DEVICE(vkGetBufferMemoryRequirements);
    DEVICE(vkAllocateMemory);
    DEVICE(vkBindBufferMemory);
    DEVICE(vkMapMemory);
    DEVICE(vkFlushMappedMemoryRanges);
    DEVICE(vkInvalidateMappedMemoryRanges);
    DEVICE(vkUnmapMemory);
    DEVICE(vkFreeMemory);
    DEVICE(vkDestroyBuffer);
    DEVICE(vkCreateCommandPool);
    DEVICE(vkAllocateCommandBuffers);
    DEVICE(vkBeginCommandBuffer);
    DEVICE(vkCmdCopyBuffer);
    DEVICE(vkEndCommandBuffer);
    DEVICE(vkQueueSubmit);
    DEVICE(vkResetCommandPool);
    DEVICE(vkResetCommandBuffer);
    DEVICE(vkFreeCommandBuffers);
    DEVICE(vkDestroyCommandPool);
    VkQueue queue, again;
    vkGetDeviceQueue(device, 0, 0, &queue);
    vkGetDeviceQueue(device, 0, 0, &again);
    CHECK(queue && queue == again && vkQueueWaitIdle((VkQueue)device) != VK_SUCCESS);

    VkBuffer buffer[2], shared;
    VkDeviceSize stride = 0;
    VkDeviceMemory mem[2];
    uint32_t *words[2];
    for (uint32_t i = 0; i < 2; ++i) {
        VkBufferCreateInfo bi = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
            .size = WORDS * 4, .usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | (i ? VK_BUFFER_USAGE_TRANSFER_DST_BIT : 0)};
        OK(vkCreateBuffer(device, &bi, NULL, &buffer[i]));
        VkMemoryRequirements req;
        vkGetBufferMemoryRequirements(device, buffer[i], &req);
        CHECK(req.size >= bi.size && req.alignment && req.memoryTypeBits == 1);
        VkMemoryAllocateInfo ai = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            .allocationSize = req.size, .memoryTypeIndex = 0};
        if (i) {
            stride = (req.size + req.alignment - 1) & ~(req.alignment - 1);
            ai.allocationSize = stride + req.size;
        }
        OK(vkAllocateMemory(device, &ai, NULL, &mem[i]));
        if (i) {
            OK(vkCreateBuffer(device, &bi, NULL, &shared));
            OK(vkBindBufferMemory(device, shared, mem[i], stride));
        }
        CHECK(vkBindBufferMemory(device, buffer[i], mem[i], UINT64_MAX) != VK_SUCCESS);
        OK(vkBindBufferMemory(device, buffer[i], mem[i], 0));
        void *mapped = NULL;
        CHECK(vkMapMemory(device, mem[i], UINT64_MAX, 1, 0, &mapped) == VK_ERROR_MEMORY_MAP_FAILED && !mapped);
        OK(vkMapMemory(device, mem[i], 0, VK_WHOLE_SIZE, 0, &mapped));
        CHECK(mapped && properties.limits.minMemoryMapAlignment &&
              (uintptr_t)mapped % properties.limits.minMemoryMapAlignment == 0);
        words[i] = mapped;
    }
    CHECK(words[0] != words[1]);
    VkCommandPoolCreateInfo pi = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT};
    VkMappedMemoryRange part = {.sType = VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
        .memory = mem[0], .offset = 0, .size = 4};
    words[0][0] = 0xaabbccdd;
    OK(vkFlushMappedMemoryRanges(device, 1, &part));
    words[0][0] = 0;
    VkMappedMemoryRange ranges[2] = {part, part};
    ranges[1].offset = UINT64_MAX;
    CHECK(vkFlushMappedMemoryRanges(device, 2, ranges) != VK_SUCCESS);
    CHECK(vkInvalidateMappedMemoryRanges(device, 2, ranges) != VK_SUCCESS && !words[0][0]);
    OK(vkInvalidateMappedMemoryRanges(device, 1, &part));
    CHECK(words[0][0] == 0xaabbccdd);
    VkCommandPool pool;
    OK(vkCreateCommandPool(device, &pi, NULL, &pool));
    VkCommandBufferAllocateInfo ci = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = pool, .commandBufferCount = 1};
    VkCommandBuffer cmd;
    OK(vkAllocateCommandBuffers(device, &ci, &cmd));
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .commandBufferCount = 1, .pCommandBuffers = &cmd};
    CHECK(vkQueueSubmit(queue, 1, &submit, NULL) != VK_SUCCESS);
    OK(vkBeginCommandBuffer(cmd, &begin));
    vkCmdDraw(cmd, 3, 1, 0, 0);
    CHECK(vkEndCommandBuffer(cmd) != VK_SUCCESS);
    OK(vkResetCommandBuffer(cmd, 0));
    OK(vkBeginCommandBuffer(cmd, &begin));
    VkBufferCopy copy = {.srcOffset = 16, .dstOffset = 32, .size = WORDS * 4};
    vkCmdCopyBuffer(cmd, buffer[0], buffer[1], 1, &copy);
    CHECK(vkEndCommandBuffer(cmd) != VK_SUCCESS);
    OK(vkResetCommandBuffer(cmd, 0));
    OK(vkBeginCommandBuffer(cmd, &begin));
    copy.size -= 48;
    vkCmdCopyBuffer(cmd, buffer[0], buffer[1], 1, &copy);
    OK(vkEndCommandBuffer(cmd));
#ifdef VKGUEST_TIMING
    uint64_t mean_ns = 0;
#endif
    for (uint32_t pass = 1; pass <= 2; ++pass) {
        for (uint32_t i = 0; i < WORDS; ++i) {
            words[0][i] = pattern(i, pass);
            words[1][i] = 0xdecafbad;
        }
        if (pass == 2) vkUnmapMemory(device, mem[0]);
        OK(vkQueueSubmit(queue, 1, &submit, NULL));
        OK(vkQueueWaitIdle(queue));
#ifdef VKGUEST_TIMING
        if (pass == 1) {
            LARGE_INTEGER freq, start, end;
            CHECK(QueryPerformanceFrequency(&freq) && QueryPerformanceCounter(&start));
            for (unsigned i = 0; i < 64; ++i) {
                OK(vkQueueSubmit(queue, 1, &submit, NULL));
                OK(vkQueueWaitIdle(queue));
            }
            CHECK(QueryPerformanceCounter(&end));
            mean_ns = (uint64_t)(end.QuadPart - start.QuadPart) * 1000000000 / freq.QuadPart / 64;
        }
#endif
        for (uint32_t i = 0; i < WORDS; ++i) {
            uint32_t expected = i >= 8 && i < WORDS - 4 ? pattern(i - 4, pass) : 0xdecafbad;
            CHECK(words[1][i] == expected);
        }
    }
    vkUnmapMemory(device, mem[1]);
    void *readback = NULL;
    OK(vkMapMemory(device, mem[1], 32, 4, 0, &readback));
    CHECK(*(uint32_t *)readback == pattern(4, 2));
    vkUnmapMemory(device, mem[1]);
    OK(vkDeviceWaitIdle(device));
    vkDestroyBuffer(device, buffer[0], NULL);
    CHECK(vkQueueSubmit(queue, 1, &submit, NULL) != VK_SUCCESS);
    OK(vkResetCommandPool(device, pool, 0));
    OK(vkMapMemory(device, mem[1], 0, VK_WHOLE_SIZE, 0, &readback));
    uint32_t *sub = (uint32_t *)((uint8_t *)readback + stride);
    for (uint32_t i = 0; i < WORDS; ++i) sub[i] = pattern(i, 3);
    begin.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    OK(vkBeginCommandBuffer(cmd, &begin));
    VkBufferCopy regions[2] = {{0, 0, WORDS * 2}, {WORDS * 2, WORDS * 2, WORDS * 2}};
    vkCmdCopyBuffer(cmd, shared, buffer[1], 2, regions);
    OK(vkEndCommandBuffer(cmd));
    OK(vkQueueSubmit(queue, 1, &submit, NULL));
    OK(vkQueueWaitIdle(queue));
    CHECK(vkQueueSubmit(queue, 1, &submit, NULL) != VK_SUCCESS);
    for (uint32_t i = 0; i < WORDS; ++i) CHECK(((uint32_t *)readback)[i] == pattern(i, 3));
    vkUnmapMemory(device, mem[1]);
    vkFreeCommandBuffers(device, pool, 1, &cmd);
    vkDestroyCommandPool(device, pool, NULL);
    vkDestroyBuffer(device, shared, NULL);
    vkDestroyBuffer(device, buffer[1], NULL);
    vkFreeMemory(device, mem[0], NULL);
    vkFreeMemory(device, mem[1], NULL);
    vkDestroyDevice(device, NULL);
    CHECK(!vkGetDeviceProcAddr(device, "vkQueueSubmit") && vkQueueWaitIdle(queue) != VK_SUCCESS);
    vkDestroyInstance(instance, NULL);
    CHECK(!vkGetInstanceProcAddr(instance, "vkCreateDevice"));
#ifdef VKGUEST_TIMING
    return (mean_ns << 32) | 0x564b0220;
#else
    return 0x564b0220;
#endif
}
