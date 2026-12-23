#pragma once

typedef struct {
    Target *target;
    VkClearValue value;
    VkImageAspectFlags aspects, layout_aspects;
    int delayed;
    struct Surface12 *depth; // the surface that a depth clear is for
} TileClear;

enum { DEPTH_TOUCHED12 = 1 << 8, BROKEN_PROMISES12 = 64 };

// Variants of BLACK_TRIAL12 that this side knows, see trial.rs.
enum { TRIAL_UNTILED12 = 32, TRIAL_ALL_UNTILED12 = 64, TRIAL_PARTS12 = 131072, TRIAL_VIEWS12 = 262144,
       TRIAL_SHARE12 = 2097152, TRIAL_MOVED12 = 4194304, TRIAL_BOUND12 = 8388608, TRIAL_DRAWN12 = 1073741824 };
static _Atomic uint32_t trial_mask12;

void black_trial12(uint32_t mask) { atomic_store_explicit(&trial_mask12, mask, memory_order_relaxed); }

static int trial_off12(uint32_t feature) {
    return (atomic_load_explicit(&trial_mask12, memory_order_relaxed) & feature) != 0;
}

// See BLACK_SHADER_SWAP_DIR. Zero is the game's own shader.
static unsigned trial_swap12(void) {
    return atomic_load_explicit(&trial_mask12, memory_order_relaxed) >> 8 & 15;
}

// What a pass has drawn so far. The count of an indirect draw is not known.
typedef struct {
    uint32_t draws, indirect;
    uint64_t vertices;
} PassLoad12;

typedef struct {
    VkPhysicalDeviceDynamicRenderingFeaturesKHR rendering;
    VkPhysicalDeviceExtendedDynamicStateFeaturesEXT state;
    PFN_vkCmdBeginRenderingKHR begin;
    PFN_vkCmdEndRenderingKHR end;
    PFN_vkCmdSetCullModeEXT cull;
    PFN_vkCmdSetFrontFaceEXT front;
    PFN_vkCmdSetPrimitiveTopologyEXT topology;
    PFN_vkCmdBindVertexBuffers2EXT vertices;
    TileClear clears[MAX_COLORS12 + 1];
    unsigned pending, discard;
    uint32_t lazy_types;
    int reuse_resolve;
    struct {
        uint64_t serial;
        uint32_t id, face;
        VkImageAspectFlags aspects;
        VkClearDepthStencilValue value;
    } depth11;
    VkResult error;
    int partial_depth, scope;
    // What the command list says about the next draws. `unwritten` promises that
    // they only test their depth, and `depth_kept` that a pass relied on it and
    // stores nothing. `ahead` is the depth they will need, now or later.
    int keep_depth, unwritten, depth_kept, join;
    // `dead` is a color image that nobody reads until a clear. `dropped` says
    // that the open pass leaves it without a store.
    int dropped;
    struct Surface12 *ahead, *dead;
    // One bit for each color image that some draw of the coming pass writes, and
    // DEPTH_TOUCHED12 when one tests or writes the depth. The open pass neither
    // loads nor stores those in `idle`, so what memory holds stays right.
    uint32_t touched, idle;
    int keep_colors, load_none, adreno;
    PassLoad12 load;
    // What a pass is, with what it promised, and the last promises that were
    // wrong. A game repeats its passes, so each mistake splits one only once.
    uint64_t promise;
    uint32_t mistakes;
    struct {
        uint64_t promise;
        uint32_t used;
    } broken[BROKEN_PROMISES12];
} TileDevice;

static uint32_t *broken_promise12(TileDevice *t) {
    const uint32_t n = t->mistakes < BROKEN_PROMISES12 ? t->mistakes : BROKEN_PROMISES12;
    for (uint32_t i = 0; i < n; ++i)
        if (t->broken[i].promise == t->promise)
            return &t->broken[i].used;
    return NULL;
}

static uint32_t promise_idle12(TileDevice *t, const VkImageView *colors, unsigned n, VkImageView depth,
                               uint32_t idle) {
    uint64_t key = 0xcbf29ce484222325 ^ idle;
    for (unsigned i = 0; i <= n; ++i) {
        key = (key ^ (uint64_t)(uintptr_t)(i < n ? colors[i] : depth)) * 0x9e3779b97f4a7c15;
        key ^= key >> 29;
    }
    t->promise = key;
    const uint32_t *used = broken_promise12(t);
    return used ? idle & ~*used : idle;
}

// The open pass has to end, because something uses what it left in memory.
static void break_promise12(TileDevice *t, uint32_t use) {
    uint32_t *used = broken_promise12(t);
    if (!used) {
        const uint32_t i = t->mistakes++ % BROKEN_PROMISES12;
        t->broken[i].promise = t->promise;
        used = &t->broken[i].used;
        *used = 0;
    }
    *used |= use;
}

