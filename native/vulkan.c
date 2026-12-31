#ifndef _GNU_SOURCE
#define _GNU_SOURCE // For cpu_set_t.
#endif
#include <stdarg.h>
#include <stdio.h>
#include <time.h>
#include <stdlib.h>
#include <string.h>
#include "allocations.h"
#include "frame_types.h"
#ifdef BLACK_DISPLAY
#define VK_USE_PLATFORM_ANDROID_KHR
#include <android/hardware_buffer.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/sync_file.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <unistd.h>
#include "presenter.h"
#endif
#ifdef __APPLE__
#define VK_USE_PLATFORM_METAL_EXT
#define VK_ENABLE_BETA_EXTENSIONS
#endif
#include <vulkan/vulkan.h>
#ifdef BLACK_DISPLAY
#include "../android/present_sync.h"
#include "../android/latency12.h"
#endif
#ifdef __APPLE__
#include "iosurface.h"
#endif
#include "dxgi.h"
#include "trial12.h"
#include "driver12.h"
#ifdef BLACK_DISPLAY
#include "../android/forward12.h"
#endif
#include "gpu_stats.h"
#include "black_profiler.h"

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    void *mapped;
    size_t size;
} HostBuffer;

typedef struct {
    VkImage image;
    VkImageLayout layout;
    // Array slices share one image. This is the layer that belongs to the target.
    uint32_t levels, attachment_layers, slice;
    struct Surface12 *named; // the surface, once a bound heap names it
    VkDeviceMemory texture;
    VkImageView view, alternate_view;
    VkFramebuffer fb, alternate_fb;
    // The third renderable view of a typeless D3D11 RGBA8 texture.
    VkImageView snorm_view11;
    VkFramebuffer snorm_fb11;
    // A whole single-mip target whose last write is a standalone clear.
    VkClearColorValue clear_color11;
    uint8_t plain11;
    // The image that a window belongs to, and the layout that its part goes back to.
    struct Surface12 *whole;
    VkImageLayout rest;
    uint32_t mip;
    uint8_t volume, open;
#ifdef __APPLE__
    MetalSlot metal;
#endif
#ifdef BLACK_DISPLAY
    AHardwareBuffer *frame;
    // The compositor knows the image by this number. It moves with the image.
    int slot;
    int release_fd, foreign;
    VkFence present_fence;
#endif
} Target;

// Everything derived from one image, so that it can change places with another.
typedef struct {
    VkImageView alternate;
    struct View12 *list;
    struct ViewIndex12 *index;
    uint32_t srv[2];
    uint32_t mapped_srv[4], mapped_key[4], mapped_next; // aliases with a component mapping
    uint32_t count;
    VkImage drawn; // the same memory for passes, without the storage usage
    VkImageCreateFlags create;
    int apart; // whether passes may have an image of their own
} Views12;

typedef struct Surface12 {
    struct Surface12 *next, **prev;
    Target target;
    VkExtent3D extent;
    VkFormat format;
    VkImageType type;
    VkSampleCountFlagBits samples;
    uint32_t missing_mips, layers, aliases;
    Views12 views;
    uint32_t format12, usage, allocation_heap;
    VkDeviceSize allocation_size;
    struct ImageBlock12 *block; // shared memory that holds a small image
    VkDeviceSize block_offset;
    struct ImageHeap12 *placed; // the guest heap that holds this image, at block_offset
    struct Surface12 *beside, **beside_prev; // others in the same heap
    VkDeviceSize placed_size;
    int inactive; // another image owns the memory
    int claimed;  // the guest may use it all the same, without an aliasing barrier
    uint64_t batch;
    uint64_t reader; // the last draw that may read it, as Gpu.draw12 counts them
    uint64_t uav_order; // Gpu.order12 at the last storage image binding
    uint8_t **bc;
    struct Sparse12 *sparse;
    struct Slices12 *slices;
    // A BGRA surface whose texels live in an RGBA display image for now, and one
    // that must keep its own image because the game needs the bytes in order.
    uint8_t swizzled, pinned;
    uint8_t resident_planes; // depth and stencil views named by a heap
    uint8_t denied; // the guest reads it in no shader, whatever its usage says
    // Array layouts are tracked per D3D12 subresource.
    uint32_t resident; // position plus one among the images that a bound heap names
    uint32_t moved;    // the same among those whose layout has changed
    int hidden;
    uint8_t layouts[];
} Surface12;

// Black samples an image with several samples to resolve it, even when no shader may.
static int readable12(const Surface12 *s) {
    return (s->usage & VK_IMAGE_USAGE_SAMPLED_BIT) && !s->denied;
}

// A D3D12 heap that holds textures only. Its images share one allocation at
// the offsets that the guest chose, so overlapping placements cost no memory.
// The memory exists from the first image that fits until the last one dies.
typedef struct ImageHeap12 {
    struct ImageHeap12 *next, **prev;
    VkDeviceMemory memory;
    VkDeviceSize size;
    uint32_t type, heap, refs;
    Surface12 *images;
    uint8_t *occupants; // conservative count of images touching each 4 KiB range
} ImageHeap12;

enum { MAX_COLORS11 = 8, MAX_COLORS12 = 8, MRT_SETS11 = 256 };
typedef struct {
    uint32_t count, program;
    Surface12 *targets[MAX_COLORS12];
} Colors12;
typedef struct {
    uint32_t count, set, ids[MAX_COLORS11], mips[MAX_COLORS11];
    VkFormat formats[MAX_COLORS11];
} Colors11;
enum { CLEAR_COLORS11 = 8 };
// A clear of a texture that no command has done yet, see late11.h.
typedef struct {
    uint64_t serial;
    uint32_t id;
    VkFormat format;
    VkClearValue value;
} ClearColor11;

#include "tiles.h"
#include "skip12.h"
#include "placement.h"
#include "prime_device11.h"
#include "robust.h"
#include "waves12.h"
#include "ledger.h"
typedef struct {
    VkBuffer args, counter;
    VkDeviceSize offset, count_offset;
    uint32_t rows, stride;
} IndirectCommands12;

// Pipelines that stay built whether or not something binds them.
enum { PIPELINE_BUCKETS12 = 16384, LAYOUT_BUCKETS12 = 4096, KEEP_PIPELINES12 = 1024, LIVE_PIPELINES12 = 4096,
       IDLE_BATCHES12 = 240 };
typedef struct {
    Surface12 *surface;
    const Surface12 *refused; // the last one reported, never read
    Target *holder; // the slot that holds the surface's pixels after a trade
    Target spare;
    Views12 spare_views, slots[BLACK_FRAMES];
    int displayable, awaiting, good, misses;
    uint64_t traded;
} Exchange12;
// Long D3D11 passes with a buffer of their own, see record11.h. The batch is
// before[0], passes[0], before[1], passes[1] and so on until the open buffer.
enum { SPLITS11 = 32, HOLE_FORMATS11 = 4 };
enum { EXPIRED12 = 4096 };
// Submitted batches that may wait for the GPU while the next one records.
// A pipeline has a set of its own, and one for each kind of D3D12 heap that it indexes.
enum { HELD12 = 6, MARKS12 = 16, SETS12 = 3 };
// Vulkan guarantees eight dynamic uniform buffers in a layout.
enum { MAX_DYNAMIC12 = 8 };
typedef struct {
    VkCommandPool pool; // Only the recording thread uses it while a batch is open.
    VkCommandBuffer before[SPLITS11], passes[SPLITS11], after[SPLITS11];
    VkCommandBuffer seeds[SPLITS11]; // Between the two, for the slots in `seeded`. See seed11.h.
    unsigned used, submitted;
    uint32_t seeded;
} Splits11;

// Batches of one slot between two resets of its pool, see pools12.h.
enum { GATHER12 = 8 };
typedef struct {
    VkCommandPool pool;
    VkCommandBuffer cmds[GATHER12];
    unsigned way, used;
    int shared; // Other buffers come from this pool too.
} Commands12;

typedef uintptr_t (*GuestPageout)(uintptr_t base, uintptr_t len, uintptr_t cursor, uint64_t goal);

enum { DIRECT_LIMIT11 = 16 };

typedef struct Gpu {
    TileDevice tiles;
    PrimeDevice11 prime11;
    GuestPageout pageout;
    uintptr_t guest_base, guest_len, guest_cursor;
    uint64_t retry_pageout;
    int local_gpu;
    GpuStats stats;
    struct Upscale *upscale;
    struct Fill12 *fills12;
#ifdef BLACK_DISPLAY
    BlackPresenter *presenter;
    int display, pending_frames, sync_fd, warned_import;
    int fence_fd, completion_fd, deferred;
    PFN_vkGetFenceFdKHR get_fence_fd;
    PresentWorker *publisher;
    PresentLatency *latency;
    Forward12 forward12;
    uint64_t last_frame12;
    int immediate;
    uint32_t sync_interval, present_flags;
    uint64_t presented_ns[16], dropped;
    unsigned presented_count;
    int previous, waiting, buffered;
    uint64_t sent12[BLACK_SLOTS]; // End of this slot's send in the driver ring.
    uint8_t shown[2 * BLACK_SLOTS]; // submitted slots, oldest first
    unsigned shown_first, shown_count;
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
    Adapter *adapter;
    VkPhysicalDevice physical;
    VkDevice device;
    VkQueue queue;
    Commands12 commands12;
    struct Cleaner12 *cleaner12;
    struct Meter12 *meter12;
    Driver12 *driver12; // The thread that makes the calls of the driver, if there is one.
    VkCommandBuffer cmd;
    VkFence ready;
    VkCommandBuffer spare_cmd11;
    Splits11 splits11;
    struct Record11 *record11;
    struct { VkFormat format; VkRenderPass pass; } hole_passes11[HOLE_FORMATS11];
    VkFence flush_fence11;
    enum { NO_FLUSH, FLUSH_PENDING, FLUSH_PRESENT } flush11;
    // Submitted batches before the open one, oldest first. The slots after them are free.
    struct Deferred12 *prior12[HELD12];
    uint64_t held_batch12[HELD12];
    unsigned held12, held_limit12;
    // Fences of their own for whoever waits without the device.
    VkFence marks12[MARKS12];
    unsigned mark_count12;
    uint64_t wait_ns;
    Target targets[BLACK_FRAMES], *current;
    Exchange12 exchange;
    uint32_t target_count;
    uint32_t target_id11, target_mip11;
    uint32_t depth_id11, depth_face11, depth_read11;
    struct DepthPair *depth_pairs;
    VkFormat format11;
    Colors11 colors11;
    // Every combination of color formats bound so far. Its index names a render pass.
    VkFormat color_sets11[MRT_SETS11][MAX_COLORS11];
    uint32_t color_set_count11;
    Colors12 colors12;
    Target *rendering11[MAX_COLORS11];
    ClearColor11 late_colors11[CLEAR_COLORS11];
    unsigned late_count11;
    int opening11; // A pass opens or closes on its own, so the clears of others can wait.
    int mutable_swap;
#ifdef __APPLE__
    int lab_pad;
    mach_port_t display_port;
    MetalSlot *publish;
#endif
    HostBuffer readback;
    struct Heap12 *heaps12, *retired_heaps12;
    struct Pool12 *pool12, *parked12;
    PFN_vkSetDeviceMemoryPriorityEXT set_priority12;
    unsigned priority_ext12, placed_ext12;
    VkDeviceSize placed_align12;
    PFN_vkVoidFunction map_placed12, unmap_placed12;
    uint64_t allocation_count, pool_bytes12, parked_bytes12;
    uint64_t check_parked12, trim_parked12;
    int tight_parked12;
#ifdef __APPLE__
    int try_placed12;
#endif
#ifdef __linux__
    struct TwinChecks12 *checks12;
#endif
    int twin12; // whether placed memory leaves a mapping: 1 yes, -1 no
    uint32_t pool_count12;
    Surface12 *surfaces12, *retired_surfaces12, *draw_surface, *draw_depth12, *resolve_bgra12;
    int requirements2, host_write12, depth_read12;
#ifdef VK_EXT_host_image_copy
    unsigned host_extensions11;
    PFN_vkCopyMemoryToImageEXT host_copy11;
    PFN_vkCopyImageToMemoryEXT host_read11;
    PFN_vkTransitionImageLayoutEXT host_layout11;
#endif
    struct Draw *draw;
    struct Direct12 *direct;
    uint64_t draw_epoch;
    // The epoch grows whenever a handle that a descriptor set can name is
    // destroyed. Each slot has the last epoch that ended a handle of its hash,
    // and the floor ends every handle before it. See live_set12.
    uint64_t view_epoch12, floor12, expired12[EXPIRED12];
    int lasting_sets12, keep_sets12, pool_sets12;
    int secondary12;
    struct Pipeline12 *pipelines12;
    // A first bind can claim a job before the preload worker has restored
    // the cache. Vulkan accepts a null cache until publication completes.
    _Atomic(VkPipelineCache) cache12;
    _Atomic(struct Store12 *) store12; // Checkpoint can race the first cold pipeline.
    uint32_t keep_pipelines12, live_pipelines12, idle_batches12;
    int loose_strides12, any_views12; // What a pipeline leaves to its draws.
    _Atomic(struct Job12 *) ready_jobs12; // Compilers publish newly resident pipelines here.
    struct Job12 *resident_jobs12; // Drained and pruned by the recorder alone.
    atomic_uint built12; // cold pipelines that the device holds now
    _Atomic uint64_t warm_batch12; // List threads only need the age of a request.
    uint64_t dropped12;
    struct Pipeline12 *pipeline_index12[PIPELINE_BUCKETS12];
    struct Layout12 *layouts12[LAYOUT_BUCKETS12];
    uint8_t cache_seed12[32];
    struct Compiler12 *compiler12;
    int library_ext12, graphics_library12, pipeline_stats12;
    _Atomic size_t cache_bytes12;
    uint64_t cache_submit12;
    VkPhysicalDeviceDescriptorIndexingFeatures indexing12;
    VkPhysicalDeviceDescriptorIndexingProperties indexed_limits12;
    int indexing_ext12;
    int resident12, resident_writes12, resident_reads12, wait_reads12, tracked_writes12, general_reads12, general_writes12;
    // Counts what the program has ordered, see shader_access12.
    uint64_t order12;
    uint64_t transfers_before12; // Older batches whose buffer copies are visible to all readers.
    // Counts the draws that bind what they read. The blind one is the last that
    // could read any image, because it found them in a heap.
    uint64_t draw12, blind12;
    uint64_t object_epoch12;
    struct ImageBlock12 *image_blocks12;
    struct ImageHeap12 *image_heaps12;
    struct {
        struct ImageHeap12 *heap;
        VkDeviceSize offset, limit;
    } place12; // where the next image goes
    int robust_access;
    int image_access2;
    VkDescriptorSetLayout resident_layout12[2];
    int one_heap_set12;
    int share12; // heap indices with the same descriptor share an element
    int ahead12; // descriptors change without an open batch
    int stage_immediate12;
    struct Resident12 *residents12;
    struct {
        Surface12 **list;
        uint32_t count, capacity;
        uint64_t epoch, seen;
    } resident_images12[2];
    Surface12 **moved_images12; // those that may not be in the layout of the heap
    uint32_t moved_count12, moved_capacity12;
    // What the commands of a bind point have bound: graphics and compute.
    struct {
        VkCommandBuffer cmd;
        uint64_t batch;
        VkPipelineLayout layout;
        VkDescriptorSet sets[SETS12];
        uint32_t offsets[MAX_DYNAMIC12];
    } bound12[2];
    int calibrated;
    PFN_vkGetCalibratedTimestampsEXT calibrate12;
    uint32_t geometry12;
    atomic_uint pipeline_count12; // Only who has the device adds one. Others may read it.
    struct Compute11 *compute11;
    struct Geometry *geometry;
    uint64_t returned11[DIRECT_LIMIT11];
    unsigned returned_count11;
    struct Material *material;
    uint64_t vertex_checked, vertex_supported;
    uint8_t sample_support[100], color_support[100];
    VkBool32 write_any11; // Shaders can store to an image without naming its format.
    uint8_t samples_checked12;
    uint16_t sample_formats12;
    uint8_t volumes_checked12;
    uint32_t volume_formats12;
    VkImageFormatProperties volume_limits12[18];
    VkImageFormatProperties color_limits12[EXTRA_COLORS12][4];
    struct QueryPage *queries, *writing;
    struct Query12 *retired_queries12;
    VkBool32 precise_occlusion12;
    uint32_t counting12; // occlusion queries that have not ended
    VkBool32 draw_parameters12, divisor_start12, first_instance12, multi_draw12, count_ext12, bias_clamp11, wireframe12,
        dual_source12, logic12;
    PFN_vkCmdDrawIndirectCountKHR draw_count12;
    PFN_vkCmdDrawIndexedIndirectCountKHR indexed_count12;
    struct Indirect12 *indirect12;
    struct Resolver12 *resolver12;
    struct Gsr12 *gsr12;
    IndirectCommands12 indirect;
    uint64_t tick_mask, tick_hz;
    uint64_t batch, frames; // The open batch, and how many frames it has presented.
    uint64_t pass_serial12; // Grows with every pass that opens, except those of record11.h.
    Waves12 waves12;
    int rendering, layer_output, typed_load12, bounded12, flat_map12, direct_samplers12, null12, wave_ext12, dot_ext12, dots12, maximal, sliced3d, int64_enabled, format_list12;
    VkBool32 view_min_lod12;
    int image_mode12; // 0 until the first heap or shader that needs it, then an image_modes12
    uint32_t image_elements12; // zero if images always go through the map
    uint32_t shader_integer_caps12;
    uint32_t half12; // Set by half_support12.
    VkBool32 preserve32, flush32;
    int sparse_buffer12, sparse_image12, sparse_volume12;
    struct SliceCopy12 *slice_copies;
    Target *windows12[64];
    uint32_t open_windows12;
    struct Heap12 *zero_tile12, *plane_heap12, *sink12;
    struct ZeroView12 *zero_views12;
    // Bit zero allows minimum and maximum reduction. Bit one allows mirror-once addressing.
    unsigned sampler_ext12;
    uint32_t max_divisor, zero_divisor, portability, packed4444, demote, filter_cubic;
    VkExtent3D extent;
    VkFormat target_format;
    size_t offset, pitch;
    int recording, copied, pending, readable;
    VkImageFormatProperties mip_limits12[100];
    // Legacy rendering only. Color or depth, log2(samples), DXGI format.
    VkRenderPass clear_passes12[2][7][FORMAT_COUNT12];
} Gpu;

