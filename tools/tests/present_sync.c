// Host-side Vulkan stubs. A pipe simulates a sync file that the test signals
// only after Present returns. No GPU, display server or Android device needed.
#include <assert.h>
#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

typedef struct {
    unsigned sent, slot, interval, flags;
} BlackPresenter;

static int black_present_submit_policy(BlackPresenter *p, unsigned slot, int fd,
                                       uint32_t interval, uint32_t flags) {
    assert(fd == -1);
    *p = (BlackPresenter){p->sent + 1, slot, interval, flags};
    return 0;
}

#include "../../android/present_sync.h"

static uint64_t fence_clock(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * UINT64_C(1000000000) + ts.tv_nsec;
}

static int signal_pipe[2];
static int exported;

void vkGetPhysicalDeviceExternalSemaphoreProperties(VkPhysicalDevice gpu,
        const VkPhysicalDeviceExternalSemaphoreInfo *info, VkExternalSemaphoreProperties *p) {
    assert(!gpu && info->handleType == VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT);
    p->externalSemaphoreFeatures = VK_EXTERNAL_SEMAPHORE_FEATURE_IMPORTABLE_BIT;
}

void vkGetPhysicalDeviceExternalFenceProperties(VkPhysicalDevice gpu,
        const VkPhysicalDeviceExternalFenceInfo *info, VkExternalFenceProperties *p) {
    assert(!gpu && info->handleType == VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT);
    p->externalFenceFeatures = VK_EXTERNAL_FENCE_FEATURE_EXPORTABLE_BIT;
}

static VkResult get_fd(VkDevice device, const VkFenceGetFdInfoKHR *info, int *fd) {
    assert(!device && info->handleType == VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT);
    *fd = exported;
    return VK_SUCCESS;
}

VkResult vkWaitForFences(VkDevice device, uint32_t n, const VkFence *fences,
                         VkBool32 all, uint64_t timeout) {
    assert(!device && n == 1 && !*fences && all && timeout);
    char result;
    assert(read(signal_pipe[0], &result, 1) == 1);
    return result == '1' ? VK_SUCCESS : VK_ERROR_DEVICE_LOST;
}

int main(void) {
    alarm(5);
    assert(!semaphore_sync_fd(NULL) && fence_sync_fd(NULL));
    assert(!pipe(signal_pipe));
    int completion = NO_EXPORT, acquire = NO_EXPORT;
    exported = signal_pipe[0];
    assert(!export_ready(get_fd, NULL, NULL, &completion, &acquire));
    assert(acquire >= 0 && acquire != completion && fcntl(acquire, F_GETFD) == FD_CLOEXEC);
    assert(!close(acquire) && sync_file_status(completion, 0) == VK_NOT_READY);
    assert(write(signal_pipe[1], "1", 1) == 1 && !sync_file_status(completion, 1));
    assert(!close(completion) && !close(signal_pipe[1]));
    exported = -1;
    assert(!export_ready(get_fd, NULL, NULL, &completion, &acquire));
    assert(completion == -1 && acquire == -1 && !sync_file_status(completion, 0));

    assert(!pipe(signal_pipe));
    BlackPresenter p = {0};
    PresentWorker *worker = start_publisher(&p, NULL, NULL);
    assert(worker);
    for (unsigned i = 0; i <= 4; ++i) {
        unsigned flags = i == 0 ? 0x200 : 0;
        assert(!defer_publish(worker, i % 3, i, flags));
        assert(finish_publish(worker, 0) == VK_NOT_READY && p.sent == i);
        assert(defer_publish(worker, 0, 0, 0) == VK_NOT_READY);
        assert(write(signal_pipe[1], "1", 1) == 1 && !finish_publish(worker, 1));
        assert(p.sent == i + 1 && p.slot == i % 3 && p.interval == i && p.flags == flags);
    }
    assert(!defer_publish(worker, 0, 1, 0));
    assert(write(signal_pipe[1], "0", 1) == 1);
    assert(finish_publish(worker, 1) == VK_ERROR_DEVICE_LOST && p.sent == 5);
    stop_publisher(worker);
    assert(!close(signal_pipe[0]) && !close(signal_pipe[1]));
}
