#pragma once
#include <fcntl.h>
#include <pthread.h>

// Only SYNC_FD can be passed to SurfaceControl. Some drivers advertise the
// extension for OPAQUE_FD alone.
static int semaphore_sync_fd(VkPhysicalDevice physical) {
    VkPhysicalDeviceExternalSemaphoreInfo info = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO,
        .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT};
    VkExternalSemaphoreProperties props = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_SEMAPHORE_PROPERTIES};
    vkGetPhysicalDeviceExternalSemaphoreProperties(physical, &info, &props);
    VkExternalSemaphoreFeatureFlags both = VK_EXTERNAL_SEMAPHORE_FEATURE_IMPORTABLE_BIT |
                                           VK_EXTERNAL_SEMAPHORE_FEATURE_EXPORTABLE_BIT;
    return (props.externalSemaphoreFeatures & both) == both;
}

static int fence_sync_fd(VkPhysicalDevice physical) {
    VkPhysicalDeviceExternalFenceInfo info = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_FENCE_INFO,
        .handleType = VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT};
    VkExternalFenceProperties props = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_FENCE_PROPERTIES};
    vkGetPhysicalDeviceExternalFenceProperties(physical, &info, &props);
    return (props.externalFenceFeatures & VK_EXTERNAL_FENCE_FEATURE_EXPORTABLE_BIT) != 0;
}

// A SYNC_FD export resets the VkFence. Keep the original sync file until
// resource retirement and lend a duplicate to the existing Present API.
enum { NO_EXPORT = -2 };
static int export_ready(PFN_vkGetFenceFdKHR get_fd, VkDevice device, VkFence ready,
                        int *completion, int *acquire) {
    VkFenceGetFdInfoKHR info = {.sType = VK_STRUCTURE_TYPE_FENCE_GET_FD_INFO_KHR,
                                .fence = ready,
                                .handleType = VK_EXTERNAL_FENCE_HANDLE_TYPE_SYNC_FD_BIT};
    int fd;
    VkResult rc = get_fd(device, &info, &fd);
    if (rc != VK_SUCCESS)
        return rc;
    *completion = fd;
    *acquire = fd < 0 ? -1 : fcntl(fd, F_DUPFD_CLOEXEC, 0);
    return fd >= 0 && *acquire < 0 ? VK_ERROR_TOO_MANY_OBJECTS : VK_SUCCESS;
}

static uint64_t fence_clock(void);

static int sync_file_status(int fd, int wait) {
    if (fd == -1)
        return VK_SUCCESS; // Already signaled at export.
    struct pollfd release = {.fd = fd, .events = POLLIN};
    uint64_t deadline = fence_clock() + UINT64_C(5000000000);
    for (;;) {
        uint64_t now = fence_clock();
        if (now >= deadline)
            return VK_TIMEOUT;
        int result = poll(&release, 1, wait ? (int)((deadline - now + 999999) / 1000000) : 0);
        if (result < 0 && errno == EINTR)
            continue;
        if (!result)
            return wait ? VK_TIMEOUT : VK_NOT_READY;
        return result > 0 && release.revents == POLLIN ? VK_SUCCESS : VK_ERROR_INITIALIZATION_FAILED;
    }
}

// Without a native fence the packet must stay private until rendering is
// complete. One command buffer/fence is live per GPU. Its reuse (or teardown)
// joins the publication, never Present. The worker never touches the queue.
typedef struct {
    pthread_t thread;
    pthread_mutex_t lock;
    pthread_cond_t changed;
    BlackPresenter *presenter;
    VkDevice device;
    VkFence ready;
    uint32_t slot, interval, flags;
    int queued, stop, result;
} PresentWorker;

static void *present_worker(void *arg) {
    PresentWorker *w = arg;
    pthread_mutex_lock(&w->lock);
    for (;;) {
        while (!w->queued && !w->stop)
            pthread_cond_wait(&w->changed, &w->lock);
        if (!w->queued)
            break;
        pthread_mutex_unlock(&w->lock);
        int rc = vkWaitForFences(w->device, 1, &w->ready, VK_TRUE, 5000000000ULL);
        if (!rc)
            rc = black_present_submit_policy(w->presenter, w->slot, -1, w->interval, w->flags);
        pthread_mutex_lock(&w->lock);
        w->result = rc;
        w->queued = 0;
        pthread_cond_signal(&w->changed);
    }
    pthread_mutex_unlock(&w->lock);
    return NULL;
}

static PresentWorker *start_publisher(BlackPresenter *presenter, VkDevice device, VkFence ready) {
    PresentWorker *w = calloc(1, sizeof(*w));
    if (!w)
        return NULL;
    w->device = device;
    w->ready = ready;
    w->presenter = presenter;
    if (!pthread_mutex_init(&w->lock, NULL)) {
        if (!pthread_cond_init(&w->changed, NULL)) {
            if (!pthread_create(&w->thread, NULL, present_worker, w))
                return w;
            pthread_cond_destroy(&w->changed);
        }
        pthread_mutex_destroy(&w->lock);
    }
    free(w);
    return NULL;
}

static int defer_publish(PresentWorker *w, uint32_t slot, uint32_t interval, uint32_t flags) {
    pthread_mutex_lock(&w->lock);
    int rc = w->queued ? VK_NOT_READY : w->result;
    if (!rc) {
        w->slot = slot;
        w->interval = interval;
        w->flags = flags;
        w->queued = 1;
        pthread_cond_signal(&w->changed);
    }
    pthread_mutex_unlock(&w->lock);
    return rc;
}

static int finish_publish(PresentWorker *w, int wait) {
    pthread_mutex_lock(&w->lock);
    while (w->queued && wait)
        pthread_cond_wait(&w->changed, &w->lock);
    int rc = w->queued ? VK_NOT_READY : w->result;
    pthread_mutex_unlock(&w->lock);
    return rc;
}

static void stop_publisher(PresentWorker *w) {
    if (!w)
        return;
    pthread_mutex_lock(&w->lock);
    w->stop = 1;
    pthread_cond_signal(&w->changed);
    pthread_mutex_unlock(&w->lock);
    pthread_join(w->thread, NULL);
    pthread_cond_destroy(&w->changed);
    pthread_mutex_destroy(&w->lock);
    free(w);
}