#include "executable12.h"

// Whether an earlier batch than the last submitted or open one still waits for its fence.
static int is_held12(const Gpu *g, uint64_t batch) {
    for (unsigned i = 0; i < g->held12; ++i)
        if (g->held_batch12[i] == batch)
            return 1;
    return 0;
}

// The open batch, or a submitted one whose fence is still pending.
static int in_flight(const Gpu *g, uint64_t batch) {
    return batch && (is_held12(g, batch) || ((g->recording || g->pending) && batch == g->batch));
}

// The original APK protocol reads each frame back before the next one.
static int overlaps11(const Gpu *g) {
#ifdef BLACK_DISPLAY
    if (g->display)
        return g->local_gpu && !g->copied;
#endif
    return !g->copied;
}

static int idle(const Gpu *g) { return !g->recording && !g->pending && !g->held12; }

#define CHECK(expr)                                                                                    \
    do {                                                                                               \
        VkResult result = (expr);                                                                      \
        if (result != VK_SUCCESS)                                                                      \
            return result;                                                                             \
    } while (0)

#include "pools12.h"
#include "driver_stats12.h"

void black_host_memory(uint64_t *total, uint64_t *available);

#define HOST_RESERVE (1ull << 30)

static int trim_direct11(Gpu *g);

// Only after cheaper retries have failed. Advice never counts as free
// space. A real driver OOM may also mean fragmentation or a heap limit,
// so retry only if measured host pressure has actually cleared.
static int recover_memory(Gpu *g, int rc, uint64_t bytes, uint64_t goal) {
    if (rc != VK_ERROR_OUT_OF_DEVICE_MEMORY)
        return 0;
    // Retry a failed driver allocation after freeing our own storage.
    // A budget check still has to measure the available memory below.
    if (trim_direct11(g) && !goal)
        return 1;
    if (!g->pageout || g->batch < g->retry_pageout ||
        !bytes || bytes > g->adapter->info.shared / 2 ||
        (g->adapter->max_allocation_size && bytes > g->adapter->max_allocation_size))
        return 0;
    uint64_t total, available;
    black_host_memory(&total, &available);
    if (!available || bytes > total / 2)
        return 0;
    // A smaller transfer may already fit. A real driver failure with
    // sufficient host memory is not a reason to page out or retry.
    if (available >= HOST_RESERVE + bytes)
        return goal != 0;
    g->guest_cursor = g->pageout(g->guest_base, g->guest_len, g->guest_cursor,
                                 goal ? goal : HOST_RESERVE + bytes);
    black_host_memory(&total, &available);
    if (bytes <= total / 2 && available >= HOST_RESERVE + bytes)
        return 1;
    g->retry_pageout = g->batch + 60;
    return 0;
}

// Both limits apply to a VkDevice, including buffers, images, sparse pages
// and imported display images. The device lane serializes these calls.
#define allocate_device_memory(g, info, out) allocate_memory_for(g, info, out, __func__)
static VkResult allocate_memory_for(Gpu *g, const VkMemoryAllocateInfo *info, VkDeviceMemory *out, const char *who) {
    if (g->allocation_count >= g->adapter->limits.maxMemoryAllocationCount)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (g->adapter->max_allocation_size && info->allocationSize > g->adapter->max_allocation_size)
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    VkDeviceMemory memory;
    CHECK(vkAllocateMemory(g->device, info, NULL, &memory));
    ++g->allocation_count;
    ledger_add(memory, info->allocationSize, who);
    *out = memory;
    return VK_SUCCESS;
}

static void free_device_memory(Gpu *g, VkDeviceMemory memory) {
    if (memory) {
        ledger_remove(memory);
        vkFreeMemory(g->device, memory, NULL);
        --g->allocation_count;
    }
}

static void expire_all12(Gpu *g) {
    g->floor12 = ++g->view_epoch12;
}

static uint64_t *expired12(Gpu *g, uint64_t handle) {
    return &g->expired12[handle * UINT64_C(0x9e3779b97f4a7c15) >> 52];
}

// Call it for every image view, sampler or buffer that a set may name, before
// Vulkan can hand out the same handle again.
static void expire12(Gpu *g, uint64_t handle) {
    if (!g->keep_sets12)
        expire_all12(g);
    else if (handle)
        *expired12(g, handle) = ++g->view_epoch12;
}

static void free_host_buffer(Gpu *g, HostBuffer *buffer) {
    expire12(g, (uint64_t)buffer->buffer);
    if (buffer->mapped)
        vkUnmapMemory(g->device, buffer->memory);
    vkDestroyBuffer(g->device, buffer->buffer, NULL);
    free_device_memory(g, buffer->memory);
}

static void collect_heaps12(Gpu *g, int all);
static size_t free_parked12(Gpu *g, uint64_t *ranges, size_t capacity);
static void collect_surfaces12(Gpu *g, int all);
static void free_zero_views12(Gpu *g);
static void discard_slices12(Gpu *g);
static void collect_queries12(Gpu *g);
static void free_indirect12(Gpu *g);
static void free_resolver12(Gpu *g);
static void free_gsr12(Gpu *g);
static void free_queries(Gpu *g);
static void reset_queries(Gpu *g);
static int collect_queries(Gpu *g);
static void free_draw(Gpu *g);
static void stop_record11(Gpu *g);
static void free_direct12(Gpu *g);
static void free_upscale(Gpu *g);
static void free_fills12(Gpu *g);
static void free_pipelines12(Gpu *g);
static void free_residents12(Gpu *g);
static void release_resident12(Gpu *g, const void *object);
static void resident_support12(Gpu *g);
static void free_compute11(Gpu *g);
static void free_defer12(Gpu *g);
static void free_geometry(Gpu *g);
static void free_material(Gpu *g);

static void free_exchange12(Gpu *g);
static void free_target(Gpu *g, Target *target) {
#ifdef __APPLE__
    free_surface(&target->metal);
#endif
    vkDestroyImage(g->device, target->image, NULL);
    free_device_memory(g, target->texture);
#ifdef BLACK_DISPLAY
    if (target->frame)
        AHardwareBuffer_release(target->frame);
    vkDestroyFence(g->device, target->present_fence, NULL);
    if (target->release_fd >= 0)
        close(target->release_fd);
#endif
}

// Only the dispatcher can return a reservation to the guest allocator.
uint64_t black_gpu_return_geometry11(Gpu *g) {
    return g->returned_count11 ? g->returned11[--g->returned_count11] : 0;
}

// A D3D11 device can be recreated inside a live guest. Only return
// reservations the driver actually relinquished at teardown.
size_t black_gpu_destroy_ranges11(Gpu *g, uint64_t *ranges, size_t capacity) {
    size_t reclaimed = 0;
    if (!g)
        return 0;
    if (g->device) {
        vkDeviceWaitIdle(g->device);
        stop_record11(g);
        drop_pending(&pending_barrier, g->cmd);
        vkDestroyCommandPool(g->device, g->splits11.pool, NULL);
        for (unsigned i = 0; i < HOLE_FORMATS11; ++i)
            vkDestroyRenderPass(g->device, g->hole_passes11[i].pass, NULL);
        free_defer12(g);
        if (g->pending && g->stats.time)
            gpu_time_complete(g->stats.time);
        gpu_time_free(g->stats.time);
#ifdef __APPLE__
        if (g->publish)
            send_surface(g->display_port, g->publish);
        if (g->display_port)
            mach_port_deallocate(mach_task_self(), g->display_port);
#endif
#ifdef BLACK_DISPLAY
        stop_publisher(g->publisher);
        discard_export12(&g->forward12);
        if (g->completion_fd >= 0)
            close(g->completion_fd);
        black_present_close(g->presenter);
        if (g->latency) {
            close_latency(g->latency);
            free(g->latency);
        }
        vkDestroySemaphore(g->device, g->exported, NULL);
        vkDestroySemaphore(g->device, g->imported, NULL);
#endif
        vkDestroyFence(g->device, g->ready, NULL);
        vkDestroyFence(g->device, g->flush_fence11, NULL);
        stop_cleaner12(g);
        close_pool12(g->device, &g->commands12);
        free_direct12(g);
        free_queries(g);
        collect_queries12(g);
        free_indirect12(g);
        free_resolver12(g);
        free_gsr12(g);
        discard_slices12(g);
        free_exchange12(g);
        free_zero_views12(g);
        collect_surfaces12(g, 1);
        free_pipelines12(g);
        free_residents12(g);
        free_draw(g);
        free_upscale(g);
        free_fills12(g);
        free_compute11(g);
        // Staging resources can borrow slices owned by geometry.
        free_material(g);
        free_geometry(g);
        collect_heaps12(g, 1);
        reclaimed = free_parked12(g, ranges, capacity);
        while (reclaimed < capacity && g->returned_count11)
            ranges[reclaimed++] = black_gpu_return_geometry11(g);
        free_host_buffer(g, &g->readback);
        for (uint32_t i = 0; i < g->target_count; ++i)
            free_target(g, &g->targets[i]);
        vkDestroyDevice(g->device, NULL);
        barrier_device(-1);
    }
    free_driver12(g->driver12);
    free(g->meter12);
    free_gpu_stats(&g->stats);
    black_catalog_release(g->catalog);
    free(g);
    return reclaimed;
}