// The instance requests at most 1.2. Use extension entry points even on 1.3 devices.
static void tile_features(TileDevice *t, VkPhysicalDevice physical, int api11, uint32_t version,
                          VkDeviceCreateInfo *device, const char **extensions) {
    const char *scope = getenv("BLACK_TILE_SCOPE12");
    t->scope = scope && !strcmp(scope, "1");
    const char *reuse = getenv("BLACK_TILE_RESOLVE12");
    t->reuse_resolve = reuse && !strcmp(reuse, "1");
    const char *legacy = getenv("BLACK_VULKAN_LEGACY");
    if (!api11 || version < VK_API_VERSION_1_1 || (legacy && !strcmp(legacy, "1")))
        return;
    uint32_t count;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) || !count)
        return;
    VkExtensionProperties *props = calloc(count, sizeof(*props));
    if (!props)
        return;
    int rendering = 0, state = 0, resolve = 0, pass2 = 0, none = 0;
    if (!vkEnumerateDeviceExtensionProperties(physical, NULL, &count, props)) {
        for (uint32_t i = 0; i < count; ++i) {
            const char *name = props[i].extensionName;
            rendering |= !strcmp(name, VK_KHR_DYNAMIC_RENDERING_EXTENSION_NAME);
            state |= !strcmp(name, VK_EXT_EXTENDED_DYNAMIC_STATE_EXTENSION_NAME);
            resolve |= !strcmp(name, VK_KHR_DEPTH_STENCIL_RESOLVE_EXTENSION_NAME);
            pass2 |= !strcmp(name, VK_KHR_CREATE_RENDERPASS_2_EXTENSION_NAME);
            none |= !strcmp(name, VK_EXT_LOAD_STORE_OP_NONE_EXTENSION_NAME);
        }
    }
    free(props);
    rendering &= version >= VK_API_VERSION_1_2 || (resolve && pass2);
    if (!rendering && !state)
        return;
    VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2};
    if (rendering) {
        t->rendering.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES_KHR;
        features.pNext = &t->rendering;
    }
    if (state) {
        t->state.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_FEATURES_EXT;
        t->state.pNext = features.pNext;
        features.pNext = &t->state;
    }
    vkGetPhysicalDeviceFeatures2(physical, &features);
    if (t->rendering.dynamicRendering) {
        VkPhysicalDeviceMemoryProperties memory;
        vkGetPhysicalDeviceMemoryProperties(physical, &memory);
        for (uint32_t i = 0; i < memory.memoryTypeCount; ++i)
            if (memory.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT)
                t->lazy_types |= 1u << i;
        if (version < VK_API_VERSION_1_2) {
            extensions[device->enabledExtensionCount++] = VK_KHR_CREATE_RENDERPASS_2_EXTENSION_NAME;
            extensions[device->enabledExtensionCount++] = VK_KHR_DEPTH_STENCIL_RESOLVE_EXTENSION_NAME;
        }
        extensions[device->enabledExtensionCount++] = VK_KHR_DYNAMIC_RENDERING_EXTENSION_NAME;
        if (none)
            extensions[device->enabledExtensionCount++] = VK_EXT_LOAD_STORE_OP_NONE_EXTENSION_NAME;
        t->load_none = none;
        t->rendering.pNext = (void *)device->pNext;
        device->pNext = &t->rendering;
    }
    if (t->state.extendedDynamicState) {
        extensions[device->enabledExtensionCount++] = VK_EXT_EXTENDED_DYNAMIC_STATE_EXTENSION_NAME;
        t->state.pNext = (void *)device->pNext;
        device->pNext = &t->state;
    }
}

static void tile_commands(TileDevice *t, VkDevice device) {
    const char *partial = getenv("BLACK_TILE_DEPTH12");
    t->partial_depth = !partial || strcmp(partial, "0");
    const char *keep = getenv("BLACK_KEEP_DEPTH12");
    t->keep_depth = !keep || strcmp(keep, "0");
    const char *colors = getenv("BLACK_KEEP_COLORS12");
    t->keep_colors = !colors || strcmp(colors, "0");
    t->touched = UINT32_MAX;
    const char *join = getenv("BLACK_JOIN_PASSES12");
    t->join = !join || strcmp(join, "0");
    t->rendering.pNext = t->state.pNext = NULL;
    if (t->rendering.dynamicRendering) {
        t->begin = (PFN_vkCmdBeginRenderingKHR)vkGetDeviceProcAddr(device, "vkCmdBeginRenderingKHR");
        t->end = (PFN_vkCmdEndRenderingKHR)vkGetDeviceProcAddr(device, "vkCmdEndRenderingKHR");
        if (!t->end)
            t->begin = NULL;
    }
    if (t->state.extendedDynamicState) {
        t->cull = (PFN_vkCmdSetCullModeEXT)vkGetDeviceProcAddr(device, "vkCmdSetCullModeEXT");
        t->front = (PFN_vkCmdSetFrontFaceEXT)vkGetDeviceProcAddr(device, "vkCmdSetFrontFaceEXT");
        t->topology = (PFN_vkCmdSetPrimitiveTopologyEXT)vkGetDeviceProcAddr(device, "vkCmdSetPrimitiveTopologyEXT");
        t->vertices = (PFN_vkCmdBindVertexBuffers2EXT)vkGetDeviceProcAddr(device, "vkCmdBindVertexBuffers2EXT");
        if (!t->front)
            t->cull = NULL;
    }
}
