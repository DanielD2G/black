// The ledger of native/ledger.h against a simple model of it, with a driver that
// tells the size of what it frees wrong, as Vulkan allows.
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define VKAPI_ATTR
#define VKAPI_CALL
typedef struct VkDeviceMemory_T *VkDeviceMemory;
typedef uint64_t VkDeviceSize;
enum { VK_OBJECT_TYPE_DESCRIPTOR_POOL = 22 };
enum { VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT, VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT,
       VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT, VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT,
       VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT };
typedef struct {
    int type, objectType;
    uint64_t memoryObjectId;
    VkDeviceSize size;
} VkDeviceMemoryReportCallbackDataEXT;
#include "../../native/ledger.h"

enum { IDS = 9000, STEPS = 400000 };
static struct { int64_t bytes; int kind, users; } model[IDS];

static uint32_t draw(void) {
    static uint64_t state = 88172645463325252;
    state ^= state << 13, state ^= state >> 7, state ^= state << 17;
    return (uint32_t)(state >> 20);
}

static int failed(const char *what, int step) {
    printf("%s at step %d\n", what, step);
    return 1;
}

static int objects(void) {
    int64_t held = 0, pooled = 0, kinds[LEDGER_KINDS] = {0};
    for (int step = 0; step < STEPS; ++step) {
        // Waves, so that the table grows, empties and has long runs to close.
        const int fills = step / 50000 % 2 == 0, i = (int)(draw() % IDS);
        const uint64_t id = (uint64_t)i << 12 | 7;
        VkDeviceMemoryReportCallbackDataEXT r = {.memoryObjectId = id, .size = draw(), .objectType = (int)(draw() % 40)};
        const int comes = draw() % 4 < (fills ? 3 : 1);
        if (comes) {
            r.type = model[i].users ? VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT : VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT;
            if (!model[i].users++) {
                model[i].bytes = (int64_t)r.size;
                model[i].kind = r.objectType < LEDGER_KINDS ? r.objectType : 0;
                held += model[i].bytes;
                kinds[model[i].kind] += model[i].bytes;
                if (model[i].kind == VK_OBJECT_TYPE_DESCRIPTOR_POOL)
                    pooled += model[i].bytes;
            }
        } else {
            r.type = model[i].users > 1 ? VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT : VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT;
            if (model[i].users && !--model[i].users) {
                held -= model[i].bytes;
                kinds[model[i].kind] -= model[i].bytes;
            }
        }
        const int64_t before = ledger_pooled();
        ledger_report(&r, NULL);
        if (comes && r.objectType == VK_OBJECT_TYPE_DESCRIPTOR_POOL) {
            ledger_pool(LEDGER_FIXED, before);
            if (atomic_load(&ledger.pooled[LEDGER_FIXED]) != pooled)
                return failed("pool", step);
        }
        if (atomic_load(&ledger.held) != held)
            return failed("held", step);
    }
    for (int k = 0; k < LEDGER_KINDS; ++k)
        if (atomic_load(&ledger.driver[k]) != kinds[k])
            return failed("kind", k);
    // One that failed takes nothing.
    ledger_report(&(VkDeviceMemoryReportCallbackDataEXT){.type = VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT, .size = 1 << 30}, NULL);
    return atomic_load(&ledger.held) == held ? 0 : failed("failure", 0);
}

static int lines(void) {
    // Only a frame notices what the driver takes for itself.
    ledger_add((VkDeviceMemory)8, 65 << 20, "first");
    for (int i = 0; i < 5; ++i) {
        ledger_report(&(VkDeviceMemoryReportCallbackDataEXT){.type = VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT,
            .memoryObjectId = (uint64_t)i + 1, .size = 32 << 20, .objectType = 19}, NULL);
        ledger_frame();
    }
    ledger_remove((VkDeviceMemory)8);
    return ledger.bytes || ledger.count ? failed("bytes", 0) : 0;
}

int main(int argc, char **argv) {
    (void)argv;
    setenv("BLACK_MEMORY_STATS", "1", 1);
    return argc > 1 ? lines() : objects();
}