void black_gpu_destroy(Gpu *g) {
    black_gpu_destroy_ranges11(g, NULL, 0);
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

#ifdef VK_EXT_host_image_copy
// The instance requests at most Vulkan 1.2. Even on newer devices enable
// the extension dependencies explicitly, or retain the transfer path.
enum { HOST_IMAGE11 = 1, HOST_COMMANDS11 = 2, HOST_FORMAT11 = 4 };

static int open_device11(Gpu *g, VkDeviceCreateInfo *device, const char **extensions, uint32_t version) {
    if (!g->catalog->api11 || version < VK_API_VERSION_1_1 ||
        g->host_extensions11 != (HOST_IMAGE11 | HOST_COMMANDS11 | HOST_FORMAT11))
        return vkCreateDevice(g->physical, device, NULL, &g->device);
    VkPhysicalDeviceHostImageCopyFeaturesEXT host = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_HOST_IMAGE_COPY_FEATURES_EXT};
    VkPhysicalDeviceFeatures2 f = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &host};
    vkGetPhysicalDeviceFeatures2(g->physical, &f);
    if (!host.hostImageCopy)
        return vkCreateDevice(g->physical, device, NULL, &g->device);
    VkDeviceCreateInfo extra = *device;
    extensions[extra.enabledExtensionCount++] = VK_KHR_COPY_COMMANDS_2_EXTENSION_NAME;
    extensions[extra.enabledExtensionCount++] = VK_KHR_FORMAT_FEATURE_FLAGS_2_EXTENSION_NAME;
    extensions[extra.enabledExtensionCount++] = VK_EXT_HOST_IMAGE_COPY_EXTENSION_NAME;
    host.pNext = (void *)extra.pNext;
    extra.pNext = &host;
    VkResult rc = vkCreateDevice(g->physical, &extra, NULL, &g->device);
    if (rc == VK_ERROR_FEATURE_NOT_PRESENT || rc == VK_ERROR_EXTENSION_NOT_PRESENT)
        return vkCreateDevice(g->physical, device, NULL, &g->device);
    if (!rc) {
        g->host_copy11 = (PFN_vkCopyMemoryToImageEXT)vkGetDeviceProcAddr(g->device, "vkCopyMemoryToImageEXT");
        g->host_layout11 = (PFN_vkTransitionImageLayoutEXT)vkGetDeviceProcAddr(g->device, "vkTransitionImageLayoutEXT");
        // Only read completed images in their existing shader layout. Leave
        // other drivers on the queue transfer path, including truncated lists.
        VkImageLayout layouts[32];
        VkPhysicalDeviceHostImageCopyPropertiesEXT info = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_HOST_IMAGE_COPY_PROPERTIES_EXT,
            .copySrcLayoutCount = 32, .pCopySrcLayouts = layouts};
        VkPhysicalDeviceProperties2 properties = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &info};
        vkGetPhysicalDeviceProperties2(g->physical, &properties);
        for (uint32_t i = 0; i < info.copySrcLayoutCount && i < 32; ++i)
            if (layouts[i] == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL) {
                g->host_read11 = (PFN_vkCopyImageToMemoryEXT)vkGetDeviceProcAddr(g->device, "vkCopyImageToMemoryEXT");
                break;
            }
    }
    return rc;
}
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
#ifdef VK_EXT_host_image_copy
            if (!strcmp(props[i].extensionName, VK_EXT_HOST_IMAGE_COPY_EXTENSION_NAME))
                g->host_extensions11 |= HOST_IMAGE11;
            if (!strcmp(props[i].extensionName, VK_KHR_COPY_COMMANDS_2_EXTENSION_NAME))
                g->host_extensions11 |= HOST_COMMANDS11;
            if (!strcmp(props[i].extensionName, VK_KHR_FORMAT_FEATURE_FLAGS_2_EXTENSION_NAME))
                g->host_extensions11 |= HOST_FORMAT11;
#endif
#ifdef BLACK_DISPLAY
            if (g->display && g->catalog->api11) {
                if (!strcmp(props[i].extensionName, VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME))
                    g->sync_fd = semaphore_sync_fd(physical);
                if (!strcmp(props[i].extensionName, VK_KHR_EXTERNAL_FENCE_FD_EXTENSION_NAME))
                    g->fence_fd = fence_sync_fd(physical);
            }
#endif
#ifdef BLACK_SSBO_DXIL
            if (!strcmp(props[i].extensionName, VK_KHR_SHADER_MAXIMAL_RECONVERGENCE_EXTENSION_NAME))
                g->maximal = 1;
#endif
            if (!strcmp(props[i].extensionName, VK_KHR_PIPELINE_LIBRARY_EXTENSION_NAME))
                g->library_ext12 |= 1;
            if (!strcmp(props[i].extensionName, VK_EXT_GRAPHICS_PIPELINE_LIBRARY_EXTENSION_NAME))
                g->library_ext12 |= 2;
            if (!strcmp(props[i].extensionName, VK_EXT_MEMORY_PRIORITY_EXTENSION_NAME))
                g->priority_ext12 |= 1;
            if (!strcmp(props[i].extensionName, VK_EXT_PAGEABLE_DEVICE_LOCAL_MEMORY_EXTENSION_NAME))
                g->priority_ext12 |= 2;
            g->placed_ext12 |= placed_extension12(props[i].extensionName);
            if (!strcmp(props[i].extensionName, VK_EXT_SHADER_DEMOTE_TO_HELPER_INVOCATION_EXTENSION_NAME))
                g->demote = 1;
            if (!strcmp(props[i].extensionName, VK_KHR_DRAW_INDIRECT_COUNT_EXTENSION_NAME))
                g->count_ext12 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_SUBGROUP_SIZE_CONTROL_EXTENSION_NAME))
                g->wave_ext12 = 1;
            if (!strcmp(props[i].extensionName, VK_KHR_SHADER_INTEGER_DOT_PRODUCT_EXTENSION_NAME))
                g->dot_ext12 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_ROBUSTNESS_2_EXTENSION_NAME))
                g->null12 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_SAMPLER_FILTER_MINMAX_EXTENSION_NAME))
                g->sampler_ext12 |= 1;
            if (!strcmp(props[i].extensionName, VK_KHR_SAMPLER_MIRROR_CLAMP_TO_EDGE_EXTENSION_NAME))
                g->sampler_ext12 |= 2;
            if (!strcmp(props[i].extensionName, VK_EXT_4444_FORMATS_EXTENSION_NAME))
                g->packed4444 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_FILTER_CUBIC_EXTENSION_NAME)) {
                const char *mode = getenv("BLACK_UPSCALE");
                g->filter_cubic = mode && !strcmp(mode, "cubic");
            }
            if (!strcmp(props[i].extensionName, "VK_KHR_portability_subset"))
                g->portability = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_CALIBRATED_TIMESTAMPS_EXTENSION_NAME))
                g->calibrated = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_DESCRIPTOR_INDEXING_EXTENSION_NAME))
                g->indexing_ext12 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_IMAGE_VIEW_MIN_LOD_EXTENSION_NAME))
                g->view_min_lod12 = 1;
            if (!strcmp(props[i].extensionName, VK_EXT_IMAGE_SLICED_VIEW_OF_3D_EXTENSION_NAME))
                g->sliced3d = 1;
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
    g->divisor_start12 = !khr || promoted.supportsNonZeroFirstInstance;
    return khr ? VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME : VK_EXT_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME;
}

int black_gpu_input_rate(const Gpu *g, uint32_t rate) {
    // Non-native rates use a constant vertex binding for each run of instances.
    return rate <= 1 || g != NULL;
}

static int native_rate(const Gpu *g, uint32_t rate) {
    return rate <= 1 || (g && (rate == UINT32_MAX ? g->zero_divisor : rate <= g->max_divisor));
}

// Use the same sample pattern for every attachment of a pass, including depth.
int black_pair_samples12(const Gpu *g) {
    if (!g)
        return 0;
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    VkSampleCountFlags counts = l->framebufferColorSampleCounts & l->framebufferDepthSampleCounts;
    return !(counts & VK_SAMPLE_COUNT_8_BIT) && (counts & VK_SAMPLE_COUNT_4_BIT);
}

static uint32_t physical_samples12(const Gpu *g, uint32_t samples) {
    if (samples != 8 || !black_pair_samples12(g))
        return samples;
    static atomic_flag warned = ATOMIC_FLAG_INIT;
    if (!atomic_flag_test_and_set(&warned))
        fprintf(stderr, "compat vk12 using four physical samples for eight (pairs i and i+4)\n");
    return 4;
}

int black_null_descriptors12(const Gpu *g) { return g && g->null12; }
int black_gpu_draw_parameters12(const Gpu *g) { return g && g->draw_parameters12; }
int black_gpu_layer_output(const Gpu *g) { return g && g->layer_output; }
// The bits of black_dxil_bounds. The second needs constant buffers to end within 16 bytes too.
uint32_t black_gpu_bounded12(const Gpu *g) { return g && g->bounded12 ? 1 | black_uniform_zero() << 1 : 0; }
int black_gpu_robust12(const Gpu *g) { return g && g->robust_access; }
uint32_t black_gpu_constant_wave12(const Gpu *g) { return g ? g->waves12.lanes : 0; }
uint32_t black_gpu_group_wave12(const Gpu *g) { return g ? group_wave12(&g->waves12, g->tiles.adreno) : 0; }

// Present neighbouring scalar reads together, with a common base, so
// Adreno can combine them. BLACK_WORD_RUNS12=0 keeps the original order.
int black_gpu_word_runs12(const Gpu *g) {
    const char *runs = getenv("BLACK_WORD_RUNS12");
    return g && g->tiles.adreno && g->bounded12 && (!runs || strcmp(runs, "0"));
}
int black_gpu_typed_load12(const Gpu *g) { return g && g->typed_load12; }

enum { HALF12 = 1, HALF_MODES12 = 2 };

// Whether shaders may calculate with 16 bits, and whether they have to ask for
// what Direct3D 12 promises about halves: denormals and rounding to even.
// With BLACK_HALF12=0 programs are told to use their 32-bit shaders. So they are
// on Adreno unless BLACK_HALF12=1, because its compiler gets some of these
// operations wrong (E031.50.19): two constants read at once, the least of the
// denormals of a wave, an infinity that goes through a typed buffer.
static uint32_t half_support12(const VkPhysicalDeviceLimits *l, const VkPhysicalDeviceFloatControlsProperties *f,
                               int adreno) {
    const char *half = getenv("BLACK_HALF12");
    if (half ? !strcmp(half, "0") : adreno)
        return 0;
    // Past 128 bytes the skew of a view has no room for one that starts in the
    // middle of a word.
    if (!f->shaderSignedZeroInfNanPreserveFloat16 || l->minStorageBufferOffsetAlignment > 128)
        return 0;
    if (f->shaderDenormPreserveFloat16 && f->shaderRoundingModeRTEFloat16 &&
        f->denormBehaviorIndependence == VK_SHADER_FLOAT_CONTROLS_INDEPENDENCE_ALL &&
        f->roundingModeIndependence == VK_SHADER_FLOAT_CONTROLS_INDEPENDENCE_ALL)
        return HALF12 | HALF_MODES12;
#ifdef __APPLE__
    return HALF12; // Metal does both without being asked.
#else
    return 0;
#endif
}

int black_gpu_local(void) {
#if defined(BLACK_GAME_DISPLAY) || defined(__APPLE__)
    const char *local = getenv("BLACK_LOCAL_GPU");
    const char *offscreen = getenv("BLACK_OFFSCREEN");
    return (!local || strcmp(local, "0")) && (!offscreen || strcmp(offscreen, "1"));
#else
    return 0; // APK renderer and pattern clients use the original display protocol.
#endif
}

// Only a local UMA device can ask its own guest to relieve pressure.
// No guest pointers or mapped bytes travel to the display receiver.
void black_gpu_guest(Gpu *g, uintptr_t base, uintptr_t len, GuestPageout pageout) {
    g->pageout = (g->adapter->d3d12 & UMA12) ? pageout : NULL;
    g->guest_base = base;
    g->guest_len = len;
    g->guest_cursor = g->retry_pageout = 0;
}

