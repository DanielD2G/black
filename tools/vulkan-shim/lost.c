// Loses the device of the Vulkan of the Mac, to test what a program is told then. After
// LOST_AFTER submissions the driver takes no more work. tools/probe-suite.py uses it for
// the probes of LOST. For any other:
//   tools/mac-build --lost
//   BLACK_TEST_SWITCHES="DYLD_INSERT_LIBRARIES=target/lost.dylib LOST_AFTER=3" tools/mac-probes NAME
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <vulkan/vulkan.h>

static VkResult lost_vkQueueSubmit(VkQueue queue, uint32_t count, const VkSubmitInfo *work, VkFence fence) {
    static atomic_int sent;
    const char *after = getenv("LOST_AFTER");
    int n = atomic_fetch_add(&sent, 1);
    if (!after || n < atoi(after))
        return vkQueueSubmit(queue, count, work, fence);
    if (n == atoi(after))
        fputs("lost: the device is gone\n", stderr);
    return VK_ERROR_DEVICE_LOST;
}

__attribute__((used)) static const struct { const void *to, *from; } swap_vkQueueSubmit
    __attribute__((section("__DATA,__interpose"))) = {(const void *)lost_vkQueueSubmit, (const void *)vkQueueSubmit};
