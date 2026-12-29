#pragma once

// Standalone C probes don't link the Rust disk cache.
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
typedef struct {
    uint32_t vendor, device, driver, api;
    uint8_t uuid[VK_UUID_SIZE], seed[32];
} CacheKey12;
_Static_assert(sizeof(CacheKey12) == 64, "cache key ABI");

// The caller owns and retains a nonempty contiguous module throughout hashing.
extern void black_cache_seed12(const uint32_t *code, size_t bytes, uint8_t key[32]);
extern void *black_cache_read12(const CacheKey12 *key, size_t *bytes);
extern int black_cache_write12(const CacheKey12 *key, const void *data, size_t bytes);

static CacheKey12 cache_key12(Gpu *g) {
    VkPhysicalDeviceProperties props;
    vkGetPhysicalDeviceProperties(g->physical, &props);
    CacheKey12 key = {props.vendorID, props.deviceID, props.driverVersion, props.apiVersion, {0}, {0}};
    memcpy(key.seed, g->cache_seed12, sizeof(key.seed));
    memcpy(key.uuid, props.pipelineCacheUUID, VK_UUID_SIZE);
    return key;
}

static int valid_cache12(const CacheKey12 *key, const VkPipelineCacheHeaderVersionOne *header, size_t size) {
    return header && size > sizeof(*header) && header->headerSize == sizeof(*header) &&
           header->headerVersion == VK_PIPELINE_CACHE_HEADER_VERSION_ONE &&
           header->vendorID == key->vendor && header->deviceID == key->device &&
           !memcmp(header->pipelineCacheUUID, key->uuid, VK_UUID_SIZE);
}

// Shard zero is the cache of the pipelines that stay built.
static CacheKey12 shard_key12(Gpu *g, uint32_t shard) {
    CacheKey12 key = cache_key12(g);
    for (unsigned i = 0; i < 4; ++i)
        key.seed[28 + i] ^= (uint8_t)(shard >> (24 - 8 * i));
    return key;
}

static int save_shard12(Gpu *g, VkPipelineCache cache, uint32_t shard) {
    size_t size = 0;
    if (!cache || vkGetPipelineCacheData(g->device, cache, &size, NULL) ||
        size <= sizeof(VkPipelineCacheHeaderVersionOne) || size > (128u << 20))
        return 0;
    CacheKey12 key = shard_key12(g, shard);
    // Another worker can add to the cache between both calls.
    size += size / 8;
    void *data = malloc(size);
    int valid = data && !vkGetPipelineCacheData(g->device, cache, &size, data) && valid_cache12(&key, data, size);
    if (valid)
        valid = black_cache_write12(&key, data, size);
    free(data);
    return valid;
}
#else
static int save_shard12(Gpu *g, VkPipelineCache cache, uint32_t shard) { (void)g; (void)cache; (void)shard; return 0; }
#endif

static void save_cache12(Gpu *g) {
    save_shard12(g, g->cache12, 0);
}

static VkPipelineCache open_shard12(Gpu *g, uint32_t shard, int *restored) {
    VkPipelineCache out = VK_NULL_HANDLE;
    VkPipelineCacheCreateInfo cache = {.sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
    CacheKey12 key = shard_key12(g, shard);
    size_t bytes = 0;
    void *data = black_cache_read12(&key, &bytes);
    if (valid_cache12(&key, data, bytes)) {
        cache.pInitialData = data;
        cache.initialDataSize = bytes;
        VkResult result = vkCreatePipelineCache(g->device, &cache, NULL, &out);
        free(data);
        if (result == VK_SUCCESS) {
            atomic_fetch_add_explicit(&g->cache_bytes12, bytes, memory_order_relaxed);
            *restored = 1;
            return out;
        }
        cache.pInitialData = NULL;
        cache.initialDataSize = 0;
    } else {
        free(data);
    }
#endif
    // Both pipeline creation entry points accept a null cache.
    (void)shard;
    *restored = 0;
    return vkCreatePipelineCache(g->device, &cache, NULL, &out) ? VK_NULL_HANDLE : out;
}

static void open_cache12(Gpu *g) {
    int restored;
    g->cache12 = open_shard12(g, 0, &restored);
}

static int pipelines_persist12(void) {
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
    const char *path = getenv("BLACK_SHADER_CACHE");
    return !path || *path;
#else
    return 0;
#endif
}

#include "store12.h"