int black_gpu_create(Gpu **out, Catalog *catalog, uint32_t index, int capabilities_only) {
    if (!catalog || index >= catalog->count)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    Gpu *g = *out = calloc(1, sizeof(Gpu));
    if (!g)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    g->current = g->targets;
    g->target_count = 1;
    g->target_id11 = UINT32_MAX;
    g->target_mip11 = 0;
    g->depth_id11 = UINT32_MAX;
    const char *stats = getenv("BLACK_LOAD_STATS");
    g->stats.enabled = stats && !strcmp(stats, "1");
    const char *pipeline_stats = getenv("BLACK_PIPELINE_STATS");
    g->pipeline_stats12 = pipeline_stats && !strcmp(pipeline_stats, "1");
    // BLACK_SETS12=0 rebuilds D3D12 descriptor sets in every submission.
    const char *sets = getenv("BLACK_SETS12");
    g->lasting_sets12 = !sets || strcmp(sets, "0");
    // BLACK_KEEP_SETS12=0 forgets them all when any view or buffer is destroyed.
    const char *keep_sets = getenv("BLACK_KEEP_SETS12");
    g->keep_sets12 = !keep_sets || strcmp(keep_sets, "0");
    // BLACK_POOL_SETS12=0 allocates each set again after its pool is recycled.
    const char *pool_sets = getenv("BLACK_POOL_SETS12");
    g->pool_sets12 = !pool_sets || strcmp(pool_sets, "0");
    atomic_init(&g->cache12, VK_NULL_HANDLE);
    atomic_init(&g->cache_bytes12, 0);
    atomic_init(&g->ready_jobs12, NULL);
    atomic_init(&g->built12, 0);
    atomic_init(&g->warm_batch12, 0);
    g->local_gpu = black_gpu_local();
#ifdef BLACK_DISPLAY
    g->completion_fd = NO_EXPORT;
    g->forward12.acquire = -1;
#ifdef BLACK_GAME_DISPLAY
    g->display = g->local_gpu;
#else
    g->display = 1;
#endif
    for (int i = 0; i < BLACK_FRAMES; ++i) {
        g->targets[i].release_fd = -1;
        g->targets[i].slot = i;
    }
    g->exchange.spare.release_fd = -1;
    g->exchange.spare.slot = BLACK_FRAMES;
#endif
    g->catalog = catalog;
    ++catalog->refs;
    Adapter *adapter = &catalog->items[index];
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
    VkPhysicalDeviceFeatures supported;
    vkGetPhysicalDeviceFeatures(g->physical, &supported);
    black_profile_features(&supported);
    g->precise_occlusion12 = supported.occlusionQueryPrecise;
    g->first_instance12 = supported.drawIndirectFirstInstance;
    g->multi_draw12 = supported.multiDrawIndirect;
    g->bias_clamp11 = supported.depthBiasClamp;
    g->wireframe12 = supported.fillModeNonSolid;
    g->dual_source12 = supported.dualSrcBlend;
    g->logic12 = supported.logicOp;
    VkPhysicalDeviceFeatures enabled = {.textureCompressionBC = adapter->bc,
                                        .shaderImageGatherExtended = supported.shaderImageGatherExtended,
                                        .occlusionQueryPrecise = supported.occlusionQueryPrecise,
                                        .drawIndirectFirstInstance = g->first_instance12,
                                        .multiDrawIndirect = g->multi_draw12,
                                        .depthBiasClamp = g->bias_clamp11,
                                        .fillModeNonSolid = g->wireframe12,
                                        .dualSrcBlend = g->dual_source12,
                                        .logicOp = g->logic12,
                                        .robustBufferAccess = supported.robustBufferAccess,
                                        .pipelineStatisticsQuery = supported.pipelineStatisticsQuery && gpu_fragments(),
                                        .tessellationShader = adapter->tessellation,
                                        .imageCubeArray = adapter->cube_array,
                                        .fragmentStoresAndAtomics = adapter->pixel_store11,
                                        .independentBlend = !!(adapter->d3d12 & INDEPENDENT_BLEND12),
                                        .depthClamp = !!(adapter->d3d12 & DEPTH_CLAMP12),
                                        .samplerAnisotropy = adapter->max_anisotropy > 0};
    VkPhysicalDeviceProperties sparse_props;
    vkGetPhysicalDeviceProperties(g->physical, &sparse_props);
    if ((adapter->queue_flags & VK_QUEUE_SPARSE_BINDING_BIT) && supported.sparseBinding &&
        sparse_props.sparseProperties.residencyNonResidentStrict) {
        enabled.sparseBinding = VK_TRUE;
        enabled.sparseResidencyBuffer = g->sparse_buffer12 = supported.sparseResidencyBuffer;
        enabled.sparseResidencyImage2D = g->sparse_image12 = supported.sparseResidencyImage2D;
        enabled.sparseResidencyImage3D = g->sparse_volume12 = supported.sparseResidencyImage3D;
    }
    VkDeviceCreateInfo device = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                                 .pEnabledFeatures = &enabled,
                                 .queueCreateInfoCount = 1,
                                 .pQueueCreateInfos = &q};
    const char *extensions[44];
    g->filter_cubic &= g->catalog->api11 && sparse_props.apiVersion >= VK_API_VERSION_1_1;
    if (g->filter_cubic)
        extensions[device.enabledExtensionCount++] = VK_EXT_FILTER_CUBIC_EXTENSION_NAME;
    if (!g->catalog->api11)
        g->sampler_ext12 = 0;
    if (g->sampler_ext12 & 1)
        extensions[device.enabledExtensionCount++] = VK_EXT_SAMPLER_FILTER_MINMAX_EXTENSION_NAME;
    if (g->sampler_ext12 & 2)
        extensions[device.enabledExtensionCount++] = VK_KHR_SAMPLER_MIRROR_CLAMP_TO_EDGE_EXTENSION_NAME;
    if (g->count_ext12 && g->multi_draw12)
        extensions[device.enabledExtensionCount++] = VK_KHR_DRAW_INDIRECT_COUNT_EXTENSION_NAME;
#ifdef __APPLE__
    // With the subset enabled, the corresponding feature bits must be
    // requested explicitly for mutable views, swizzles and zero-stride input.
    VkPhysicalDevicePortabilitySubsetFeaturesKHR subset = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PORTABILITY_SUBSET_FEATURES_KHR};
    if (g->portability && g->catalog->api11) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &subset};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        subset.pNext = (void *)device.pNext;
        device.pNext = &subset;
    }
    const char *surface = getenv("BLACK_IOSURFACE");
    if (g->local_gpu && surface && *surface) {
        g->display_port = display_port(surface);
        if (!MACH_PORT_VALID(g->display_port))
            return VK_ERROR_INITIALIZATION_FAILED;
        extensions[device.enabledExtensionCount++] = VK_EXT_METAL_OBJECTS_EXTENSION_NAME;
    }
#endif
#ifdef BLACK_DISPLAY
    if (g->display) {
        extensions[device.enabledExtensionCount++] = VK_ANDROID_EXTERNAL_MEMORY_ANDROID_HARDWARE_BUFFER_EXTENSION_NAME;
        extensions[device.enabledExtensionCount++] = VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME;
        if (g->sync_fd)
            extensions[device.enabledExtensionCount++] = VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME;
        else if (g->fence_fd)
            extensions[device.enabledExtensionCount++] = VK_KHR_EXTERNAL_FENCE_FD_EXTENSION_NAME;
        g->family = family;
    }
