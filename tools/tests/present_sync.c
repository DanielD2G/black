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

static VkResult import_result;
static unsigned created;

VkResult vkCreateSemaphore(VkDevice device, const VkSemaphoreCreateInfo *info,
                           const VkAllocationCallbacks *allocator, VkSemaphore *out) {
    assert(!device && !allocator && info->sType == VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO);
    if (import_result == VK_ERROR_OUT_OF_HOST_MEMORY) {
        *out = (VkSemaphore)42; // Output is undefined on failure.
        return import_result;
    }
    ++created;
    *out = (VkSemaphore)1;
    return VK_SUCCESS;
}

static VkResult import_fd(VkDevice device, const VkImportSemaphoreFdInfoKHR *info) {
    assert(!device && info->semaphore == (VkSemaphore)1);
    assert(info->handleType == VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT &&
           info->flags == VK_SEMAPHORE_IMPORT_TEMPORARY_BIT && fcntl(info->fd, F_GETFD) >= 0);
    if (!import_result)
        assert(!close(info->fd)); // Vulkan consumes the descriptor only on success.
    return import_result;
}

static void *signal_release(void *unused) {
    (void)unused;
    struct timespec delay = {.tv_nsec = 10000000};
    nanosleep(&delay, NULL);
    assert(write(signal_pipe[1], "1", 1) == 1);
    return NULL;
}

static void check_import(void) {
    // A deferred slot can predate creation of the display chain.
    VkSemaphore semaphore = VK_NULL_HANDLE;
    int warned = 0;
    VkSubmitInfo empty = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO};
    int missing = -1;
    import_result = VK_ERROR_OUT_OF_HOST_MEMORY;
    assert(import_release(import_fd, NULL, &semaphore, &missing, &empty, NULL, &warned)
           == VK_ERROR_OUT_OF_HOST_MEMORY);
    assert(!semaphore && !created);
    for (unsigned i = 0; i < 5; ++i) {
        assert(!pipe(signal_pipe));
        int fd = signal_pipe[0], trace = -1;
        VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO};
        import_result = i == 0 ? VK_SUCCESS : i == 4 ? VK_ERROR_DEVICE_LOST : VK_ERROR_INVALID_EXTERNAL_HANDLE;
        pthread_t writer;
        if (i == 1)
            assert(!pthread_create(&writer, NULL, signal_release, NULL));
        else if (i == 3)
            assert(!close(signal_pipe[1])); // POLLHUP must not let rendering proceed.
        else
            assert(write(signal_pipe[1], "1", 1) == 1);
        int rc = import_release(import_fd, NULL, &semaphore, &fd, &submit, &trace, &warned);
        assert(created == 1);
        if (i == 1)
            assert(!pthread_join(writer, NULL));
        if (!i) {
            assert(!rc && !warned && submit.waitSemaphoreCount == 1 && submit.pWaitSemaphores == &semaphore);
            assert(*submit.pWaitDstStageMask == VK_PIPELINE_STAGE_ALL_COMMANDS_BIT);
            assert(trace >= 0 && !close(trace));
        } else {
            assert(rc == (i == 4 ? VK_ERROR_DEVICE_LOST : i == 3 ? VK_ERROR_INITIALIZATION_FAILED : VK_SUCCESS));
            assert(warned && trace == -1 && !submit.waitSemaphoreCount && !submit.pWaitSemaphores);
            if (i == 3 || i == 4) {
                assert(fd == signal_pipe[0] && !close(fd));
                fd = -1;
            }
        }
        assert(fd == -1 && fcntl(signal_pipe[0], F_GETFD) == -1 && errno == EBADF);
        if (i != 3)
            assert(!close(signal_pipe[1]));
    }
}

int main(void) {
    alarm(5);
    check_import();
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
