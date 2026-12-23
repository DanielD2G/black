#pragma once

// Upload heaps can live in GPU memory mapped at the address the guest already
// uses. Shaders and transfers then read what the guest wrote without a copy.
// Older headers lack these names, so the few structures used are local.
enum {
    PLACED_FEATURES12 = 1000272000,
    PLACED_LIMITS12 = 1000272001,
    PLACED_INFO12 = 1000272002,
    MAP_INFO12 = 1000271000,
    UNMAP_INFO12 = 1000271001,
    MAP_PLACED_BIT12 = 1
};

typedef struct {
    VkStructureType sType;
    void *pNext;
    VkBool32 placed, range, reserve;
} PlacedFeatures12;

typedef struct {
    VkStructureType sType;
    void *pNext;
    VkDeviceSize alignment;
} PlacedLimits12;

typedef struct {
    VkStructureType sType;
    const void *pNext;
    void *address;
} PlacedInfo12;

typedef struct {
    VkStructureType sType;
    const void *pNext;
    VkFlags flags;
    VkDeviceMemory memory;
    VkDeviceSize offset, size;
} MapInfo12;

typedef struct {
    VkStructureType sType;
    const void *pNext;
    VkFlags flags;
    VkDeviceMemory memory;
} UnmapInfo12;

typedef VkResult(VKAPI_PTR *MapMemory12)(VkDevice, const MapInfo12 *, void **);
typedef VkResult(VKAPI_PTR *UnmapMemory12)(VkDevice, const UnmapInfo12 *);

// Bit 0: VK_KHR_map_memory2. Bit 1: VK_EXT_map_memory_placed.
static unsigned placed_extension12(const char *name) {
    return !strcmp(name, "VK_KHR_map_memory2") ? 1u : !strcmp(name, "VK_EXT_map_memory_placed") ? 2u : 0u;
}

// Fills the features to chain, or returns zero when the adapter lacks them.
static VkDeviceSize placed_support12(VkPhysicalDevice physical, PlacedFeatures12 *want) {
    const char *off = getenv("BLACK_PLACED_UPLOADS");
    if (off && !strcmp(off, "0"))
        return 0;
    *want = (PlacedFeatures12){.sType = (VkStructureType)PLACED_FEATURES12};
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = want};
    vkGetPhysicalDeviceFeatures2(physical, &features);
    PlacedLimits12 limits = {.sType = (VkStructureType)PLACED_LIMITS12};
    VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &limits};
    vkGetPhysicalDeviceProperties2(physical, &props);
    if (!want->placed || !limits.alignment || limits.alignment > 65536)
        return 0;
    want->range = want->reserve = VK_FALSE;
    return limits.alignment;
}