#endif
    if (g->layer_output)
        extensions[device.enabledExtensionCount++] = VK_EXT_SHADER_VIEWPORT_INDEX_LAYER_EXTENSION_NAME;
    if (g->portability)
        extensions[device.enabledExtensionCount++] = "VK_KHR_portability_subset";
    VkPhysicalDeviceVertexAttributeDivisorFeaturesEXT divisor = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_EXT,
        .vertexAttributeInstanceRateDivisor = VK_TRUE,
        .vertexAttributeInstanceRateZeroDivisor = g->zero_divisor};
    if (divisor_extension) {
        extensions[device.enabledExtensionCount++] = divisor_extension;
        divisor.pNext = (void *)device.pNext;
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
    const char *keep = getenv("BLACK_KEEP_PIPELINES");
    g->keep_pipelines12 = keep ? (uint32_t)strtoul(keep, NULL, 10) : KEEP_PIPELINES12;
    // BLACK_LIVE_PIPELINES=COUNT,BATCHES, for tests of what follows.
    const char *live = getenv("BLACK_LIVE_PIPELINES");
    g->live_pipelines12 = LIVE_PIPELINES12;
    g->idle_batches12 = IDLE_BATCHES12;
    if (live)
        sscanf(live, "%u,%u", &g->live_pipelines12, &g->idle_batches12);
    const char *loose = getenv("BLACK_LOOSE_STRIDES12");
#ifdef __APPLE__
    g->loose_strides12 = loose && !strcmp(loose, "1"); // Metal rejects overlapping elements in any case.
#else
    g->loose_strides12 = !loose || strcmp(loose, "0");
#endif
    const char *views = getenv("BLACK_ANY_VIEWS12");
    g->any_views12 = !views || strcmp(views, "0");
    // One leaves the processor waiting when a frame needs several submissions.
    const char *held = getenv("BLACK_HELD12");
    g->held_limit12 = held && *held >= '1' && *held <= '0' + HELD12 ? (unsigned)(*held - '0') : HELD12;
    // Request only supported shader features. Descriptor indexing is core from Vulkan 1.2.
    VkPhysicalDeviceProperties props;
    vkGetPhysicalDeviceProperties(g->physical, &props);
    VkPhysicalDeviceGraphicsPipelineLibraryFeaturesEXT library = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_GRAPHICS_PIPELINE_LIBRARY_FEATURES_EXT};
    const char *libraries = getenv("BLACK_PIPELINE_LIBRARY");
    if (g->library_ext12 == 3 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1 &&
        (!libraries || strcmp(libraries, "0"))) {
        VkPhysicalDeviceFeatures2 f = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                       .pNext = &library};
        vkGetPhysicalDeviceFeatures2(g->physical, &f);
        if (library.graphicsPipelineLibrary) {
            extensions[device.enabledExtensionCount++] = VK_KHR_PIPELINE_LIBRARY_EXTENSION_NAME;
            extensions[device.enabledExtensionCount++] = VK_EXT_GRAPHICS_PIPELINE_LIBRARY_EXTENSION_NAME;
            library.pNext = (void *)device.pNext;
            device.pNext = &library;
            g->graphics_library12 = 1;
        }
    }
    VkPhysicalDeviceShaderDrawParametersFeatures draw_params = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_DRAW_PARAMETERS_FEATURES};
    if (g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        g->requirements2 = 1;
        if (props.apiVersion >= VK_API_VERSION_1_2 || g->indexing_ext12) {
            if (props.apiVersion < VK_API_VERSION_1_2)
                extensions[device.enabledExtensionCount++] = VK_EXT_DESCRIPTOR_INDEXING_EXTENSION_NAME;
            g->indexed_limits12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_PROPERTIES;
            VkPhysicalDeviceProperties2 indexed = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                                    .pNext = &g->indexed_limits12};
            vkGetPhysicalDeviceProperties2(g->physical, &indexed);
            black_profile_indexed(&g->indexed_limits12);
            g->indexing12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_FEATURES;
            draw_params.pNext = &g->indexing12;
        }
        VkPhysicalDeviceFeatures2 f = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                       .pNext = &draw_params};
        vkGetPhysicalDeviceFeatures2(g->physical, &f);
        black_profile_features(&f.features);
        // Only the sets that follow a whole D3D12 heap change after binding.
        VkPhysicalDeviceDescriptorIndexingFeatures *index = &g->indexing12;
        const VkBool32 late = index->descriptorBindingUniformBufferUpdateAfterBind &&
            index->descriptorBindingStorageBufferUpdateAfterBind &&
            index->descriptorBindingUniformTexelBufferUpdateAfterBind &&
            index->descriptorBindingStorageTexelBufferUpdateAfterBind &&
            index->descriptorBindingSampledImageUpdateAfterBind &&
            index->descriptorBindingStorageImageUpdateAfterBind;
        index->descriptorBindingUniformBufferUpdateAfterBind = late;
        index->descriptorBindingStorageBufferUpdateAfterBind = late;
        index->descriptorBindingUniformTexelBufferUpdateAfterBind = late;
        index->descriptorBindingStorageTexelBufferUpdateAfterBind = late;
        index->descriptorBindingSampledImageUpdateAfterBind = late;
        index->descriptorBindingStorageImageUpdateAfterBind = late;
        enabled.geometryShader = g->geometry12 = f.features.geometryShader;
        enabled.vertexPipelineStoresAndAtomics = f.features.vertexPipelineStoresAndAtomics;
        enabled.shaderInt64 = g->int64_enabled = f.features.shaderInt64;
        enabled.shaderInt16 = f.features.shaderInt16;
        enabled.shaderFloat64 = f.features.shaderFloat64;
        enabled.shaderStorageImageExtendedFormats = f.features.shaderStorageImageExtendedFormats;
        enabled.shaderStorageImageReadWithoutFormat = g->typed_load12 =
            f.features.shaderStorageImageReadWithoutFormat;
        enabled.shaderStorageImageWriteWithoutFormat = g->write_any11 =
            f.features.shaderStorageImageWriteWithoutFormat;
        enabled.shaderStorageImageMultisample = f.features.shaderStorageImageMultisample;
        enabled.shaderUniformBufferArrayDynamicIndexing = f.features.shaderUniformBufferArrayDynamicIndexing;
        enabled.shaderSampledImageArrayDynamicIndexing = f.features.shaderSampledImageArrayDynamicIndexing;
        enabled.shaderStorageBufferArrayDynamicIndexing = f.features.shaderStorageBufferArrayDynamicIndexing;
        enabled.shaderStorageImageArrayDynamicIndexing = f.features.shaderStorageImageArrayDynamicIndexing;
        enabled.shaderClipDistance = f.features.shaderClipDistance;
        enabled.shaderCullDistance = f.features.shaderCullDistance;
        enabled.sampleRateShading = f.features.sampleRateShading;
        enabled.robustBufferAccess = f.features.robustBufferAccess;
        g->robust_access = f.features.robustBufferAccess;
        if (draw_params.pNext)
            g->indexing12.pNext = (void *)device.pNext;
        else
            draw_params.pNext = (void *)device.pNext;
        device.pNext = &draw_params;
        g->draw_parameters12 = draw_params.shaderDrawParameters;
    }
    // These features are core in Vulkan 1.2.
    VkPhysicalDeviceShaderAtomicInt64Features atomic64 = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ATOMIC_INT64_FEATURES};
    VkPhysicalDevice16BitStorageFeatures storage16 = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_16BIT_STORAGE_FEATURES,
        .pNext = &atomic64};
    VkPhysicalDeviceShaderSubgroupExtendedTypesFeatures waves16 = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_SUBGROUP_EXTENDED_TYPES_FEATURES,
        .pNext = &storage16};
    VkPhysicalDeviceShaderFloat16Int8Features small = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES,
        .pNext = &waves16};
    // DXIL reads a constant buffer by component where it indexes one with a variable.
    VkPhysicalDeviceUniformBufferStandardLayoutFeatures packed_uniforms = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_UNIFORM_BUFFER_STANDARD_LAYOUT_FEATURES,
        .pNext = &small};
    if (g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_2) {
        // Typeless D3D12 images list their view family. Adreno keeps UBWC
        // for mutable images only when it can see every view format.
        const char *list = getenv("BLACK_FORMAT_LIST12");
        g->format_list12 = !list || strcmp(list, "0");
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &packed_uniforms};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        VkPhysicalDeviceFloatControlsProperties floats = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FLOAT_CONTROLS_PROPERTIES};
        VkPhysicalDeviceProperties2 controls = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                                 .pNext = &floats};
        vkGetPhysicalDeviceProperties2(g->physical, &controls);
        g->preserve32 = floats.shaderDenormPreserveFloat32 && !black_adreno_profile();
        g->flush32 = floats.denormBehaviorIndependence != VK_SHADER_FLOAT_CONTROLS_INDEPENDENCE_NONE &&
                     floats.shaderDenormFlushToZeroFloat32;
        // Shaders read halves of constants, root constants and varyings as 32
        // bits everywhere, because Adreno has no other way.
        storage16.uniformAndStorageBuffer16BitAccess = storage16.storagePushConstant16 =
            storage16.storageInputOutput16 = VK_FALSE;
        // No declared format reads a storage image of halves.
        if (enabled.shaderInt16 && small.shaderFloat16 && storage16.storageBuffer16BitAccess &&
            waves16.shaderSubgroupExtendedTypes && g->typed_load12)
            g->half12 = half_support12(&g->adapter->limits, &floats, props.vendorID == 0x5143);
        if (!enabled.shaderInt64)
            atomic64.shaderBufferInt64Atomics = atomic64.shaderSharedInt64Atomics = VK_FALSE;
        g->shader_integer_caps12 = (atomic64.shaderBufferInt64Atomics << 4) |
                                   (small.shaderInt8 << 5) | (atomic64.shaderSharedInt64Atomics << 6);
        atomic64.pNext = (void *)device.pNext;
        device.pNext = &packed_uniforms;
    }
    VkPhysicalDeviceImageViewMinLodFeaturesEXT lod = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_VIEW_MIN_LOD_FEATURES_EXT};
    if (g->view_min_lod12 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &lod};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        if (lod.minLod) {
            extensions[device.enabledExtensionCount++] = VK_EXT_IMAGE_VIEW_MIN_LOD_EXTENSION_NAME;
            lod.pNext = (void *)device.pNext;
            device.pNext = &lod;
        }
    }
    g->view_min_lod12 = lod.minLod;
    VkPhysicalDeviceImageSlicedViewOf3DFeaturesEXT sliced = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_SLICED_VIEW_OF_3D_FEATURES_EXT};
    if (g->sliced3d && !black_adreno_profile() && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &sliced};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        if (sliced.imageSlicedViewOf3D) {
            extensions[device.enabledExtensionCount++] = VK_EXT_IMAGE_SLICED_VIEW_OF_3D_EXTENSION_NAME;
            sliced.pNext = (void *)device.pNext;
            device.pNext = &sliced;
        }
    }
    g->sliced3d = sliced.imageSlicedViewOf3D;
    tile_features(&g->tiles, g->physical, g->catalog->api11, props.apiVersion, &device, extensions);
    prime_features11(&g->prime11, g->physical, g->tiles.state.extendedDynamicState, &device, extensions);
    device.ppEnabledExtensionNames = extensions;
    VkPhysicalDevice4444FormatsFeaturesEXT packed = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_4444_FORMATS_FEATURES_EXT};
    if (g->packed4444 && g->catalog->api11) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &packed};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        extensions[device.enabledExtensionCount++] = VK_EXT_4444_FORMATS_EXTENSION_NAME;
        packed.pNext = (void *)device.pNext;
        device.pNext = &packed;
    }
    g->packed4444 = packed.formatA4R4G4B4;
    // Reads of an unusable descriptor return zero, as Direct3D 12 null descriptors do.
    VkPhysicalDeviceRobustness2FeaturesEXT null = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT};
    if (g->null12 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &null};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        VkPhysicalDeviceRobustness2PropertiesEXT exact = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_PROPERTIES_EXT};
        VkPhysicalDeviceProperties2 limits = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = &exact};
        vkGetPhysicalDeviceProperties2(g->physical, &limits);
        // Direct3D 12 bounds each buffer view. The device does it when its size is exact.
        const char *bounded = getenv("BLACK_BOUNDED12"); // Zero keeps the guards in every shader.
        g->bounded12 = (!bounded || strcmp(bounded, "0")) && null.nullDescriptor && null.robustBufferAccess2 && device.pEnabledFeatures &&
                       device.pEnabledFeatures->robustBufferAccess && exact.robustStorageBufferAccessSizeAlignment &&
                       exact.robustStorageBufferAccessSizeAlignment <= 4;
        null.robustBufferAccess2 = g->bounded12;
        // A structured buffer of halves can end in the middle of a word.
        if (g->bounded12 && exact.robustStorageBufferAccessSizeAlignment > 2)
            g->half12 = 0;
        null.robustImageAccess2 = VK_FALSE;
        if (null.nullDescriptor) {
            extensions[device.enabledExtensionCount++] = VK_EXT_ROBUSTNESS_2_EXTENSION_NAME;
            null.pNext = (void *)device.pNext;
            device.pNext = &null;
        }
    }
    g->null12 = null.nullDescriptor;
    small.shaderFloat16 = storage16.storageBuffer16BitAccess = waves16.shaderSubgroupExtendedTypes = g->half12 != 0;
    VkPhysicalDeviceShaderDemoteToHelperInvocationFeatures demote = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_DEMOTE_TO_HELPER_INVOCATION_FEATURES};
    if (g->demote && g->catalog->api11) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &demote};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        if (demote.shaderDemoteToHelperInvocation) {
            extensions[device.enabledExtensionCount++] = VK_EXT_SHADER_DEMOTE_TO_HELPER_INVOCATION_EXTENSION_NAME;
            demote.pNext = (void *)device.pNext;
            device.pNext = &demote;
        }
    }
    g->demote = demote.shaderDemoteToHelperInvocation;
    // Shaders with packed products of 8 bits need sixteen operations for each without it.
    VkPhysicalDeviceShaderIntegerDotProductFeatures dots = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INTEGER_DOT_PRODUCT_FEATURES};
    const char *packed_dots = getenv("BLACK_DOT12");
    if (g->dot_ext12 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1 &&
        (!packed_dots || strcmp(packed_dots, "0"))) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &dots};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        VkPhysicalDeviceShaderIntegerDotProductProperties fast = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INTEGER_DOT_PRODUCT_PROPERTIES};
        VkPhysicalDeviceProperties2 limits = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &fast};
        vkGetPhysicalDeviceProperties2(g->physical, &limits);
        // Slower devices would do the same sixteen operations. A 2 asks for them all the same.
        if (!packed_dots || strcmp(packed_dots, "2"))
            dots.shaderIntegerDotProduct &= fast.integerDotProduct4x8BitPackedSignedAccelerated &&
                                            fast.integerDotProduct4x8BitPackedUnsignedAccelerated;
        if (dots.shaderIntegerDotProduct) {
            extensions[device.enabledExtensionCount++] = VK_KHR_SHADER_INTEGER_DOT_PRODUCT_EXTENSION_NAME;
            dots.pNext = (void *)device.pNext;
            device.pNext = &dots;
        }
    }
    g->dots12 = dots.shaderIntegerDotProduct;
    VkPhysicalDevicePageableDeviceLocalMemoryFeaturesEXT pageable = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PAGEABLE_DEVICE_LOCAL_MEMORY_FEATURES_EXT};
    VkPhysicalDeviceMemoryPriorityFeaturesEXT memory_priority = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PRIORITY_FEATURES_EXT, .pNext = &pageable};
    if (g->priority_ext12 == 3 && !black_adreno_profile() &&
        g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                                              .pNext = &memory_priority};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        if (memory_priority.memoryPriority && pageable.pageableDeviceLocalMemory) {
            extensions[device.enabledExtensionCount++] = VK_EXT_MEMORY_PRIORITY_EXTENSION_NAME;
            extensions[device.enabledExtensionCount++] = VK_EXT_PAGEABLE_DEVICE_LOCAL_MEMORY_EXTENSION_NAME;
            pageable.pNext = (void *)device.pNext;
            device.pNext = &memory_priority;
        }
    }
    PlacedFeatures12 placed;
    if (g->placed_ext12 == 3 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1 &&
        (g->placed_align12 = placed_support12(g->physical, &placed))) {
        extensions[device.enabledExtensionCount++] = "VK_KHR_map_memory2";
        extensions[device.enabledExtensionCount++] = "VK_EXT_map_memory_placed";
        placed.pNext = (void *)device.pNext;
        device.pNext = &placed;
    }
    VkPhysicalDeviceSubgroupSizeControlFeatures wave_control = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES};
    wave_features12(&g->waves12, g->physical,
                    g->wave_ext12 && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1, &wave_control,
                    &device, extensions);
    int calibrated = 0;
    if (g->calibrated)
        extensions[device.enabledExtensionCount++] = VK_EXT_CALIBRATED_TIMESTAMPS_EXTENSION_NAME;
#ifdef BLACK_DISPLAY
    calibrated = gpu_time_requested() && g->calibrated;
#endif
    if (!null.nullDescriptor)
        null.robustBufferAccess2 = VK_FALSE;
    robust_features(g->physical, g->catalog->api11, props.apiVersion, &null, &enabled, &device, extensions);
    g->image_access2 = null.robustImageAccess2;
    VkPhysicalDevicePipelineExecutablePropertiesFeaturesKHR executables;
    executable_features12(g, &executables, &device, extensions);
    VkPhysicalDeviceDeviceMemoryReportFeaturesEXT report = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEVICE_MEMORY_REPORT_FEATURES_EXT};
    VkDeviceDeviceMemoryReportCreateInfoEXT reports = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_DEVICE_MEMORY_REPORT_CREATE_INFO_EXT, .pfnUserCallback = ledger_report};
    if (ledger_on() && g->catalog->api11 && props.apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceFeatures2 features = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &report};
        vkGetPhysicalDeviceFeatures2(g->physical, &features);
        if (report.deviceMemoryReport) {
            extensions[device.enabledExtensionCount++] = VK_EXT_DEVICE_MEMORY_REPORT_EXTENSION_NAME;
            report.pNext = (void *)device.pNext;
            reports.pNext = &report;
            device.pNext = &reports;
        }
    }
#ifdef VK_EXT_host_image_copy
    CHECK(open_device11(g, &device, extensions, props.apiVersion));
#else
    CHECK(vkCreateDevice(g->physical, &device, NULL, &g->device));
#endif
    barrier_device(1);
    if (g->placed_align12) {
        g->map_placed12 = vkGetDeviceProcAddr(g->device, "vkMapMemory2KHR");
        g->unmap_placed12 = vkGetDeviceProcAddr(g->device, "vkUnmapMemory2KHR");
        if (!g->map_placed12 || !g->unmap_placed12)
            g->placed_align12 = 0;
    }
#ifdef __APPLE__
    // Exercise guest allocation and fallback even when MoltenVK lacks placed mappings.
    const char *uploads = getenv("BLACK_PLACED_UPLOADS");
    g->try_placed12 = uploads && !strcmp(uploads, "try");
    if (g->try_placed12)
        g->placed_align12 = 0;
#endif
    if (memory_priority.memoryPriority && pageable.pageableDeviceLocalMemory)
        g->set_priority12 = (PFN_vkSetDeviceMemoryPriorityEXT)
            vkGetDeviceProcAddr(g->device, "vkSetDeviceMemoryPriorityEXT");
    tile_commands(&g->tiles, g->device);
    g->tiles.adreno = props.vendorID == 0x5143;
    const char *stage = getenv("BLACK_STAGE_IMMEDIATE12");
    g->stage_immediate12 = stage ? !strcmp(stage, "1") : g->tiles.adreno;
    prime_commands11(&g->prime11, g->device, g->tiles.state.extendedDynamicState, g->portability, g->tiles.adreno);
    if (g->count_ext12 && g->multi_draw12) {
        g->draw_count12 = (PFN_vkCmdDrawIndirectCountKHR)
            vkGetDeviceProcAddr(g->device, "vkCmdDrawIndirectCountKHR");
        g->indexed_count12 = (PFN_vkCmdDrawIndexedIndirectCountKHR)
            vkGetDeviceProcAddr(g->device, "vkCmdDrawIndexedIndirectCountKHR");
        if (!g->indexed_count12)
            g->draw_count12 = NULL;
    }
    g->indexing12.pNext = NULL;
    resident_support12(g);
    vkGetDeviceQueue(g->device, family, 0, &g->queue);
    gpu_time_init(&g->stats, g->device, g->tick_mask, adapter->timestamp_ns, calibrated);
    if (g->calibrated && g->tick_hz)
        g->calibrate12 = (PFN_vkGetCalibratedTimestampsEXT)
            vkGetDeviceProcAddr(g->device, "vkGetCalibratedTimestampsEXT");
    CHECK(open_pool12(g, pool_way12(), &g->commands12));
    g->cmd = g->commands12.cmds[0];
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
#ifdef BLACK_DISPLAY
    if (!g->sync_fd && g->fence_fd)
        g->get_fence_fd = (PFN_vkGetFenceFdKHR)vkGetDeviceProcAddr(g->device, "vkGetFenceFdKHR");
#endif
    CHECK(vkCreateFence(g->device, &fence, NULL, &g->ready));
    fprintf(stderr, "Vulkan GPU: %s\n", adapter->info.name);
    return VK_SUCCESS;
}

static int memory_type_for(Gpu *g, VkMemoryRequirements req, VkMemoryPropertyFlags flags,
                           uint32_t *type, uint32_t *heap) {
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    for (uint32_t i = 0; i < props.memoryTypeCount; i++) {
        if ((req.memoryTypeBits & (1u << i)) && (props.memoryTypes[i].propertyFlags & flags) == flags) {
            if (heap)
                *heap = props.memoryTypes[i].heapIndex;
            *type = i;
            return VK_SUCCESS;
        }
    }
    return VK_ERROR_FEATURE_NOT_PRESENT;
}

#define allocate_on_heap(g, req, flags, out, heap) allocate_on_heap_for(g, req, flags, out, heap, __func__)
static int allocate_on_heap_for(Gpu *g, VkMemoryRequirements req, VkMemoryPropertyFlags flags,
                                VkDeviceMemory *out, uint32_t *heap, const char *who) {
    VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = req.size};
    CHECK(memory_type_for(g, req, flags, &info.memoryTypeIndex, heap));
    return allocate_memory_for(g, &info, out, who);
}

#define allocate(g, req, flags, out) allocate_on_heap(g, req, flags, out, NULL)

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

static int create_target(Gpu *g, uint32_t width, uint32_t height, uint32_t format, int storage) {
    if (g->current->image || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (format != 28 && format != 87)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
#ifdef BLACK_DISPLAY
    // A standalone texture in the game never crosses the process boundary.
    int shared = g->display && (!g->local_gpu || g->presenter);
    if (shared && format != 28)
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
    if (storage)
        image.usage |= VK_IMAGE_USAGE_STORAGE_BIT;
#ifdef BLACK_DISPLAY
    VkExternalMemoryImageCreateInfo external = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
        .handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID};
    if (shared) {
        image.pNext = &external;
        image.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    }
#endif
#ifdef __APPLE__
    image.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    VkExportMetalObjectCreateInfoEXT metal = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_METAL_OBJECT_CREATE_INFO_EXT,
        .exportObjectType = VK_EXPORT_METAL_OBJECT_TYPE_METAL_IOSURFACE_BIT_EXT};
    if (g->display_port && g->target_count > 1)
        image.pNext = &metal;
#endif
    if (g->current == g->targets) {
        g->mutable_swap = format == 28 && g->adapter->color11[1];
#ifdef BLACK_DISPLAY
        if (shared)
            g->mutable_swap = g->mutable_swap && mutable_frame(g, &image);
#endif
    }
    if (g->mutable_swap)
        image.flags = VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    CHECK(black_create_image(g->physical, g->device, &image, &g->current->image));
#ifdef BLACK_DISPLAY
    if (shared)
        return bind_framebuffer(g, storage);
#endif
    VkMemoryRequirements req;
    vkGetImageMemoryRequirements(g->device, g->current->image, &req);
    CHECK(allocate(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &g->current->texture));
    CHECK(vkBindImageMemory(g->device, g->current->image, g->current->texture, 0));
#ifdef __APPLE__
    if (image.pNext == &metal)
        return export_surface(g->device, g->current->image, &g->current->metal);
#endif
    return VK_SUCCESS;
}

int black_gpu_target11(Gpu *g, uint32_t width, uint32_t height, uint32_t format) {
    return create_target(g, width, height, format, 0);
}

// The ledger names who asked for it.
// The first coherent type may be write-combined. Prefer a cached mapping
// for CPU reads, including repeated scans of the same snapshot. Keep the
// ordinary upload policy and fall back if the cached heap is exhausted.
static int host_memory_for(Gpu *g, VkMemoryRequirements req, VkDeviceMemory *out, int read, const char *who) {
    VkMemoryPropertyFlags flags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = req.size};
    if (read && !memory_type_for(g, req, flags | VK_MEMORY_PROPERTY_HOST_CACHED_BIT, &info.memoryTypeIndex, NULL)) {
        int rc = allocate_memory_for(g, &info, out, who);
        if (rc != VK_ERROR_OUT_OF_DEVICE_MEMORY)
            return rc;
        req.memoryTypeBits &= ~(1u << info.memoryTypeIndex);
        if (memory_type_for(g, req, flags, &info.memoryTypeIndex, NULL))
            return rc;
        return allocate_memory_for(g, &info, out, who);
    }
    return allocate_on_heap_for(g, req, flags, out, NULL, who);
}

#define host_buffer(g, b, size, usage) host_buffer_for(g, b, size, usage, 0, __func__)
#define read_buffer(g, b, size, usage) host_buffer_for(g, b, size, usage, 1, __func__)
static int host_buffer_for(Gpu *g, HostBuffer *b, size_t size, VkBufferUsageFlags usage, int read, const char *who) {
    if (b->buffer || !size || size > (64u << 20))
        return VK_ERROR_INITIALIZATION_FAILED;
    b->size = size;
    VkBufferCreateInfo buffer = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = usage};
    CHECK(vkCreateBuffer(g->device, &buffer, NULL, &b->buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(g->device, b->buffer, &req);
    CHECK(host_memory_for(g, req, &b->memory, read, who));
    CHECK(vkBindBufferMemory(g->device, b->buffer, b->memory, 0));
    return vkMapMemory(g->device, b->memory, 0, VK_WHOLE_SIZE, 0, &b->mapped);
}

int black_gpu_staging_bytes(Gpu *g, size_t size) {
    return read_buffer(g, &g->readback, size, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
}

int black_gpu_staging(Gpu *g) {
    return black_gpu_staging_bytes(g, g->extent.width * g->extent.height * 4);
}

static const VkImageSubresourceRange rgba = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
#ifdef BLACK_DISPLAY
static int acquire_slot(Gpu *g);
#endif

static inline uint64_t recording_start12(const Gpu *g) {
    const GpuTime *time = g->stats.time;
    return time && time->active ? time->batches[time->active - 1].begin : 0;
}

// Called under the same exclusive device ownership as recording. A queue
// turn can start on another thread, long after the call that opened a batch.
int black_gpu_recording12(const Gpu *g, uint64_t turn[3]) {
    if (!g || !g->recording)
        return 0;
    turn[0] = g->batch;
    turn[1] = g->frames + 1;
    turn[2] = recording_start12(g);
    return 1;
}

static int begin(Gpu *g) {
    if (g->pending)
        return VK_NOT_READY;
    if (!g->recording) {
        const int trace = black_delivery_enabled();
        const uint64_t attempt = trace ? gpu_clock_ns() : 0;
#ifdef __APPLE__
        CHECK(acquire_surface(&g->current->metal));
#elif defined(BLACK_DISPLAY)
        // Keep release waits at the start of recording, before the final filter.
        if (g->upscale && g->current->frame)
            CHECK(acquire_slot(g));
#endif
        CHECK(renew_commands12(g));
        if (g->splits11.used)
            CHECK(vkResetCommandPool(g->device, g->splits11.pool, 0));
        g->splits11.used = g->splits11.submitted = g->splits11.seeded = 0;
        VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                          .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
        CHECK(vkBeginCommandBuffer(g->cmd, &begin));
        if (g->stats.time)
            gpu_batch_begin(g->stats.time, g->cmd);
        if (g->held12) {
            // Replace the host fence dependency for cross-frame image and buffer reuse.
            VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT,
                .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
            vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                                 VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &barrier, 0, NULL, 0, NULL);
        }
        ++g->batch;
        if (trace)
            black_delivery_open(g->batch, g->frames + 1, attempt, recording_start12(g));
        atomic_store_explicit(&g->warm_batch12, g->batch, memory_order_relaxed);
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
        return VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    return layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL
               ? VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT
               : VK_PIPELINE_STAGE_TRANSFER_BIT;
}

static VkImageMemoryBarrier image_transition(Target *target, VkImageLayout layout) {
    VkImageSubresourceRange range = rgba;
    if (target->levels > 1)
        range.levelCount = target->levels;
    if (target->attachment_layers)
        range.layerCount = target->attachment_layers;
    range.baseMipLevel = target->mip;
    range.baseArrayLayer = target->volume ? 0 : target->slice;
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

static void finish_slices12(Gpu *g);
static int open_window12(Gpu *g, Target *t);
static void close_windows12(Gpu *g);
static void share_window12(Gpu *g, const Target *t);
static void finish_msaa(Gpu *g);
static void flush_tiles(Gpu *g);
static void end_tiles12(Gpu *g);
static void flush_tile_target(Gpu *g, Target *target);
static int open_pass11(Gpu *g);
static int close_pass11(Gpu *g);
static VkResult finish_record11(Gpu *g);
static void clear_attachment(Gpu *g, const VkClearAttachment *clear, const VkClearRect *rect);
static void write_stamp11(Gpu *g, VkQueryPool pool, uint32_t index);

#define end_draw(g) end_draw_from(g, __func__)
#define leave_draw11(g) leave_draw_from11(g, __func__)
static void end_draw_from(Gpu *g, const char *caller);
static void flush_colors11(Gpu *g);
static void leave_draw_from11(Gpu *g, const char *caller);
static void end_untiled12(Gpu *g);
static void close_tuner12(Gpu *g);

// A pass that stores no depth cannot take a write. The promise may be wrong,
// the image may not: finish that pass and let the next one store.
static void write_depth(Gpu *g) {
    if (g->rendering && g->tiles.depth_kept) {
        if (g->tiles.idle & DEPTH_TOUCHED12)
            break_promise12(&g->tiles, DEPTH_TOUCHED12);
        end_draw(g);
    }
}

// Shaders of the pass that just ended read what the next commands may write.
static void settle_reads12(Gpu *g) {
    if (!g->wait_reads12)
        return;
    g->wait_reads12 = 0;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                         0, 0, NULL, 0, NULL, 0, NULL);
}

// Material uploads, copies and descriptors share shader-read layout between operations.
static void settle_targets11(Gpu *g) {
    if (!g->rendering11[0])
        return;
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

static void end_pass(Gpu *g, const char *caller) {
    // Its clears count even when nothing was drawn.
    int rc = open_pass11(g);
    if (rc)
        g->tiles.error = rc;
    GpuTime *t = g->stats.time;
    if (!rc && t && t->count && g->stats.frame.passes <= GPU_PASSES)
        t->passes[t->count - 1].ended_by = caller;
    if (g->rendering == 3) {
        finish_msaa(g);
        settle_reads12(g);
        return;
    }
    // A pass that failed to open never began, so nothing may end it.
    if (!rc && !close_pass11(g)) {
        if (g->rendering == 2) {
            end_untiled12(g);
            end_rendering12(g->tiles.end, g->cmd);
            close_tuner12(g);
        } else {
            vkCmdEndRenderPass(g->cmd);
        }
        gpu_pass_end(&g->stats, g->cmd);
    }
    g->rendering = 0;
    g->tiles.depth_kept = 0;
    g->tiles.idle = 0;
    if (g->open_windows12)
        close_windows12(g);
    if (g->slice_copies)
        finish_slices12(g);
    settle_targets11(g);
    settle_reads12(g);
}

static void end_draw_from(Gpu *g, const char *caller) {
    if (g->rendering)
        end_pass(g, caller);
    if (g->late_count11 && !g->opening11)
        flush_colors11(g);
}

#ifdef BLACK_DISPLAY
static int acquire_frame(Gpu *g);

static int acquire_slot(Gpu *g) {
    // Only reuse needs the compositor's release fence. Present itself just queues.
    if (g->local_gpu)
        CHECK(acquire_frame(g));
    if (!g->sync_fd && g->current->release_fd >= 0) {
        CHECK(sync_file_status(g->current->release_fd, 1));
        close(g->current->release_fd);
        g->current->release_fd = -1;
    }
    return VK_SUCCESS;
}
#endif

// Something else binds sets, or runs a secondary command buffer.
static void forget_sets12(Gpu *g) {
    g->bound12[0].cmd = g->bound12[1].cmd = VK_NULL_HANDLE;
}

// Notes that an image of a heap has another layout than the one that shaders expect.
// The next bind of a heap looks at it again.
static unsigned resident_tier12(const Surface12 *s);
static void move_image12(Gpu *g, Surface12 *s) {
    if (!s || !s->resident)
        return;
    ++g->resident_images12[resident_tier12(s)].epoch;
    if (s->moved)
        return;
    g->moved_images12[g->moved_count12++] = s;
    s->moved = g->moved_count12;
}

static int touch_exchange12(Gpu *g, const Target *target, VkImageLayout layout);
static int own_image12(Gpu *g, Surface12 *s);
static int retire_exchange12(Gpu *g);
static int prepare_image_range(Gpu *g, Target *target, VkImageLayout layout, int disjoint,
                               uint32_t layer, uint32_t mip) {
#ifdef BLACK_DISPLAY
    if (!g->presenter && g->current->frame && g->current->layout == VK_IMAGE_LAYOUT_GENERAL)
        return VK_ERROR_INITIALIZATION_FAILED;
#endif
    CHECK(touch_exchange12(g, target, layout));
    CHECK(begin(g));
    if (g->tiles.pending)
        flush_tile_target(g, target);
    if (target->whole) {
        end_draw(g);
        CHECK(open_window12(g, target));
    }
    if (disjoint && target->layout == layout &&
        (layout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL || layout == VK_IMAGE_LAYOUT_GENERAL))
        return VK_SUCCESS;
    end_draw(g);
    if (disjoint && target->layout == layout)
        return VK_SUCCESS;
    VkImageMemoryBarrier barrier = image_transition(target, layout);
    barrier.subresourceRange.baseArrayLayer += layer;
    barrier.subresourceRange.baseMipLevel += mip;
    VkPipelineStageFlags src_stage = image_stage(g, target->layout), dst_stage = image_stage(g, layout);
    // An Adreno 840 may write what shaders stored after a pass has drawn over
    // it, unless the barrier also waits to read it. Small levels lose blocks.
    if (target->layout == VK_IMAGE_LAYOUT_GENERAL && layout == VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL) {
        barrier.dstAccessMask |= VK_ACCESS_SHADER_READ_BIT;
        dst_stage |= VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT;
    }
#ifdef BLACK_DISPLAY
    // Storage writes also use GENERAL. A capture after compute still owns
    // the image locally until black_gpu_export releases it.
    if (target->foreign) {
        if (!g->upscale)
            CHECK(acquire_slot(g));
        src_stage = VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT;
        barrier.srcAccessMask = 0;
        barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT;
        barrier.dstQueueFamilyIndex = g->family;
        target->foreign = 0;
    }
#endif
    vkCmdPipelineBarrier(g->cmd, src_stage, dst_stage, 0, 0,
                         NULL, 0, NULL, 1, &barrier);
    target->layout = layout;
    move_image12(g, target->named);
    if (target->volume)
        share_window12(g, target);
    ++g->resident_images12[0].epoch;
    if (layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL || layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL)
        ++g->resident_images12[1].epoch;
    else if (layout == VK_IMAGE_LAYOUT_GENERAL)
        g->tracked_writes12 = 1;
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

// The image of the window has zeros until something draws on it.
static int define_window(Gpu *g) {
    if (g->current->layout != VK_IMAGE_LAYOUT_UNDEFINED)
        return VK_SUCCESS;
    const VkClearColorValue zero = {0};
    CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    vkCmdClearColorImage(g->cmd, g->current->image, g->current->layout, &zero, 1, &rgba);
    return VK_SUCCESS;
}

// A pass or a clear leaves its first level defined, so no read has to zero it.
// Says whether nothing had written that level.
static int define_level12(Surface12 *s) {
    if (s->type == VK_IMAGE_TYPE_3D || !(s->missing_mips & 1))
        return 0;
    s->missing_mips &= ~1u;
    return 1;
}

// The draw that is being bound may read the image, or write it from a shader.
static void mark_read12(const Gpu *g, Surface12 *s) {
    s->batch = g->batch;
    s->reader = g->draw12;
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
        g->target_mip11 = 0;
        g->colors11.count = 0;
        g->format11 = VK_FORMAT_UNDEFINED;
    }
}

static int stencil_format(VkFormat format) {
    return format == VK_FORMAT_D32_SFLOAT_S8_UINT || format == VK_FORMAT_D24_UNORM_S8_UINT;
}

static const VkImageSubresourceRange depth_range12 = {VK_IMAGE_ASPECT_DEPTH_BIT, 0, 1, 0, 1};
static int depth_format12(VkFormat format) {
    return format == VK_FORMAT_D32_SFLOAT || format == VK_FORMAT_D16_UNORM || stencil_format(format);
}

static int depth_image12(const Surface12 *s) {
    return depth_format12(s->format);
}

static VkImageSubresourceRange dsv_range12(const Surface12 *s) {
    VkImageSubresourceRange range = depth_range12;
    if (s->target.attachment_layers)
        range.layerCount = s->target.attachment_layers;
    range.baseArrayLayer = s->target.slice;
    range.baseMipLevel = s->target.mip;
    if (stencil_format(s->format))
        range.aspectMask |= VK_IMAGE_ASPECT_STENCIL_BIT;
    return range;
}

int black_surface_clear_depth12(Gpu *g, Surface12 *s, float depth);
#include "depth.h"
#include "material.h"
#include "ones.h"
#include "attachment11.h"
#include "depth11.h"
#include "geometry.h"
#include "draw.h"
#include "compute11.h"

static void clear_rendering(Gpu *g, VkClearValue value) {
    if (join_color11(g, 0, value))
        return;
    VkClearAttachment attachment = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT, .clearValue = value};
    VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
    clear_attachment(g, &attachment, &rect);
}

static int clear_target(Gpu *g, Surface12 *surface, const float *color) {
    // The open pass does not store an image that none of its draws touches.
    if (g->rendering && g->tiles.idle & 1 && g->draw_surface == surface) {
        break_promise12(&g->tiles, 1);
        end_draw(g);
    }
    // A pass of Direct3D 12 can lack the image of the display, or cover only a part of it.
    if (g->rendering && !surface && !g->draw_surface && g->draw->spirv12 &&
        (!g->draw->targets.layout.formats[0] || g->draw->area.extent.width != g->extent.width ||
         g->draw->area.extent.height != g->extent.height))
        end_draw(g);
    if (!surface && !g->format11 && g->depth_id11 == UINT32_MAX && !g->rendering && g->current->image)
        return queue_color(g, NULL, color);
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
        color_index(format) != COLOR_FORMATS &&
        g->draw->clear[pass_index(g, format)])
        return begin_draw(g, &value);
    CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    clear_color(g, target, surface, &value.color);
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

static int clear_target_ready11(Gpu *g, uint32_t id, uint32_t format, uint32_t mip, const float *color) {
    if (g->colors11.count && id != UINT32_MAX) {
        int rc = clear_mrt11(g, id, format, mip, color);
        if (rc != VK_NOT_READY) return rc;
    }
    Colors11 colors = g->colors11;
    Colors12 colors12 = g->colors12;
    uint32_t previous = g->target_id11, previous_mip = g->target_mip11;
    uint32_t depth = g->depth_id11;
    VkFormat view = g->format11;
    Surface12 *surface = g->draw_surface, *depth12 = g->draw_depth12;
    CHECK(black_gpu_set_target11(g, id, format, mip));
    int temporary = colors.count || previous != id || previous_mip != mip || view != g->format11 || surface || depth12;
    if (!temporary && !g->rendering && depth != UINT32_MAX) {
        // A standalone DSV may be bound while a different-sized color view is cleared.
        const Resource *dsv = &g->material->objects[depth];
        const Resource *rtv = id == UINT32_MAX ? NULL : &g->material->objects[id];
        temporary = dsv->width != (rtv ? mip_size(rtv->width, mip) : g->extent.width) ||
                    dsv->height != (rtv ? mip_size(rtv->height, mip) : g->extent.height);
    }
    if (temporary)
        g->depth_id11 = UINT32_MAX;
    int rc = clear_selected11(g, color);
    if (temporary) {
        leave_draw11(g);
        if (!rc && g->tiles.late_clears11 && id != UINT32_MAX) {
            Resource *r = &g->material->objects[id];
            if (r->levels == 1 && g->format11 == r->format) {
                memcpy(r->attachment->clear_color11.float32, color, sizeof(VkClearColorValue));
                remember_clear11(g, r);
            }
        }
        g->colors11 = colors;
        g->colors12 = colors12;
        g->target_id11 = previous;
        g->target_mip11 = previous_mip;
        g->depth_id11 = depth;
        g->format11 = view;
        g->draw_surface = surface;
        g->draw_depth12 = depth12;
    }
    return rc;
}

int black_gpu_clear_target11(Gpu *g, uint32_t id, uint32_t format, uint32_t mip, const float *color) {
    if (!g || !color || format == UINT32_MAX || (id == UINT32_MAX && !g->current->image))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->tiles.late_clears11 && g->material && id < g->material->count) {
        Resource *r = &g->material->objects[id];
        if (!mip && r->pending_image11 && r->attachment && !r->memory && r->levels == 1) {
            VkFormat vk;
            CHECK(attachment_format11(g, id, format, &vk));
            if (vk == r->format) {
                // The GPU has never seen this image. Retain the actual
                // clear value, including floats outside the UNORM range.
                touch11(r);
                memcpy(r->attachment->clear_color11.float32, color, sizeof(VkClearColorValue));
                remember_clear11(g, r);
                ++g->material->deferred_clears11;
                return VK_SUCCESS;
            }
        }
    }
    if (g->material && id < g->material->count && g->material->objects[id].packed11) {
        VkFormat vk;
        CHECK(attachment_format11(g, id, format, &vk));
        if (mip >= g->material->objects[id].levels)
            return VK_ERROR_INITIALIZATION_FAILED;
        Restore11 t;
        int rc = begin_restore11(g, id, &t, mip, 1);
        if (!rc)
            rc = clear_target_ready11(g, id, format, mip, color);
        return finish_restore11(g, id, &t, rc);
    }
    return clear_target_ready11(g, id, format, mip, color);
}

int black_gpu_clear(Gpu *g, const float *color) {
    if (g->format11 || (g->depth_id11 != UINT32_MAX && !g->rendering))
        return black_gpu_clear_target11(g, UINT32_MAX, 0, 0, color);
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
#include "mapped11.h"
#include "indirect12.h"
#include "query12.h"
static void free_id12(struct Material *m, uint32_t id);
static void clear_exchange12(Gpu *g, Surface12 *s);
static void leave_exchange12(Gpu *g);
#include "surfaces12.h"
#include "resolve12.h"
#include "gsr212.h"
#include "regions12.h"
#include "bind12.h"
#include "null12.h"
#include "lab12.h"
#include "compute12.h"
#include "pipeline12.h"
#include "capture12.h"
#include "descriptors12.h"

int black_gpu_copy_placed(Gpu *g, uint64_t offset, uint32_t pitch) {
    if (g->tiles.pending)
        flush_tile_target(g, g->current);
    if (!g->current->image || g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED || g->copied)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkBufferImageCopy copy;
    CHECK(placed(&g->readback, offset, pitch, g->extent, (TexelBlock){4, 1}, &copy));
    CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
    ++g->stats.frame.full_copies;
    vkCmdCopyImageToBuffer(g->cmd, g->current->image, g->current->layout, g->readback.buffer, 1, &copy);
    g->offset = offset;
    g->pitch = pitch;
    g->copied = 1;
    return VK_SUCCESS;
}

int black_gpu_copy(Gpu *g) { return black_gpu_copy_placed(g, 0, g->extent.width * 4); }

#include "upscale.h"

int black_gpu_target(Gpu *g, uint32_t width, uint32_t height);
#include "exchange12.h"
#include "fill12.h"

int black_gpu_target(Gpu *g, uint32_t width, uint32_t height) {
    return upscale_target(g, width, height);
}

enum { EXPORT_FRAME = 2 };
int black_gpu_submit12(Gpu *g, int target) {
#ifndef BLACK_DISPLAY
    (void)target;
#endif
    if (!g->recording || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    end_draw(g);
    if (capture_dir12())
        CHECK(capture_images12(g, "last"));
    end_tiles12(g);
    CHECK(g->tiles.error);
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
    gpu_batch_end(g->stats.time, g->cmd);
    CHECK(vkEndCommandBuffer(g->cmd));
    // The command buffer has ended even when a recorded pass failed.
    g->recording = 0;
    CHECK(finish_record11(g));
    VkFence ready = g->ready;
    int release = -1;
    VkCommandBuffer buffers[3 * SPLITS11 + 1];
    uint32_t count = 0;
    Splits11 *splits = &g->splits11;
    for (; splits->submitted < splits->used; ++splits->submitted) {
        buffers[count++] = splits->before[splits->submitted];
        if (splits->seeded & UINT32_C(1) << splits->submitted)
            buffers[count++] = splits->seeds[splits->submitted];
        buffers[count++] = splits->passes[splits->submitted];
    }
    buffers[count++] = g->cmd;
    // The buffer that began the batch stays the main one of its pool.
    g->cmd = buffers[0];
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = count, .pCommandBuffers = buffers};
#ifdef BLACK_DISPLAY
    // A mid-frame flush only touches the private logical backbuffer when scaling.
    if (target && (!g->upscale || target == EXPORT_FRAME) && g->sync_fd && g->current->release_fd >= 0) {
        CHECK(import_release(g->import_fd, g->device, &g->imported, &g->current->release_fd,
                             &submit, g->stats.time ? &release : NULL, &g->warned_import));
    }
    if (target == EXPORT_FRAME && g->exported) {
        submit.signalSemaphoreCount = 1;
        submit.pSignalSemaphores = &g->exported;
    }
    // Keep exported payloads separate from ordinary submissions (uploads,
    // readbacks and Flush). Reuse only after the display slot returns.
    if (target == EXPORT_FRAME && g->get_fence_fd) {
        VkFence *f = &g->current->present_fence;
        if (!*f) {
            VkExportFenceCreateInfo sync = {.sType = VK_STRUCTURE_TYPE_EXPORT_FENCE_CREATE_INFO,
                                             .handleTypes = VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT};
            VkFenceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, .pNext = &sync};
            CHECK(vkCreateFence(g->device, &info, NULL, f));
        } else {
            await_fence12(g->driver12, *f);
            CHECK(vkResetFences(g->device, 1, f));
        }
        ready = *f;
    }
#endif
    SubmitTime12 *timing = gpu_batch_submit(g->stats.time, release);
    if (black_delivery_enabled()) {
        const GpuTime *time = g->stats.time;
        black_delivery_submit(g->batch, g->frames + 1,
                              timing ? time->batches[time->active - 1].submit : 0);
    }
#ifdef BLACK_DISPLAY
    if (release >= 0)
        close(release);
#endif
    CHECK(submit_timed_queue12(g->driver12, g->queue, &submit, ready, timing));
    g->pending = 1;
    if (g->pipeline_stats12)
        report_compiler12(g, ++g->cache_submit12);
    if (!(g->batch % (g->idle_batches12 / 4 + 1)))
        drop_idle12(g, g->live_pipelines12);
    ++g->stats.frame.submits;
    return VK_SUCCESS;
}

int black_gpu_submit(Gpu *g) { return black_gpu_submit12(g, 1); }

// A group of lists may have left everything it recorded in an earlier batch.
int black_gpu_open12(Gpu *g) { return begin(g); }

int black_gpu_device_status(Gpu *g) {
#ifdef BLACK_DISPLAY
    if (g->completion_fd != NO_EXPORT)
        return sync_file_status(g->completion_fd, 0);
#endif
    return fence_status12(g->driver12, g->device, g->ready);
}

uint64_t black_gpu_take_wait_ns(Gpu *g) {
    if (!g->stats.time)
        report_gpu(&g->stats);
    uint64_t elapsed = g->wait_ns;
    g->wait_ns = 0;
    return elapsed;
}

static uint64_t fence_clock(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * UINT64_C(1000000000) + ts.tv_nsec;
}

// A local D3D11 Flush may be followed by more rendering or directly by
// Present. Reserve the original fence for the final submission in both cases.
static void swap_flush_fence11(Gpu *g) {
    VkFence f = g->ready;
    g->ready = g->flush_fence11;
    g->flush_fence11 = f;
}

static int submission_status(Gpu *g, int wait) {
#ifdef BLACK_DISPLAY
    if (g->deferred)
        return finish_publish(g->publisher, wait);
    if (g->completion_fd != NO_EXPORT)
        return sync_file_status(g->completion_fd, wait);
#endif
    return wait ? wait_fence12(g->driver12, g->device, g->ready, 5000000000ULL)
                : fence_status12(g->driver12, g->device, g->ready);
}

#include "defer12.h"

int black_gpu_complete(Gpu *g, int wait) {
    while (g->held12)
        CHECK(black_gpu_prior12(g, wait));
    if (!g->pending)
        return VK_SUCCESS;
    uint64_t start = wait ? fence_clock() : 0;
    CHECK(submission_status(g, wait));
    if (wait)
        g->wait_ns += fence_clock() - start;
#ifdef __APPLE__
    if (g->publish) {
        MetalSlot *slot = g->publish;
        g->publish = NULL;
        CHECK(send_surface(g->display_port, slot));
    }
#endif
    if (g->queries)
        CHECK(collect_queries(g));
#ifdef BLACK_DISPLAY
    g->deferred = 0;
    if (g->completion_fd != NO_EXPORT) {
        if (g->completion_fd >= 0)
            close(g->completion_fd);
        g->completion_fd = NO_EXPORT; // SYNC_FD export already reset the fence.
    } else
#endif
        CHECK(vkResetFences(g->device, 1, &g->ready));
    if (g->flush11 != NO_FLUSH) {
        if (g->flush11 == FLUSH_PENDING)
            swap_flush_fence11(g);
        else
            CHECK(vkResetFences(g->device, 1, &g->flush_fence11));
        g->flush11 = NO_FLUSH;
    }
    g->pending = 0;
    if (g->stats.time)
        gpu_time_complete(g->stats.time);
    if (g->material && g->material->retired_count)
        collect_material(g);
    if (g->draw && g->draw->retired)
        discard_variants(g, &g->draw->retired);
    if (g->compute11 && g->compute11->retired)
        discard_compute11(g, &g->compute11->retired);
    if (g->retired_heaps12)
        collect_heaps12(g, 0);
    if (g->retired_surfaces12)
        collect_surfaces12(g, 0);
    if (g->retired_queries12)
        collect_queries12(g);
    g->readable |= g->copied;
    g->copied = 0;
    return VK_SUCCESS;
}

// Submits what is recorded. Present may still append to the same batch.
static int flush_batch11(Gpu *g) {
    if (g->target_count > 1 && overlaps11(g)) {
        if (!g->flush_fence11) {
            VkFenceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
            CHECK(vkCreateFence(g->device, &info, NULL, &g->flush_fence11));
        }
        swap_flush_fence11(g);
        g->flush11 = FLUSH_PENDING;
    }
    return black_gpu_submit(g);
}

#include "query11.h"
#include "trial11.h"

int black_gpu_readback(Gpu *g, void *out, size_t length) {
    if (!g->readable || g->pending || g->copied || length != g->readback.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    copy_rows(out, g->readback.mapped, g->offset, g->pitch, g->extent, (TexelBlock){4, 1});
    return VK_SUCCESS;
}

int black_gpu_pending11(const Gpu *g) { return g->pending; }

int black_gpu_flush11(Gpu *g, int *pending) {
    if (g->recording)
        CHECK(flush_batch11(g));
    *pending = g->pending;
    return VK_SUCCESS;
}

int black_gpu_resume11(Gpu *g, int present) {
    if (!present && g->pending && g->flush11 == FLUSH_PENDING) {
        // An event from before Flush must be pollable independently of
        // subsequent draws. Keep its batch and query pages with its fence.
        CHECK(defer_batch11(g, 1));
        if (!g->pending)
            return VK_SUCCESS;
    }
    if (present && g->pending && g->flush11 == FLUSH_PENDING) {
        // Append capture, scaling and release on the same queue. Keep this
        // batch's pool, queries and resources alive until the final fence.
        if (!g->spare_cmd11)
            CHECK(batch_buffer12(g, VK_COMMAND_BUFFER_LEVEL_PRIMARY, &g->spare_cmd11));
        VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                         .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
        CHECK(vkBeginCommandBuffer(g->spare_cmd11, &info));
        VkCommandBuffer flushed = g->cmd;
        g->cmd = g->spare_cmd11;
        g->spare_cmd11 = flushed;
        swap_flush_fence11(g);
        g->flush11 = FLUSH_PRESENT;
        if (g->stats.time)
            gpu_batch_begin(g->stats.time, g->cmd);
        g->pending = 0;
        g->recording = 1;
        return VK_SUCCESS;
    }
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

// Let recording overlap the export when it can feed an idle GPU. If even
// the previous frame is still in flight, keep the usual back pressure instead.
static int can_forward12(const Gpu *g) {
    if (!g->driver12 || !g->local_gpu || !g->sync_fd || trial_off12(TRIAL_FORWARD12 | TRIAL_DRIVER12))
        return 0;
    if (g->last_frame12 && !trial_off12(TRIAL_LIMIT12)) {
        for (unsigned i = g->held12; i--;)
            if (g->held_batch12[i] == g->last_frame12)
                return prior_status12(g, i) == VK_SUCCESS;
    }
    return 1;
}

static int export_frame(Gpu *g, AHardwareBuffer **buffer, int *fence, int forward) {
    if (!g || !g->current->frame)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!g->local_gpu)
        CHECK(black_gpu_complete(g, 1));
    if (g->sync_fd && !g->exported)
        CHECK(export_semaphore(g));
    CHECK(begin(g));
    end_draw(g);
    flush_tile_target(g, g->current);
    CHECK(g->tiles.error);
    // A frame in which nothing was drawn on the window shows what its image held.
    CHECK(define_window(g));
    if (g->current->layout == VK_IMAGE_LAYOUT_GENERAL)
        CHECK(prepare(g, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    Target *output = g->current;
    if (g->upscale) {
        CHECK(record_upscale(g));
        output = &g->upscale->output[g->current - g->targets];
    }
    VkImageMemoryBarrier release = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                                    .srcAccessMask = image_access(output->layout),
                                    .oldLayout = output->layout,
                                    .newLayout = VK_IMAGE_LAYOUT_GENERAL,
                                    .srcQueueFamilyIndex = g->family,
                                    .dstQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT,
                                    .image = output->image,
                                    .subresourceRange = rgba};
    vkCmdPipelineBarrier(g->cmd, image_stage(g, output->layout),
                         VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, 0, 0, NULL, 0, NULL, 1, &release);
    output->layout = VK_IMAGE_LAYOUT_GENERAL;
    output->foreign = 1;
    CHECK(black_gpu_submit12(g, EXPORT_FRAME));
    int handoff = forward && can_forward12(g);
    if (forward)
        g->last_frame12 = g->batch;
    if (handoff) {
        forward_export12(g->driver12, &g->forward12, g->export_fd, g->device, g->exported, g->ready);
        *fence = -1;
        *buffer = g->current->frame;
        return driver_error12(g->driver12);
    }
    g->forward12.queued = 0;
    // Only what the driver has is there to export.
    settle_driver12(g->driver12, DRAIN_EXPORT12);
    discard_export12(&g->forward12);
    CHECK(driver_error12(g->driver12));
    if (!g->sync_fd) {
        *fence = -1;
        if (g->get_fence_fd)
            CHECK(export_ready(g->get_fence_fd, g->device, g->current->present_fence,
                               &g->completion_fd, fence));
        else if (!g->local_gpu)
            CHECK(black_gpu_complete(g, 1)); // Standalone APK has no publication worker.
        *buffer = g->current->frame;
        return VK_SUCCESS;
    }
    VkSemaphoreGetFdInfoKHR info = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR,
                                    .semaphore = g->exported,
                                    .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT};
    CHECK(g->export_fd(g->device, &info, fence));
    *buffer = g->current->frame;
    return VK_SUCCESS;
}

int black_gpu_export(Gpu *g, AHardwareBuffer **buffer, int *fence) {
    return export_frame(g, buffer, fence, 0);
}

void black_gpu_present_policy(Gpu *g, uint32_t sync_interval, uint32_t flags) {
    g->sync_interval = sync_interval;
    g->present_flags = flags;
}
#endif

// Offscreen D3D12 can expose a logical BGRA swap chain backed by an RGBA image.
const uint8_t *black_gpu_frame12(Gpu *g, uint32_t w, uint32_t h, int *bgra) {
    VkExtent3D extent = output_extent(g);
    if (!g->readable || g->pending || g->copied || g->offset || g->pitch != (size_t)w * 4 ||
        w != extent.width || h != extent.height || g->readback.size != (size_t)w * h * 4 ||
        (g->target_format != VK_FORMAT_R8G8B8A8_UNORM && g->target_format != VK_FORMAT_B8G8R8A8_UNORM))
        return NULL;
    *bgra = g->target_format == VK_FORMAT_B8G8R8A8_UNORM;
    return g->readback.mapped;
}

// Lets go of the images of a chain and of all that was made from them, so that
// its slots can take others of another size.
static int drop_targets(Gpu *g) {
    if (g->recording)
        CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    // A surface of the game may hold the pixels of the last frame.
    CHECK(retire_exchange12(g));
    if (g->recording)
        CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    settle_driver12(g->driver12, DRAIN_IDLE12);
    CHECK(vkDeviceWaitIdle(g->device));
    ++g->draw_epoch;
    free_upscale(g);
    g->upscale = NULL;
    discard_depth_pairs(g, VK_NULL_HANDLE, VK_NULL_HANDLE);
    free_exchange12(g);
    memset(&g->exchange.spare, 0, sizeof(g->exchange.spare));
    for (uint32_t i = 0; i < g->target_count; ++i) {
        Target *t = &g->targets[i];
        vkDestroyFramebuffer(g->device, t->fb, NULL);
        vkDestroyFramebuffer(g->device, t->alternate_fb, NULL);
        vkDestroyImageView(g->device, t->view, NULL);
        vkDestroyImageView(g->device, t->alternate_view, NULL);
        free_target(g, t);
        memset(t, 0, sizeof(*t));
#ifdef BLACK_DISPLAY
        t->slot = (int)i;
        t->release_fd = -1;
#endif
    }
#ifdef BLACK_DISPLAY
    g->exchange.spare.slot = BLACK_FRAMES;
    g->exchange.spare.release_fd = -1;
#endif
    free_host_buffer(g, &g->readback);
    g->readback = (HostBuffer){0};
    g->copied = g->readable = 0;
    g->current = g->targets;
    return VK_SUCCESS;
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

static int offscreen_resize(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    CHECK(drop_targets(g));
    return offscreen_chain(g, width, height, count);
}

static int offscreen_submit(Gpu *g, int *fd) {
    *fd = -1;
    CHECK(define_window(g));
    if (g->upscale)
        CHECK(record_upscale(g));
    return black_gpu_submit(g);
}

static void advance_frame(Gpu *g, uint64_t submitted) {
    gpu_time_present(&g->stats, g->frames + 1, submitted);
    ++g->frames;
    if (g->frames >= IDLE_FRAMES11) {
        if ((g->frames & 3) == 2 && g->material)
            age_unused11(g);
        switch (g->frames & 15) {
        case 0: if (g->material) age_uploads11(g); break;
        case 4: if (g->geometry) age_geometry11(g); break;
        case 8: release_direct11(g, 1); break;
        case 12: if (g->material) age_cache11(g); break;
        }
    }
    meter_frame12(g);
    ledger_frame();
    if (!(g->frames & 255) && g->material && ledger_on())
        trace_images11(g);
    g->current = &g->targets[(g->current - g->targets + 1) % g->target_count];
}

static int offscreen_advance(Gpu *g, int fd, void *pad, int *connected) {
    (void)pad;
    if (g->current->layout == VK_IMAGE_LAYOUT_UNDEFINED || fd != -1)
        return VK_ERROR_INITIALIZATION_FAILED;
    *connected = 0;
#ifdef __APPLE__
    if (g->display_port) {
        if (g->pending)
            g->publish = &g->current->metal;
        else
            CHECK(send_surface(g->display_port, &g->current->metal));
    }
    if (g->lab_pad && pad) {
        // BlackPad with A pressed and the left stick tilted right.
        const int16_t state[6] = {0x1000, 16384};
        memcpy(pad, state, sizeof(state));
        *connected = 1;
    }
#endif
    advance_frame(g, 0);
    return VK_SUCCESS;
}

static int offscreen_wait(Gpu *g) { return black_gpu_complete(g, 1); }

static int offscreen_drain(Gpu *g, double *fps, int *queued) {
    *fps = 0;
    *queued = 0;
    return offscreen_wait(g);
}

static int offscreen_flip11(Gpu *g, void *pad, int *connected) {
    CHECK(define_window(g));
    if (g->upscale)
        CHECK(record_upscale(g));
    if (g->recording)
        CHECK(black_gpu_submit(g));
    CHECK(finish_frame11(g));
    return offscreen_advance(g, -1, pad, connected);
}

#ifdef BLACK_DISPLAY
#include "../android/swap.h"
#else
int black_local_input(BlackPad *pad) {
    (void)pad;
    return -1;
}

int black_local_vibrates(void) { return 0; }

int black_local_vibrate(uint32_t low, uint32_t high) {
    (void)low;
    (void)high;
    return -1;
}

int black_local_notice(const uint16_t *text, size_t units) {
    (void)text;
    (void)units;
    return -1;
}

int black_gpu_present_stats(Gpu *g, uint64_t *ns, uint32_t capacity, uint64_t *dropped) {
    (void)g;
    (void)ns;
    (void)capacity;
    (void)dropped;
    return -1;
}

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*flip)(Gpu *, void *, int *);
    int (*drain)(Gpu *, double *, int *);
    int (*resize)(Gpu *, uint32_t, uint32_t, uint32_t);
} offscreen_ops11 = {offscreen_chain, offscreen_flip11, offscreen_drain, offscreen_resize};

const void *const black_swap = &offscreen_ops11;

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*submit)(Gpu *, int *);
    int (*publish)(Gpu *, int, void *, int *);
    int (*wait)(Gpu *);
    int (*drain)(Gpu *, double *, int *);
    int (*resize)(Gpu *, uint32_t, uint32_t, uint32_t);
} offscreen_ops = {offscreen_chain, offscreen_submit, offscreen_advance,
                   offscreen_wait, offscreen_drain, offscreen_resize};

const void *const black_swap12 = &offscreen_ops;
#endif
